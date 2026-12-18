//! Closures: a lambda's value is a record of
//! what it captured, its environment, and its body a function that takes
//! a pointer to that record first. Calling a closure calls that function
//! directly: every closure type is known after monomorphization.
//!
//! A capture follows the interpreter's: a borrow keeps a reference to the
//! variable, a copy or a move keeps the value. A closure is destroyed as
//! its environment is, so a moved capture is destroyed with it, last
//! captured first.

use std::collections::HashMap;

use super::{Body, FnLowerer, Lowered, Lowerer, Queued, Subst, Value};
use crate::ast::{Block, Expression, ExpressionKind, Parameter};
use crate::ir::{
    self, AggregateKind, Block as IrBlock, Callee, IrType, Loc, Operand, Place, Projection, Rvalue,
    Statement, Terminator, TerminatorKind, TypeDefKind,
};
use crate::resolver::{CaptureKind, NodeKey};
use crate::source::Span;
use crate::typecheck::Type;

/// A lambda to lower as a function.
#[derive(Clone)]
pub(super) struct LambdaBody<'a> {
    pub(super) expression: &'a Expression,
    pub(super) parameters: &'a [Parameter],
    pub(super) body: &'a Block,
    /// The closure's environment record.
    pub(super) env: IrType,
    /// Whether the body reaches its environment through `&mut`: it holds
    /// a mutable borrow or a value moved in.
    pub(super) mutable: bool,
    /// Whether the body moves a capture out, so a call consumes the
    /// closure (03 §09.02): the body owns its environment and drops what it
    /// left there.
    pub(super) once: bool,
    /// Each captured variable, by its declaring node, in field order, and
    /// whether its field holds a reference to it.
    pub(super) captures: Vec<(NodeKey, bool)>,
    /// The lambda's parameters and result.
    pub(super) signature: (Vec<Type>, Type),
}

/// A closure type lowered so far.
#[derive(Clone, Debug)]
pub(super) struct ClosureInfo {
    /// The lambda's function.
    pub(super) symbol: String,
    /// How the closure's type reads in symbols: `lambda.120`.
    pub(super) env: IrType,
    pub(super) mutable: bool,
    /// A lambda that moves a capture out, or a partial application
    /// holding an owned argument: it is called once and the call
    /// consumes it (03 §09.02).
    pub(super) once: bool,
}

impl Lowerer<'_> {
    /// A new closure type: its environment record of `fields` and its
    /// lambda's function, which is queued when the lambda is met.
    fn closure_info(
        &mut self,
        ty: &Type,
        fields: Vec<ir::Field>,
        mutable: bool,
        once: bool,
    ) -> ClosureInfo {
        let symbol = self.closure_base(ty);
        let label = symbol.trim_start_matches("_S.").to_owned();
        let index = self.module.types.len() as u32;
        self.module.types.push(ir::TypeDef {
            name: label,
            repr: ir::Repr::Default,
            align: None,
            flatten: Vec::new(),
            kind: TypeDefKind::Record(fields),
            drop: None,
            collection: None,
        });
        if crate::typecheck::is_copy_type(ty, &self.checked.analysis.types.copy_types) {
            self.copy_types.insert(index);
        }
        let info = ClosureInfo {
            symbol,
            env: IrType::Named(index),
            mutable,
            once,
        };
        self.closures.insert(ty.clone(), info.clone());
        info
    }

    /// How a type reads in a symbol or a type's name: as `src/layout`
    /// names it, but a closure by its lambda and a function value by its
    /// signature, so two instantiations never share a name.
    pub(super) fn type_label(&self, ty: &Type) -> String {
        let labels = |types: &[Type]| {
            types
                .iter()
                .map(|ty| self.type_label(ty))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match ty {
            Type::Closure { .. } => self.closure_base(ty).trim_start_matches("_S.").to_owned(),
            Type::Function(parameters, result) => {
                format!("fn({}) -> {}", labels(parameters), self.type_label(result))
            }
            Type::Named(key, arguments) if !arguments.is_empty() => {
                format!("{}<{}>", key.name, labels(arguments))
            }
            Type::Tuple(elements) => format!("({})", labels(elements)),
            Type::DynamicFunction {
                parameters, result, ..
            } => format!(
                "dyn Fn({}) -> {}",
                labels(parameters),
                self.type_label(result)
            ),
            Type::DynamicTrait {
                trait_key,
                arguments,
                associated,
                ..
            } => {
                let mut parts: Vec<String> =
                    arguments.iter().map(|ty| self.type_label(ty)).collect();
                parts.extend(
                    associated
                        .iter()
                        .map(|(name, ty)| format!("{name} = {}", self.type_label(ty))),
                );
                if parts.is_empty() {
                    format!("dyn {}", trait_key.name)
                } else {
                    format!("dyn {}<{}>", trait_key.name, parts.join(", "))
                }
            }
            Type::Reference { mutable, target } => format!(
                "{}{}",
                if *mutable { "&mut " } else { "&" },
                self.type_label(target)
            ),
            ty => crate::layout::type_name(ty),
        }
    }

    /// A closure type's lambda function: `_S`, its module, `lambda` and
    /// the lambda's node, then the arguments of the generic bodies around
    /// it. It names the closure's environment too.
    pub(super) fn closure_base(&self, ty: &Type) -> String {
        let Type::Closure {
            lambda, generics, ..
        } = ty
        else {
            return String::new();
        };
        let module = &self.checked.resolved.modules[lambda.module.0 as usize];
        let base = super::mangle(&module.module_path, &format!("lambda.{}", lambda.node.0));
        self.instance_symbol(&base, generics)
    }

    /// A generic instantiation's symbol: the generic's, then its type
    /// arguments (04 §11.02 Artifacts).
    pub(super) fn instance_symbol(&self, base: &str, arguments: &[Type]) -> String {
        if arguments.is_empty() {
            return base.to_owned();
        }
        let names: Vec<String> = arguments.iter().map(|ty| self.type_label(ty)).collect();
        format!("{base}<{}>", names.join(", "))
    }
}

impl<'l, 'a> FnLowerer<'l, 'a> {
    /// The function that lowers a lambda's body: its environment pointer,
    /// then its parameters; each captured variable is a place in the
    /// environment, or behind the reference kept there.
    pub(super) fn lambda(cx: &'l mut Lowerer<'a>, queued: Queued<'a>) -> Lowered<Self> {
        let Queued {
            symbol,
            module,
            body: Body::Lambda(lambda),
            subst,
            ..
        } = queued
        else {
            unreachable!("only lambdas are lowered here")
        };
        let mut this = FnLowerer {
            cx,
            module,
            function: None,
            initializer: None,
            symbol,
            params: lambda.parameters.len() as u32 + 1,
            locals: Vec::new(),
            blocks: Vec::new(),
            current: 0,
            vars: std::collections::HashMap::new(),
            result: IrType::Unit,
            stack: Vec::new(),
            subst,
            lambda: Some(lambda.clone()),
            piped: None,
            preset: None,
            plans: HashMap::new(),
            sequences: Vec::new(),
            chains: Vec::new(),
            bind_log: None,
            derived: None,
            writing: false,
            captured: std::collections::HashMap::new(),
            evaluated: std::collections::HashMap::new(),
        };
        let env = this.local(
            IrType::ptr(lambda.mutable, lambda.env.clone()),
            Some("env".to_owned()),
        );
        // A closure called once is the body's: it takes the environment
        // over, so its drops see what the body moved out.
        let (root, mut first) = (env, vec![Projection::Deref]);
        let (root, first) = if lambda.once {
            this.new_block();
            let loc = this.loc(lambda.expression.span);
            let owned = this.local(lambda.env.clone(), None);
            let whole = this.read(
                Place {
                    root: ir::Root::Local(env),
                    projections: std::mem::take(&mut first),
                },
                lambda.env.clone(),
                loc,
            );
            this.assign(Place::local(owned), Rvalue::Use(whole), loc);
            this.own(owned, false);
            (owned, first)
        } else {
            (root, first)
        };
        for (index, (node, by_reference)) in lambda.captures.iter().enumerate() {
            let mut projections = first.clone();
            projections.push(Projection::Field(index as u32));
            if *by_reference {
                projections.push(Projection::Deref);
            }
            this.captured.insert(
                *node,
                Place {
                    root: ir::Root::Local(root),
                    projections,
                },
            );
        }
        let (parameters, result) = &lambda.signature;
        for (parameter, ty) in lambda.parameters.iter().zip(parameters) {
            let ty = this.ir_type(ty, parameter.span)?;
            let local = this.local(ty, Some(parameter.name.clone()));
            this.own(local, true);
            this.vars.insert(this.key(parameter.id), local);
        }
        this.result = this.ir_type(result, lambda.expression.span)?;
        Ok(this)
    }

    /// A lambda's value: its environment, made of its captures in order.
    /// Its body is queued the first time this closure type is made.
    pub(super) fn closure(
        &mut self,
        expression: &'a Expression,
        parameters: &'a [Parameter],
        body: &'a Block,
        loc: Loc,
    ) -> Lowered<Value> {
        let key = self.key(expression.id);
        let Some(ty) = self.checked_type(key) else {
            return Err(self.error(expression.span, "a lambda with no closure type"));
        };
        let Type::Closure {
            parameters: parameter_types,
            result,
            ..
        } = ty.clone()
        else {
            return Err(self.error(expression.span, "a lambda with no closure type"));
        };
        let captures = self
            .cx
            .checked
            .analysis
            .types
            .captures
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let once = self.cx.checked.analysis.called_once.contains(&key);
        let mut fields = Vec::new();
        let mut values = Vec::new();
        let mut kept = Vec::new();
        let mut mutable = false;
        for capture in &captures {
            let Some(place) = self.local_place(capture.declaration) else {
                return Err(self.error(
                    expression.span,
                    format!("a capture of `{}` with no place", capture.name),
                ));
            };
            let var_ty = self.place_type(&place);
            let (field_ty, value) = match capture.kind {
                CaptureKind::Borrow | CaptureKind::BorrowMutable => {
                    let borrow = capture.kind == CaptureKind::BorrowMutable;
                    mutable |= borrow;
                    let pointer = IrType::ptr(borrow, var_ty);
                    let value = self.temp(
                        pointer.clone(),
                        Rvalue::Ref {
                            mutable: borrow,
                            place,
                        },
                        loc,
                    );
                    (pointer, value)
                }
                CaptureKind::Copy | CaptureKind::Move => {
                    mutable |= capture.kind == CaptureKind::Move;
                    let value = self.read(place, var_ty.clone(), loc);
                    (var_ty, value)
                }
            };
            kept.push((
                capture.declaration,
                matches!(
                    capture.kind,
                    CaptureKind::Borrow | CaptureKind::BorrowMutable
                ),
            ));
            fields.push(ir::Field {
                name: capture.name.clone(),
                ty: field_ty,
            });
            values.push(value);
        }
        // A closure a lambda returns may have its environment already,
        // made when a caller needed its type.
        let info = match self.cx.closures.get(&ty) {
            Some(info) => info.clone(),
            None => self.cx.closure_info(&ty, fields, mutable, once),
        };
        if self.cx.queued.insert(info.symbol.clone()) {
            self.returned_closure(&result, expression.span)?;
            self.cx.queue.push_back(Queued {
                symbol: info.symbol.clone(),
                module: self.module,
                body: Body::Lambda(LambdaBody {
                    expression,
                    parameters,
                    body,
                    env: info.env.clone(),
                    mutable: info.mutable,
                    once: info.once,
                    captures: kept,
                    signature: (parameter_types, *result),
                }),
                subst: Subst::clone(&self.subst),
                instance: None,
            });
        }
        let IrType::Named(index) = info.env else {
            unreachable!("an environment is a record")
        };
        Ok(Some(self.temp(
            info.env.clone(),
            Rvalue::Aggregate(AggregateKind::Record(index), values),
            loc,
        )))
    }

    /// A closure that a lambda returns, made in its body (03 §09.02): its
    /// environment is made now, from its captures' types, so a caller can
    /// hold the returned value before the body is lowered.
    fn returned_closure(&mut self, result: &Type, span: Span) -> Lowered<()> {
        let Type::Closure {
            lambda,
            result: inner_result,
            ..
        } = result
        else {
            return Ok(());
        };
        if self.cx.closures.contains_key(result) {
            return Ok(());
        }
        let captures = self
            .cx
            .checked
            .analysis
            .types
            .captures
            .get(lambda)
            .cloned()
            .unwrap_or_default();
        let mut fields = Vec::new();
        let mut mutable = false;
        for capture in &captures {
            let Some(checked) = self.checked_type(capture.reference) else {
                return Err(self.error(
                    span,
                    format!("a capture of `{}` with no type", capture.name),
                ));
            };
            let var_ty = self.ir_type(&checked, span)?;
            let borrow = matches!(
                capture.kind,
                CaptureKind::Borrow | CaptureKind::BorrowMutable
            );
            mutable |= matches!(capture.kind, CaptureKind::BorrowMutable | CaptureKind::Move);
            fields.push(ir::Field {
                name: capture.name.clone(),
                ty: match borrow {
                    true => IrType::ptr(capture.kind == CaptureKind::BorrowMutable, var_ty),
                    false => var_ty,
                },
            });
        }
        let once = self.cx.checked.analysis.called_once.contains(lambda);
        self.cx.closure_info(result, fields, mutable, once);
        self.returned_closure(inner_result, span)
    }

    /// The place of a local variable: a local of this function, or one a
    /// lambda captured.
    pub(super) fn local_place(&self, node: NodeKey) -> Option<Place> {
        if let Some(place) = self.captured.get(&node) {
            return Some(place.clone());
        }
        self.vars.get(&node).map(|local| Place::local(*local))
    }

    /// A call of a closure, `f(x)`: its lambda's function, given a pointer
    /// to the closure's environment.
    pub(super) fn closure_call(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        closure: &Type,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some((symbol, env)) = self.closure_env(call, callee, closure, loc)? else {
            return Ok(None);
        };
        self.call_with(call, symbol, vec![env], arguments, loc)
    }

    /// A closure's function and the pointer to its environment it is
    /// called with: `None` when the code diverged.
    pub(super) fn closure_env(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        closure: &Type,
        loc: Loc,
    ) -> Lowered<Option<(String, Operand)>> {
        // The callee first: a lambda written in place (`x |> (y => …)`)
        // makes its closure type as it is lowered.
        let Some((place, place_ty)) = self.place_or_temporary(callee, loc)? else {
            return Ok(None);
        };
        let Some(info) = self.cx.closures.get(closure).cloned() else {
            return Err(self.unsupported(call.span, "a call of a closure made elsewhere"));
        };
        let (place, place_ty) = self.deref_all(place, place_ty);
        // A partial holding an owned argument is consumed: it moves to a
        // local no drop sees, and its function moves the argument out.
        let place = if info.once {
            if let (ir::Root::Local(local), true) = (&place.root, place.projections.is_empty()) {
                self.cx.called_once.insert((self.symbol.clone(), *local));
            }
            let moved = self.read(place, place_ty.clone(), loc);
            let local = self.local(place_ty.clone(), None);
            self.assign(Place::local(local), Rvalue::Use(moved), loc);
            Place::local(local)
        } else {
            place
        };
        let env = self.temp(
            IrType::ptr(info.mutable, place_ty),
            Rvalue::Ref {
                mutable: info.mutable,
                place,
            },
            loc,
        );
        Ok(Some((info.symbol, env)))
    }

    /// A partial application, `f($, 2)`: a closure whose environment holds
    /// what the call was given (`args` first, then each argument that
    /// isn't a `$`), evaluated now, and whose function calls `callee` with
    /// them and its own parameters in the `$`s' places (03 §09.01).
    pub(super) fn partial(
        &mut self,
        call: &'a Expression,
        callee: Callee,
        args: Vec<Operand>,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let key = self.key(call.id);
        let Some(ty @ Type::Closure { .. }) = self.checked_type(key) else {
            return Err(self.error(call.span, "a partial application with no closure type"));
        };
        // Each slot of the full call: a field of the environment, or the
        // next parameter.
        let mut slots = Vec::new();
        let mut fields = Vec::new();
        let mut values = Vec::new();
        // A function pointer is the environment's first field; a `dyn`
        // method's receiver is its first argument, as in the full call.
        let callee = match callee {
            Callee::Indirect(pointer) => {
                let pointer_ty = self.operand_type(&pointer, call)?;
                fields.push(pointer_ty);
                values.push(pointer);
                Callee::Indirect(Operand::Const(ir::Constant::Unit))
            }
            direct_or_dynamic => direct_or_dynamic,
        };
        for arg in args {
            let arg_ty = self.operand_type(&arg, call)?;
            slots.push(Some(fields.len()));
            fields.push(arg_ty);
            values.push(arg);
        }
        let mut parameters = Vec::new();
        for argument in arguments {
            if let ExpressionKind::Placeholder = argument.kind {
                slots.push(None);
                parameters.push(self.type_of(argument)?);
                continue;
            }
            let argument_ty = self.type_of(argument)?;
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            slots.push(Some(fields.len()));
            fields.push(argument_ty);
            values.push(value);
        }
        let once = fields.iter().any(|field| !self.cx.is_copy(field));
        let info = match self.cx.closures.get(&ty) {
            Some(info) => info.clone(),
            None => {
                let Type::Closure { result, .. } = &ty else {
                    unreachable!("matched above")
                };
                let result = self.ir_type(result, call.span)?;
                let symbol = self.cx.closure_base(&ty);
                let index = self.cx.module.types.len() as u32;
                self.cx.module.types.push(ir::TypeDef {
                    name: symbol.trim_start_matches("_S.").to_owned(),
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
                if !once {
                    self.cx.copy_types.insert(index);
                }
                let env = IrType::Named(index);
                self.cx.partial_function(
                    &symbol,
                    &env,
                    once,
                    callee,
                    &fields,
                    &slots,
                    &parameters,
                    result,
                );
                let info = ClosureInfo {
                    symbol,
                    env,
                    mutable: once,
                    once,
                };
                self.cx.closures.insert(ty.clone(), info.clone());
                info
            }
        };
        let IrType::Named(index) = info.env else {
            unreachable!("an environment is a record")
        };
        Ok(Some(self.temp(
            info.env.clone(),
            Rvalue::Aggregate(AggregateKind::Record(index), values),
            loc,
        )))
    }

    /// The type of an operand the lowering made.
    fn operand_type(&self, operand: &Operand, call: &Expression) -> Lowered<IrType> {
        match operand {
            Operand::Copy(place) | Operand::Move(place) => Ok(self.place_type(place)),
            Operand::Const(_) => {
                Err(self.error(call.span, "a constant held by a partial application"))
            }
        }
    }
}

impl Lowerer<'_> {
    /// A partial application's function: its environment pointer, then a
    /// parameter for each `$`; it calls the applied function with the
    /// environment's fields and its parameters in their slots. A field
    /// that isn't copied moves out: such a partial is called once.
    #[allow(clippy::too_many_arguments)]
    fn partial_function(
        &mut self,
        symbol: &str,
        env: &IrType,
        once: bool,
        callee: Callee,
        fields: &[IrType],
        slots: &[Option<usize>],
        parameters: &[IrType],
        result: IrType,
    ) {
        let mut locals = vec![ir::Local {
            ty: IrType::ptr(once, env.clone()),
            name: Some("env".to_owned()),
        }];
        locals.extend(parameters.iter().map(|ty| ir::Local {
            ty: ty.clone(),
            name: None,
        }));
        let params = locals.len() as u32;
        let field = |at: usize| Place {
            root: ir::Root::Local(0),
            projections: vec![Projection::Deref, Projection::Field(at as u32)],
        };
        let read = |this: &Self, at: usize| {
            if this.is_copy(&fields[at]) {
                Operand::Copy(field(at))
            } else {
                Operand::Move(field(at))
            }
        };
        let mut next = 1;
        let mut args = Vec::new();
        for slot in slots {
            match slot {
                Some(at) => args.push(read(self, *at)),
                None => {
                    let local = next;
                    next += 1;
                    args.push(if self.is_copy(&locals[local as usize].ty) {
                        Operand::Copy(Place::local(local))
                    } else {
                        Operand::Move(Place::local(local))
                    });
                }
            }
        }
        let callee = match callee {
            Callee::Indirect(_) => Callee::Indirect(Operand::Copy(field(0))),
            direct_or_dynamic => direct_or_dynamic,
        };
        let returns_value = !matches!(result, IrType::Unit | IrType::Never);
        let destination = returns_value.then(|| {
            locals.push(ir::Local {
                ty: result.clone(),
                name: None,
            });
            Place::local(locals.len() as u32 - 1)
        });
        let never = result == IrType::Never;
        let mut blocks = vec![IrBlock {
            statements: Vec::new(),
            terminator: Terminator {
                kind: TerminatorKind::Call {
                    callee,
                    args,
                    destination: destination.clone(),
                    next: (!never).then_some(1),
                },
                loc: None,
            },
            inlined_at: None,
        }];
        if !never {
            let value = match destination {
                Some(place) => Operand::Move(place),
                None => Operand::Const(ir::Constant::Unit),
            };
            blocks.push(IrBlock {
                statements: Vec::<Statement>::new(),
                terminator: Terminator {
                    kind: TerminatorKind::Return(value),
                    loc: None,
                },
                inlined_at: None,
            });
        }
        self.module.functions.push(ir::Function {
            symbol: symbol.to_owned(),
            linkage: ir::Linkage::Internal,
            abi: ir::Abi::Struck,
            params,
            locals,
            result,
            blocks,
            loc: None,
            instance: None,
        });
    }
}
