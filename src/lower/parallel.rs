//! `parallel for` (03 §10.02): the body becomes a function of its
//! environment and an index range, `(env, low, high)`, which the runtime
//! runs over parts of `0..n` on its workers (04 §11.02). The environment
//! holds a reference to each outer local the body names and the source's
//! state: a range's start, or a slice or table source's view.

use std::collections::HashMap;

use super::chains::Plan;
use super::{FnLowerer, Lowered, Subst};
use crate::ast::{Block, Expression, ExpressionKind, Function, NodeId, Visitor};
use crate::ir::{
    self, AggregateKind, BinOp, CmpOp, Constant, IntKind, IrType, Loc, Operand, Place, Projection,
    Rvalue, TerminatorKind, TypeDefKind,
};
use crate::resolver::{NodeKey, ReferenceTarget};
use crate::source::Span;

const USIZE: IrType = IrType::Int(IntKind::Usize);

/// Where a `parallel for`'s elements come from.
enum Elements {
    /// `a..b`: the local holding `a`.
    Range { first: u32 },
    /// A slice or table source's opened plan.
    Plan(Plan),
}

impl<'a> FnLowerer<'_, 'a> {
    /// `parallel for (let name in iterable) body`.
    pub(super) fn parallel_for(
        &mut self,
        binding_id: NodeId,
        name: &str,
        iterable: &'a Expression,
        body: &'a Block,
        span: Span,
    ) -> Lowered<bool> {
        let loc = self.loc(span);
        let (elements, count) = match &iterable.kind {
            ExpressionKind::Range { start, end } => {
                let Some(low) = self.expression(start)? else {
                    return Ok(false);
                };
                let Some(high) = self.expression(end)? else {
                    return Ok(false);
                };
                let first = self.usize_local(low, span);
                let last = self.usize_local(high, span);
                // `b - a`, or none when `b` is not above `a`.
                let count = self.usize_local(zero(), span);
                self.when_below(first, last, loc, |this| {
                    this.assign(
                        Place::local(count),
                        Rvalue::Binary(BinOp::Sub, copy(last), copy(first)),
                        loc,
                    );
                });
                (Elements::Range { first }, count)
            }
            _ => {
                let Some(mut plan) = self.plan_of(iterable, true)? else {
                    return Ok(false);
                };
                let Some(stride) = plan.parallel_stride() else {
                    return Err(
                        self.unsupported(iterable.span, "a `parallel for` over this source")
                    );
                };
                self.open(&mut plan, loc);
                let (_, length) = plan.cursor();
                let count = match stride {
                    None => length,
                    // One part for each whole chunk, and one for the rest.
                    Some(size) => {
                        let count = self.usize_local(zero(), span);
                        self.assign(
                            Place::local(count),
                            Rvalue::Binary(BinOp::Div, copy(length), copy(size)),
                            loc,
                        );
                        let rest = self.temp(
                            USIZE,
                            Rvalue::Binary(BinOp::Rem, copy(length), copy(size)),
                            loc,
                        );
                        let rest = self.usize_local(rest, span);
                        let none = self.usize_local(zero(), span);
                        self.when_below(none, rest, loc, |this| this.increment(count, loc));
                        count
                    }
                };
                (Elements::Plan(plan), count)
            }
        };
        // What the body names from outside the loop, by reference.
        let mut outer = Outer {
            lowerer: self,
            span,
            found: Vec::new(),
        };
        outer.visit_block(body);
        let captures: Vec<(NodeKey, Place)> = outer
            .found
            .into_iter()
            .filter_map(|node| self.local_place(node).map(|place| (node, place)))
            .collect();
        let mut state = Vec::new();
        match &elements {
            Elements::Range { first } => state.push(*first),
            Elements::Plan(plan) => plan.locals(&mut state),
        }
        let mut fields = Vec::new();
        let mut values = Vec::new();
        for (node, place) in &captures {
            let ty = IrType::ptr(true, self.place_type(place));
            let value = self.temp(
                ty.clone(),
                Rvalue::Ref {
                    mutable: true,
                    place: place.clone(),
                },
                loc,
            );
            fields.push(ir::Field {
                name: format!("_{}", node.node.0),
                ty,
            });
            values.push(value);
        }
        let state_types: Vec<IrType> = state
            .iter()
            .map(|local| self.locals[*local as usize].ty.clone())
            .collect();
        for (at, (local, ty)) in state.iter().zip(&state_types).enumerate() {
            fields.push(ir::Field {
                name: format!("_state{at}"),
                ty: ty.clone(),
            });
            values.push(Operand::Copy(Place::local(*local)));
        }
        let symbol = format!("{}.parallel.{}", self.symbol, binding_id.0);
        let env_index = self.cx.module.types.len() as u32;
        self.cx.module.types.push(ir::TypeDef {
            name: symbol.trim_start_matches("_S.").to_owned(),
            repr: ir::Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(fields),
            drop: None,
            collection: None,
        });
        let env_type = IrType::Named(env_index);
        let env = self.local(env_type.clone(), None);
        self.assign(
            Place::local(env),
            Rvalue::Aggregate(AggregateKind::Record(env_index), values),
            loc,
        );
        let function = self.parallel_body(
            &symbol,
            &env_type,
            &captures,
            (&state, &state_types),
            elements,
            (binding_id, name, body, span),
        )?;
        self.cx.module.functions.push(function);
        let any = IrType::ptr(true, IrType::Unit);
        let env_pointer = self.temp(
            IrType::ptr(false, env_type),
            Rvalue::Ref {
                mutable: false,
                place: Place::local(env),
            },
            loc,
        );
        self.runtime_call(
            crate::runtime::PARALLEL_FOR,
            vec![
                (Operand::Const(Constant::Function(symbol)), any.clone()),
                (env_pointer, any),
                (copy(count), USIZE),
            ],
            IrType::Unit,
            loc,
        );
        Ok(true)
    }

    /// The body's function: `(env, low, high)` runs the body for each
    /// element from `low` up to `high`.
    fn parallel_body(
        &mut self,
        symbol: &str,
        env: &IrType,
        captures: &[(NodeKey, Place)],
        (state, state_types): (&[u32], &[IrType]),
        elements: Elements,
        (binding_id, name, body, span): (NodeId, &str, &'a Block, Span),
    ) -> Lowered<ir::Function> {
        let mut f = FnLowerer {
            cx: &mut *self.cx,
            module: self.module,
            function: None,
            initializer: None,
            symbol: symbol.to_owned(),
            params: 3,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: HashMap::new(),
            result: IrType::Unit,
            stack: Vec::new(),
            subst: Subst::clone(&self.subst),
            lambda: None,
            captured: HashMap::new(),
            evaluated: HashMap::new(),
            piped: None,
            preset: None,
            plans: HashMap::new(),
            sequences: Vec::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
            writing: false,
        };
        let loc = f.loc(span);
        f.new_block();
        let pointer = f.local(IrType::ptr(false, env.clone()), Some("env".to_owned()));
        let low = f.local(USIZE, Some("low".to_owned()));
        let high = f.local(USIZE, Some("high".to_owned()));
        let field = |at: usize| Place {
            root: ir::Root::Local(pointer),
            projections: vec![Projection::Deref, Projection::Field(at as u32)],
        };
        for (at, (node, _)) in captures.iter().enumerate() {
            let mut place = field(at);
            place.projections.push(Projection::Deref);
            f.captured.insert(*node, place);
        }
        let mut map = HashMap::new();
        for (at, (local, ty)) in state.iter().zip(state_types).enumerate() {
            let copy = f.local(ty.clone(), None);
            f.assign(
                Place::local(copy),
                Rvalue::Use(Operand::Copy(field(captures.len() + at))),
                loc,
            );
            map.insert(*local, copy);
        }
        let key = f.key(binding_id);
        match elements {
            Elements::Range { first } => {
                let first = map[&first];
                let header = f.new_block();
                f.goto(header, loc);
                f.switch_to(header);
                let more = f.temp(
                    ir::IrType::Bool,
                    Rvalue::Compare(CmpOp::Lt, copy(low), copy(high)),
                    loc,
                );
                let inside = f.new_block();
                let exit = f.new_block();
                f.terminate(
                    TerminatorKind::Branch {
                        condition: more,
                        then: inside,
                        otherwise: exit,
                    },
                    loc,
                );
                f.switch_to(inside);
                let variable = f.local(USIZE, Some(name.to_owned()));
                f.vars.insert(key, variable);
                // `a + low` is below `b`, so it never overflows.
                f.assign(
                    Place::local(variable),
                    Rvalue::Binary(BinOp::Add, copy(first), copy(low)),
                    loc,
                );
                if f.block(body)?.is_some() {
                    f.increment(low, loc);
                    f.goto(header, loc);
                }
                f.switch_to(exit);
            }
            Elements::Plan(mut plan) => {
                plan.remap(&map);
                let (index, length) = plan.cursor();
                match plan.parallel_stride() {
                    Some(Some(size)) => {
                        // From chunk `low`'s first element to chunk
                        // `high`'s, or to the end for the last chunk.
                        f.assign(
                            Place::local(index),
                            Rvalue::Binary(BinOp::Mul, copy(low), copy(size)),
                            loc,
                        );
                        let whole = f.temp(
                            USIZE,
                            Rvalue::Binary(BinOp::Div, copy(length), copy(size)),
                            loc,
                        );
                        let whole = f.usize_local(whole, span);
                        // Past the whole chunks, `high` is the last, short
                        // one, which ends at the length.
                        f.when_below_else(
                            whole,
                            high,
                            loc,
                            |_| {},
                            |this| {
                                this.assign(
                                    Place::local(length),
                                    Rvalue::Binary(BinOp::Mul, copy(high), copy(size)),
                                    loc,
                                );
                            },
                        );
                    }
                    _ => {
                        f.assign(Place::local(index), Rvalue::Use(copy(low)), loc);
                        f.assign(Place::local(length), Rvalue::Use(copy(high)), loc);
                    }
                }
                let head = f.new_block();
                let exit = f.new_block();
                f.goto(head, loc);
                f.switch_to(head);
                let (value, ty) = f.next_of(&mut plan, exit, loc)?;
                let variable = f.local(ty.clone(), Some(name.to_owned()));
                let element = f.take(value, &ty);
                f.assign(Place::local(variable), Rvalue::Use(element), loc);
                f.vars.insert(key, variable);
                let mark = f.stack.len();
                f.own(variable, true);
                if f.block(body)?.is_some() {
                    f.close_scope(mark, loc);
                    f.goto(head, loc);
                } else {
                    f.stack.truncate(mark);
                }
                f.switch_to(exit);
                f.close(plan, loc);
            }
        }
        f.terminate(TerminatorKind::Return(Operand::Const(Constant::Unit)), loc);
        f.finish(span)
    }

    /// Runs `then` when the `usize` in `left` is below the one in `right`.
    fn when_below(&mut self, left: u32, right: u32, loc: Loc, then: impl FnOnce(&mut Self)) {
        self.when_below_else(left, right, loc, then, |_| {});
    }

    /// Runs `then` when the `usize` in `left` is below the one in `right`,
    /// `otherwise` when not; both go on in one block.
    fn when_below_else(
        &mut self,
        left: u32,
        right: u32,
        loc: Loc,
        then: impl FnOnce(&mut Self),
        otherwise: impl FnOnce(&mut Self),
    ) {
        let below = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Lt, copy(left), copy(right)),
            loc,
        );
        let yes = self.new_block();
        let no = self.new_block();
        let join = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: below,
                then: yes,
                otherwise: no,
            },
            loc,
        );
        self.switch_to(yes);
        then(self);
        self.goto(join, loc);
        self.switch_to(no);
        otherwise(self);
        self.goto(join, loc);
        self.switch_to(join);
    }
}

fn copy(local: u32) -> Operand {
    Operand::Copy(Place::local(local))
}

fn zero() -> Operand {
    Operand::Const(Constant::Int(0, IntKind::Usize))
}

/// The locals declared outside a `parallel for` that its body names,
/// each once, in the order first named.
struct Outer<'l, 'f, 'a> {
    lowerer: &'l FnLowerer<'f, 'a>,
    span: Span,
    found: Vec<NodeKey>,
}

impl<'ast> Visitor<'ast> for Outer<'_, '_, '_> {
    fn visit_function(&mut self, _function: &'ast Function) {}

    fn visit_expression(&mut self, expression: &'ast Expression) {
        if let ExpressionKind::Name(_) = &expression.kind {
            let references = &self.lowerer.cx.index.references;
            if let Some(ReferenceTarget::Local {
                node, declaration, ..
            }) = references.get(&self.lowerer.key(expression.id))
            {
                let inside = self.span.start <= declaration.start_byte
                    && declaration.start_byte < self.span.end;
                if !inside && !self.found.contains(node) {
                    self.found.push(*node);
                }
            }
        }
        crate::ast::walk_expression(self, expression);
    }
}
