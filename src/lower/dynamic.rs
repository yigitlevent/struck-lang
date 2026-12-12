//! Lowering `dyn` types (04 §11.02). A `&dyn Trait` or `&dyn Fn(...)` is a
//! pointer with a vtable next to it. A coercion makes one from a pointer
//! to a type that has the methods; its vtable holds that type's methods in
//! the trait's order, or, for a `dyn Fn`, the closure's function. A
//! function value is called through a small function that reads the
//! pointer it is given and calls it. A call through `dyn` calls the slot.

use std::collections::HashMap;

use super::{mangle, FnLowerer, Lowered, Lowerer, Value};
use crate::ast::Expression;
use crate::ir::{
    self, Block, Callee, DynDef, IrType, Loc, Operand, Place, Projection, Rvalue, Signature,
    Statement, StatementKind, Terminator, TerminatorKind, Vtable,
};
use crate::typecheck::Type;

impl Lowerer<'_> {
    /// A `dyn` type's index, added the first time. Its effects and
    /// capabilities don't change how it is called, so types that differ only in them share
    /// one.
    pub(super) fn dyn_index(&mut self, ty: &Type) -> Result<u32, String> {
        let key = match ty {
            Type::DynamicTrait {
                trait_key,
                arguments,
                associated,
                ..
            } => Type::DynamicTrait {
                trait_key: trait_key.clone(),
                arguments: arguments.clone(),
                associated: associated.clone(),
                effects: crate::effect::EffectSet::EMPTY,
                capabilities: Default::default(),
            },
            Type::DynamicFunction {
                parameters, result, ..
            } => Type::DynamicFunction {
                parameters: parameters.clone(),
                result: result.clone(),
                effects: crate::effect::EffectSet::EMPTY,
                capabilities: Default::default(),
            },
            _ => return Err("a `dyn` type that is neither a trait nor `Fn`".to_owned()),
        };
        if let Some(index) = self.dyns.get(&key) {
            return Ok(*index);
        }
        let methods = match &key {
            Type::DynamicFunction {
                parameters, result, ..
            } => vec![Signature {
                params: parameters
                    .iter()
                    .map(|ty| self.ir_type(ty))
                    .collect::<Result<_, _>>()?,
                result: self.ir_type(result)?,
            }],
            Type::DynamicTrait {
                trait_key,
                arguments,
                associated,
                ..
            } => {
                let Some(methods) = self.checked.analysis.types.dynamic_traits.get(trait_key)
                else {
                    return Err(format!(
                        "`dyn {}`, which no value is coerced to",
                        trait_key.name
                    ));
                };
                let mut map: HashMap<_, _> = methods
                    .parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                for (name, key) in &methods.associated {
                    if let Some((_, ty)) = associated.iter().find(|(pinned, _)| pinned == name) {
                        map.insert(*key, ty.clone());
                    }
                }
                let map = std::rc::Rc::new(map);
                let mut signatures = Vec::new();
                for (_, method) in methods.methods.clone() {
                    let Type::Function(parameters, result) =
                        self.checked.analysis.types.instantiate(&method, &map)
                    else {
                        return Err("a `dyn` method that isn't a function".to_owned());
                    };
                    signatures.push(Signature {
                        params: parameters
                            .iter()
                            .map(|ty| self.ir_type(ty))
                            .collect::<Result<_, _>>()?,
                        result: self.ir_type(&result)?,
                    });
                }
                signatures
            }
            _ => Vec::new(),
        };
        let index = self.module.dyns.len() as u32;
        self.module.dyns.push(DynDef {
            name: self.type_label(&key),
            methods,
        });
        self.dyns.insert(key, index);
        Ok(index)
    }

    /// The vtable of `source` for the `dyn` type `target`, made the first
    /// time.
    fn vtable(&mut self, target: &Type, source: &Type) -> Result<u32, String> {
        let dyn_type = self.dyn_index(target)?;
        let label = self.type_label(source);
        if let Some(index) = self.vtables.get(&(dyn_type, label.clone())) {
            return Ok(*index);
        }
        let ty = self.ir_type(source)?;
        let owner = match source {
            Type::Named(key, arguments) => Some((Lowerer::union_of(key), arguments.clone())),
            // A builtin type's impl (`impl Shape for i32`).
            Type::Function(..) | Type::Closure { .. } => None,
            other => crate::typecheck::method_owner(other).map(|key| (key, Vec::new())),
        };
        let methods = match (target, source, owner) {
            (
                Type::DynamicTrait {
                    trait_key,
                    arguments: trait_arguments,
                    ..
                },
                _,
                Some((key, arguments)),
            ) => {
                let names: Vec<String> = self.checked.analysis.types.dynamic_traits[trait_key]
                    .methods
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect();
                let mut symbols = Vec::new();
                for name in names {
                    symbols.push(
                        self.impl_method_symbol(&key, &name, &arguments, Some(trait_arguments))
                            .map_err(|error| error.message)?,
                    );
                }
                symbols
            }
            (Type::DynamicFunction { .. }, Type::Closure { .. }, _) => {
                match self.closures.get(source) {
                    // A `dyn Fn` may be called again: a partial that is
                    // called once can't be one.
                    Some(info) if info.once => {
                        return Err(
                            "a partial application holding an owned value as a `dyn Fn`".to_owned()
                        )
                    }
                    Some(info) => vec![info.symbol.clone()],
                    None => return Err("a closure's type before its lambda is made".to_owned()),
                }
            }
            (Type::DynamicFunction { .. }, Type::Function(..), _) => {
                let IrType::Fn(signature) = ty.clone() else {
                    return Err("a function value whose type isn't a function".to_owned());
                };
                vec![self.function_thunk(&label, *signature)]
            }
            _ => return Err(format!("a coercion of `{label}` to `dyn`")),
        };
        // A `Box<dyn>` destroys its value through this slot.
        let drop = self
            .module
            .needs_drop(&ty)
            .then(|| self.drop_through(&label, &ty));
        let index = self.module.vtables.len() as u32;
        self.module.vtables.push(Vtable {
            dyn_type,
            ty,
            methods,
            drop,
        });
        self.vtables.insert((dyn_type, label), index);
        Ok(index)
    }

    /// A function that destroys the `ty` it is given `&mut` of: a vtable's
    /// drop slot.
    fn drop_through(&mut self, label: &str, ty: &IrType) -> String {
        let symbol = mangle(&["core".to_owned()], &format!("drop<{label}>"));
        if !self.queued.insert(symbol.clone()) {
            return symbol;
        }
        let mut value = Place::local(0);
        value.projections.push(Projection::Deref);
        self.module.functions.push(ir::Function {
            symbol: symbol.clone(),
            linkage: ir::Linkage::Internal,
            abi: ir::Abi::Struck,
            params: 1,
            locals: vec![ir::Local {
                ty: IrType::ptr(true, ty.clone()),
                name: None,
            }],
            result: IrType::Unit,
            blocks: vec![Block {
                statements: vec![Statement {
                    kind: StatementKind::Drop(value),
                    loc: None,
                }],
                terminator: Terminator {
                    kind: TerminatorKind::Return(Operand::Const(ir::Constant::Unit)),
                    loc: None,
                },
                inlined_at: None,
            }],
            loc: None,
            instance: None,
        });
        symbol
    }

    /// The function a `dyn Fn` calls for a function value: it reads the
    /// function pointer it is given a pointer to, and calls it.
    fn function_thunk(&mut self, label: &str, signature: Signature) -> String {
        let symbol = mangle(&["core".to_owned()], &format!("call<{label}>"));
        if !self.queued.insert(symbol.clone()) {
            return symbol;
        }
        let pointer = IrType::Fn(Box::new(signature.clone()));
        let mut locals = vec![ir::Local {
            ty: IrType::ptr(false, pointer.clone()),
            name: None,
        }];
        locals.extend(signature.params.iter().map(|ty| ir::Local {
            ty: ty.clone(),
            name: None,
        }));
        let params = locals.len() as u32;
        let callee = locals.len() as u32;
        locals.push(ir::Local {
            ty: pointer,
            name: None,
        });
        let result = locals.len() as u32;
        let returns_value = !matches!(signature.result, IrType::Unit | IrType::Never);
        if returns_value {
            locals.push(ir::Local {
                ty: signature.result.clone(),
                name: None,
            });
        }
        let mut target = Place::local(0);
        target.projections.push(Projection::Deref);
        let args = (1..params)
            .map(|local| {
                if self.module.needs_drop(&locals[local as usize].ty)
                    || !self.is_copy(&locals[local as usize].ty)
                {
                    Operand::Move(Place::local(local))
                } else {
                    Operand::Copy(Place::local(local))
                }
            })
            .collect();
        let first = Block {
            statements: vec![Statement {
                kind: StatementKind::Assign(
                    Place::local(callee),
                    Rvalue::Use(Operand::Copy(target)),
                ),
                loc: None,
            }],
            terminator: Terminator {
                kind: TerminatorKind::Call {
                    callee: Callee::Indirect(Operand::Copy(Place::local(callee))),
                    args,
                    destination: returns_value.then(|| Place::local(result)),
                    next: Some(1),
                },
                loc: None,
            },
            inlined_at: None,
        };
        let value = if returns_value {
            if self.is_copy(&signature.result) {
                Operand::Copy(Place::local(result))
            } else {
                Operand::Move(Place::local(result))
            }
        } else {
            Operand::Const(ir::Constant::Unit)
        };
        let second = Block {
            statements: Vec::new(),
            terminator: Terminator {
                kind: TerminatorKind::Return(value),
                loc: None,
            },
            inlined_at: None,
        };
        self.module.functions.push(ir::Function {
            symbol: symbol.clone(),
            linkage: ir::Linkage::Internal,
            abi: ir::Abi::Struck,
            params,
            locals,
            result: signature.result,
            blocks: vec![first, second],
            loc: None,
            instance: None,
        });
        symbol
    }
}

impl<'a> FnLowerer<'_, 'a> {
    /// `value`, the lowered `expression`, made a `&dyn` when the checker
    /// coerced it to one there.
    pub(super) fn coerce(&mut self, expression: &'a Expression, value: Value) -> Lowered<Value> {
        let Some(value) = value else {
            return Ok(None);
        };
        if let Some(view) = self.view_coercion(expression, &value)? {
            return Ok(Some(view));
        }
        let key = self.key(expression.id);
        let Some((source, target)) = self.cx.coercions.get(&key).cloned() else {
            return Ok(Some(value));
        };
        let ty = self.type_of(expression)?;
        self.make_dyn(expression, value, ty, source, target)
    }

    /// `value`, of type `ty`, made the `dyn` `target` of `source`.
    fn make_dyn(
        &mut self,
        expression: &'a Expression,
        value: Operand,
        ty: IrType,
        source: crate::typecheck::Type,
        target: crate::typecheck::Type,
    ) -> Lowered<Value> {
        let types = &self.cx.checked.analysis.types;
        let source = types.instantiate(&source, &self.subst);
        let target = types.instantiate(&target, &self.subst);
        let vtable = self
            .cx
            .vtable(&target, &source)
            .map_err(|message| self.error(expression.span, message))?;
        let dyn_type = IrType::Dyn(self.cx.module.vtables[vtable as usize].dyn_type);
        // A box becomes a box of the `dyn` value, a reference a `&dyn`.
        let ty = match ty {
            IrType::Ptr { mutable, .. } => IrType::ptr(mutable, dyn_type),
            IrType::Box(_) => IrType::Box(Box::new(dyn_type)),
            IrType::ArenaBox(_) => IrType::ArenaBox(Box::new(dyn_type)),
            _ => return Err(self.unsupported(expression.span, "a `dyn` value by value")),
        };
        let loc = self.loc(expression.span);
        Ok(Some(self.temp(
            ty,
            Rvalue::MakeDyn {
                pointer: value,
                vtable,
            },
            loc,
        )))
    }

    /// `receiver.name(arguments)` through a `&dyn Trait`: the slot of the
    /// trait's method `name`.
    pub(super) fn dynamic_method_call(
        &mut self,
        call: &'a Expression,
        receiver: &'a Expression,
        name: &str,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let mut checked = self.checked_type(self.key(receiver.id));
        // Through references and boxes to the `dyn` value.
        let target = loop {
            match checked {
                Some(Type::Reference { target, .. }) => checked = Some(*target),
                Some(Type::Named(key, arguments)) if crate::typecheck::is_box(&key) => {
                    checked = arguments.into_iter().next();
                }
                Some(target @ Type::DynamicTrait { .. }) => break target,
                _ => {
                    return Err(
                        self.unsupported(call.span, "a method called through `dyn` by value")
                    )
                }
            }
        };
        let Type::DynamicTrait { trait_key, .. } = &target else {
            return Err(self.unsupported(call.span, "a method called through `dyn`"));
        };
        let slot = self
            .cx
            .checked
            .analysis
            .types
            .dynamic_traits
            .get(trait_key)
            .and_then(|methods| {
                methods
                    .methods
                    .iter()
                    .position(|(method, _)| method == name)
            });
        let Some(slot) = slot else {
            return Err(self.error(call.span, format!("no slot for `{name}` in `dyn`")));
        };
        let Some(pointer) = self.dyn_pointer(receiver, loc)? else {
            return Ok(None);
        };
        self.call_callee(
            call,
            Callee::Dynamic(slot as u32),
            vec![pointer],
            arguments,
            loc,
        )
    }

    /// `callee(arguments)` where `callee` is a `&dyn Fn(...)`.
    pub(super) fn dynamic_function_call(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(pointer) = self.dyn_pointer(callee, loc)? else {
            return Ok(None);
        };
        self.call_callee(call, Callee::Dynamic(0), vec![pointer], arguments, loc)
    }

    /// The `&dyn` pointer `expression` holds, through any references to it
    /// and any box of it.
    fn dyn_pointer(&mut self, expression: &'a Expression, loc: Loc) -> Lowered<Value> {
        let Some((mut place, mut ty)) = self.place_or_temporary(expression, loc)? else {
            return Ok(None);
        };
        loop {
            match &ty {
                IrType::Ptr { target, .. } if matches!(**target, IrType::Dyn(_)) => break,
                IrType::Box(target) | IrType::ArenaBox(target)
                    if matches!(**target, IrType::Dyn(_)) =>
                {
                    let target = (**target).clone();
                    place.projections.push(Projection::Deref);
                    let pointer = self.temp(
                        IrType::ptr(false, target),
                        Rvalue::Ref {
                            mutable: false,
                            place,
                        },
                        loc,
                    );
                    return Ok(Some(pointer));
                }
                IrType::Ptr { target, .. } | IrType::Box(target) | IrType::ArenaBox(target) => {
                    let target = (**target).clone();
                    place.projections.push(Projection::Deref);
                    ty = target;
                }
                _ => break,
            }
        }
        Ok(Some(Operand::Copy(place)))
    }
}
