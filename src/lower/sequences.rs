//! Sequences that leave their function. A chain
//! consumed where it is made is a loop (`chains.rs`). One returned, passed
//! or stored is a `Box<dyn>`: the box holds the chain's state (its
//! source, its steps' functions and counters, its position), and the
//! `dyn` type's one method gives the next element or `None`. Its vtable's
//! drop destroys what the chain hasn't reached, as the loop would.

use std::collections::HashMap;

use super::chains::Plan;
use super::{FnLowerer, Lowered, Lowerer, Subst};
use crate::ir::{
    self, AggregateKind, CmpOp, Constant, DynDef, IntKind, IrType, Loc, Operand, Place, Projection,
    Rvalue, Signature, TerminatorKind, TypeDefKind, Vtable,
};
use crate::resolver::{SymbolKey, SymbolKind};
use crate::source::Span;
use crate::typecheck::Type;

impl Lowerer<'_> {
    /// The `dyn` type of `Sequence<element>`, made the first time: one
    /// method, taking the state, that gives `Option<element>`.
    pub(super) fn sequence_dyn(&mut self, element: &Type) -> Result<u32, String> {
        if let Some(index) = self.sequence_dyns.get(element) {
            return Ok(*index);
        }
        let option = Type::Named(
            SymbolKey {
                module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                name: "Option".to_owned(),
                kind: SymbolKind::Type,
            },
            vec![element.clone()],
        );
        let result = self.ir_type(&option)?;
        let index = self.module.dyns.len() as u32;
        self.module.dyns.push(DynDef {
            name: format!("Sequence<{}>", self.type_label(element)),
            methods: vec![Signature {
                params: Vec::new(),
                result,
            }],
        });
        self.sequence_dyns.insert(element.clone(), index);
        Ok(index)
    }
}

impl<'l, 'a> FnLowerer<'l, 'a> {
    /// The sequence `plan` as a value of the checked type `ty`
    /// (`Sequence<T>`): its state moved into a box behind the sequence's
    /// `dyn` type.
    pub(super) fn box_sequence(
        &mut self,
        mut plan: Plan,
        ty: &Type,
        span: Span,
    ) -> Lowered<Operand> {
        let loc = self.loc(span);
        self.open(&mut plan, loc);
        let mut state = Vec::new();
        plan.locals(&mut state);
        let fields: Vec<IrType> = state
            .iter()
            .map(|local| self.locals[*local as usize].ty.clone())
            .collect();
        let boxed = self.ir_type(ty, span)?;
        let IrType::Box(inner) = &boxed else {
            return Err(self.error(span, "a sequence whose type isn't a box"));
        };
        let IrType::Dyn(dyn_type) = **inner else {
            return Err(self.error(span, "a sequence whose type isn't a `dyn`"));
        };
        let vtable = self.cx.module.vtables.len() as u32;
        let base = format!("{}.sequence.{vtable}", self.symbol);
        let env_index = self.cx.module.types.len() as u32;
        self.cx.module.types.push(ir::TypeDef {
            name: base.trim_start_matches("_S.").to_owned(),
            repr: ir::Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(
                fields
                    .iter()
                    .enumerate()
                    .map(|(at, ty)| ir::Field {
                        name: format!("_{at}"),
                        ty: ty.clone(),
                    })
                    .collect(),
            ),
            drop: None,
            collection: None,
        });
        let env = IrType::Named(env_index);
        let result = self.cx.module.dyns[dyn_type as usize].methods[0]
            .result
            .clone();
        let next = format!("{base}.next");
        let drop = format!("{base}.drop");
        // The vtable goes first, so a sequence made while these are
        // lowered gets its own index.
        self.cx.module.vtables.push(Vtable {
            dyn_type,
            ty: env.clone(),
            methods: vec![next.clone()],
            drop: Some(drop.clone()),
        });
        let function = self.generated(&next, &plan, &state, &env, result, span, true)?;
        self.cx.module.functions.push(function);
        let function = self.generated(&drop, &plan, &state, &env, IrType::Unit, span, false)?;
        self.cx.module.functions.push(function);
        let operands = state
            .iter()
            .zip(&fields)
            .map(|(local, ty)| {
                if self.cx.is_copy(ty) {
                    Operand::Copy(Place::local(*local))
                } else {
                    Operand::Move(Place::local(*local))
                }
            })
            .collect();
        let record = self.temp(
            env.clone(),
            Rvalue::Aggregate(AggregateKind::Record(env_index), operands),
            loc,
        );
        let pointer = self.temp(
            IrType::Box(Box::new(env)),
            Rvalue::Aggregate(AggregateKind::Box, vec![record]),
            loc,
        );
        Ok(self.temp(boxed, Rvalue::MakeDyn { pointer, vtable }, loc))
    }

    /// A sequence's `next` (`advance`) or its drop: it takes `&mut` of the
    /// state, moves the state into locals, and runs the plan over them.
    /// `next` gives `Some` of the next element, or `None` at the end, and
    /// moves the state back; the drop destroys what the plan holds.
    #[allow(clippy::too_many_arguments)]
    fn generated(
        &mut self,
        symbol: &str,
        plan: &Plan,
        state: &[u32],
        env: &IrType,
        result: IrType,
        span: Span,
        advance: bool,
    ) -> Lowered<ir::Function> {
        let mut body = FnLowerer {
            cx: &mut *self.cx,
            module: self.module,
            function: None,
            initializer: None,
            symbol: symbol.to_owned(),
            params: 1,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: HashMap::new(),
            result: result.clone(),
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
        let loc = body.loc(span);
        body.new_block();
        let pointer = body.local(IrType::ptr(true, env.clone()), Some("state".to_owned()));
        let field = |at: usize| Place {
            root: ir::Root::Local(pointer),
            projections: vec![Projection::Deref, Projection::Field(at as u32)],
        };
        let mut map = HashMap::new();
        let mut copies = Vec::new();
        for (at, local) in state.iter().enumerate() {
            let ty = self.locals[*local as usize].ty.clone();
            let copy = body.local(ty.clone(), None);
            let read = if body.cx.is_copy(&ty) {
                Operand::Copy(field(at))
            } else {
                Operand::Move(field(at))
            };
            body.assign(Place::local(copy), Rvalue::Use(read), loc);
            map.insert(*local, copy);
            copies.push((copy, ty));
        }
        let mut plan = plan.clone();
        plan.remap(&map);
        if !advance {
            body.close(plan, loc);
            body.terminate(TerminatorKind::Return(Operand::Const(Constant::Unit)), loc);
            return body.finish(span);
        }
        let store = |body: &mut FnLowerer<'_, 'a>| {
            for (at, (copy, ty)) in copies.iter().enumerate() {
                let value = if body.cx.is_copy(ty) {
                    Operand::Copy(Place::local(*copy))
                } else {
                    Operand::Move(Place::local(*copy))
                };
                body.assign(field(at), Rvalue::Use(value), loc);
            }
        };
        let IrType::Named(option) = result else {
            return Err(body.error(span, "a sequence whose element isn't an `Option`"));
        };
        let some = body.cx.variant(&result, "Some").unwrap_or(1);
        let none = body.cx.variant(&result, "None").unwrap_or(0);
        let end = body.new_block();
        let (value, ty) = body.next_of(&mut plan, end, loc)?;
        let element = body.take(value, &ty);
        let out = body.local(result.clone(), None);
        body.assign(
            Place::local(out),
            Rvalue::Aggregate(AggregateKind::Variant(option, some), vec![element]),
            loc,
        );
        store(&mut body);
        body.terminate(
            TerminatorKind::Return(Operand::Move(Place::local(out))),
            loc,
        );
        body.switch_to(end);
        let out = body.local(result.clone(), None);
        body.assign(
            Place::local(out),
            Rvalue::Aggregate(AggregateKind::Variant(option, none), Vec::new()),
            loc,
        );
        store(&mut body);
        body.terminate(
            TerminatorKind::Return(Operand::Move(Place::local(out))),
            loc,
        );
        body.finish(span)
    }

    /// The next element of the sequence in `seq` (a `Box<dyn>`): its
    /// method's `Some` payload, or a jump to `end` on `None`.
    pub(super) fn dynamic_next(
        &mut self,
        seq: u32,
        element: &IrType,
        end: u32,
        loc: Loc,
    ) -> Lowered<u32> {
        let IrType::Box(inner) = self.locals[seq as usize].ty.clone() else {
            return Err(self.error_at(loc, "a sequence that isn't a box"));
        };
        let IrType::Dyn(dyn_type) = *inner else {
            return Err(self.error_at(loc, "a sequence that isn't a `dyn`"));
        };
        let option = self.cx.module.dyns[dyn_type as usize].methods[0]
            .result
            .clone();
        let IrType::Named(option_index) = option else {
            return Err(self.error_at(loc, "a sequence whose element isn't an `Option`"));
        };
        let some = self.cx.variant(&option, "Some").unwrap_or(1);
        let mut target = Place::local(seq);
        target.projections.push(Projection::Deref);
        let receiver = self.temp(
            IrType::ptr(true, IrType::Dyn(dyn_type)),
            Rvalue::Ref {
                mutable: true,
                place: target,
            },
            loc,
        );
        let got = self.local(option.clone(), None);
        let next = self.new_block();
        self.terminate(
            TerminatorKind::Call {
                callee: ir::Callee::Dynamic(0),
                args: vec![receiver],
                destination: Some(Place::local(got)),
                next: Some(next),
            },
            loc,
        );
        self.switch_to(next);
        let tag = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Discriminant(Place::local(got)),
            loc,
        );
        let is_some = self.temp(
            IrType::Bool,
            Rvalue::Compare(
                CmpOp::Eq,
                tag,
                Operand::Const(Constant::Int(i128::from(some), IntKind::U32)),
            ),
            loc,
        );
        let inside = self.new_block();
        self.terminate(
            TerminatorKind::Branch {
                condition: is_some,
                then: inside,
                otherwise: end,
            },
            loc,
        );
        self.switch_to(inside);
        let value = self.local(element.clone(), None);
        let mut payload = Place::local(got);
        payload.projections.push(Projection::Variant(some));
        payload.projections.push(Projection::Field(0));
        let read = if self.cx.is_copy(element) {
            Operand::Copy(payload)
        } else {
            Operand::Move(payload)
        };
        self.assign(Place::local(value), Rvalue::Use(read), loc);
        let _ = option_index;
        Ok(value)
    }
}
