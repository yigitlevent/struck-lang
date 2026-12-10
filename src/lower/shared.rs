//! `RawShared`'s operations (02 §06.04): a block is a buffer of one slot
//! holding `(strong, weak, value)`, so each operation is a buffer form, an
//! atomic form or a plain read or write of that slot (04 §11.02).

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::TypeDefKind;
use crate::ir::{
    AggregateKind, AtomicOp, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue,
    StatementKind,
};
use crate::project::SharedOp;
use crate::typecheck::Type;

/// What an access through an `Rc` reaches for: an `Rc` with a field or
/// method of that name keeps it (02 §06.04).
#[derive(Clone, Copy)]
pub(super) enum Member<'n> {
    Field(&'n str),
    Method(&'n str),
}

const USIZE: IrType = IrType::Int(IntKind::Usize);

fn count(value: i128) -> Operand {
    Operand::Const(Constant::Int(value, IntKind::Usize))
}

impl<'a> FnLowerer<'_, 'a> {
    /// `RawShared.name(arguments)`.
    pub(super) fn raw_shared(
        &mut self,
        call: &'a Expression,
        op: SharedOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push(value);
        }
        if op == SharedOp::Empty {
            let ty = self.type_of(call)?;
            let IrType::Buffer(slot_type) = &ty else {
                return Err(self.error(call.span, "`RawShared.empty` that isn't a block"));
            };
            let empty = Rvalue::EmptyBuffer((**slot_type).clone(), None);
            return Ok(Some(self.temp(ty, empty, loc)));
        }
        let mut values = values.into_iter();
        let Some(first) = values.next() else {
            return Err(self.error(call.span, "a `RawShared` operation without its arguments"));
        };
        let unit = Some(Operand::Const(Constant::Unit));
        // A new block: one slot, both counts 1.
        if op == SharedOp::New {
            let ty = self.type_of(call)?;
            let IrType::Buffer(slot_type) = &ty else {
                return Err(self.error(call.span, "`RawShared.new` that isn't a block"));
            };
            let memory = self.local(ty.clone(), None);
            let empty = Rvalue::EmptyBuffer((**slot_type).clone(), None);
            self.assign(Place::local(memory), empty, loc);
            self.statement_kind(
                StatementKind::Resize {
                    buffer: Place::local(memory),
                    old: count(0),
                    new: count(1),
                    ok: None,
                },
                loc,
            );
            let slot = self.shared_slot(Place::local(memory), loc);
            let block = Rvalue::Aggregate(AggregateKind::Tuple, vec![count(1), count(1), first]);
            self.assign(slot, block, loc);
            return Ok(Some(Operand::Move(Place::local(memory))));
        }
        let first_type = self.type_of(&arguments[0])?;
        let holder = self.local(first_type.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(first), loc);
        let mut buffer = Place::local(holder);
        let block_type = match first_type {
            IrType::Ptr { target, .. } => {
                buffer.projections.push(Projection::Deref);
                *target
            }
            other => other,
        };
        let IrType::Buffer(slot_type) = block_type else {
            return Err(self.error(call.span, "a `RawShared` operation on a non-block"));
        };
        let IrType::Tuple(parts) = *slot_type else {
            return Err(self.error(call.span, "a `RawShared` block without its counts"));
        };
        let value_type = parts.get(2).cloned().unwrap_or(IrType::Unit);
        if op == SharedOp::TryAllocate {
            let ok = self.local(IrType::Bool, None);
            self.statement_kind(
                StatementKind::Resize {
                    buffer,
                    old: count(0),
                    new: count(1),
                    ok: Some(Place::local(ok)),
                },
                loc,
            );
            return Ok(Some(Operand::Copy(Place::local(ok))));
        }
        if op == SharedOp::Free {
            self.statement_kind(
                StatementKind::Resize {
                    buffer,
                    old: count(1),
                    new: count(0),
                    ok: None,
                },
                loc,
            );
            return Ok(unit);
        }
        let slot = self.shared_slot(buffer, loc);
        let part = |index: u32| {
            let mut place = slot.clone();
            place.projections.push(Projection::Field(index));
            place
        };
        let counter = match op {
            SharedOp::Weak | SharedOp::SetWeak | SharedOp::AddWeak | SharedOp::SubWeak => part(1),
            _ => part(0),
        };
        Ok(Some(match op {
            SharedOp::Get | SharedOp::GetMut => {
                let mutable = op == SharedOp::GetMut;
                self.temp(
                    IrType::ptr(mutable, value_type),
                    Rvalue::Ref {
                        mutable,
                        place: part(2),
                    },
                    loc,
                )
            }
            SharedOp::Strong | SharedOp::Weak => self.temp(USIZE, Rvalue::AtomicLoad(counter), loc),
            SharedOp::SetStrong | SharedOp::SetWeak => {
                let Some(n) = values.next() else {
                    return Err(self.error(call.span, "a `RawShared` count without its value"));
                };
                self.assign(counter, Rvalue::Use(n), loc);
                return Ok(unit);
            }
            SharedOp::AddStrong | SharedOp::SubStrong | SharedOp::AddWeak | SharedOp::SubWeak => {
                let Some(n) = values.next() else {
                    return Err(self.error(call.span, "a `RawShared` count without its change"));
                };
                let rmw = match op {
                    SharedOp::AddStrong | SharedOp::AddWeak => AtomicOp::Add,
                    _ => AtomicOp::Sub,
                };
                self.temp(USIZE, Rvalue::AtomicRmw(rmw, counter, n), loc)
            }
            SharedOp::CompareStrong => {
                let (Some(expected), Some(new)) = (values.next(), values.next()) else {
                    return Err(
                        self.error(call.span, "`RawShared.compareStrong` without its counts")
                    );
                };
                let pair = self.local(IrType::Tuple(vec![USIZE, IrType::Bool]), None);
                self.assign(
                    Place::local(pair),
                    Rvalue::CompareExchange {
                        place: counter,
                        expected,
                        new,
                    },
                    loc,
                );
                let mut stored = Place::local(pair);
                stored.projections.push(Projection::Field(1));
                Operand::Copy(stored)
            }
            SharedOp::Take => self.temp(value_type, Rvalue::Use(Operand::Move(part(2))), loc),
            SharedOp::Destroy => {
                self.statement_kind(StatementKind::Drop(part(2)), loc);
                return Ok(unit);
            }
            SharedOp::Init => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawShared.init` without its value"));
                };
                let block =
                    Rvalue::Aggregate(AggregateKind::Tuple, vec![count(1), count(1), value]);
                self.assign(slot, block, loc);
                return Ok(unit);
            }
            SharedOp::New | SharedOp::Free | SharedOp::Empty | SharedOp::TryAllocate => {
                return Err(self.error(call.span, "a `RawShared` operation lowered twice"))
            }
        }))
    }

    /// The block's one slot, `buffer[_i]` with `_i` 0.
    /// `place`, of the IR type `ty` and the checked type `checked`, followed
    /// through its references, boxes and `Rc`s to what `member` is on
    /// (02 §06.04, 02 §07.06).
    pub(super) fn read_through(
        &mut self,
        place: Place,
        ty: IrType,
        mut checked: Option<Type>,
        member: Member<'_>,
        loc: Loc,
    ) -> (Place, IrType) {
        let (mut place, mut ty) = self.deref_all(place, ty);
        loop {
            let (key, inner) = loop {
                match checked {
                    Some(Type::Reference { target, .. }) => checked = Some(*target),
                    Some(Type::Named(key, mut arguments)) if !arguments.is_empty() => {
                        match crate::typecheck::read_through_entry(&key) {
                            // A box is a pointer `deref_all` follows.
                            Some(entry) if entry.owns => checked = Some(arguments.swap_remove(0)),
                            Some(_) => break (key, arguments.swap_remove(0)),
                            None => return (place, ty),
                        }
                    }
                    _ => return (place, ty),
                }
            };
            let keeps = match member {
                Member::Field(name) => self.has_ir_field(&ty, name),
                Member::Method(name) => self.cx.index.methods.contains_key(&(key, name.to_owned())),
            };
            if keeps {
                return (place, ty);
            }
            let Some((value, value_type)) = self.shared_value(place.clone(), &ty, loc) else {
                return (place, ty);
            };
            (place, ty) = self.deref_all(value, value_type);
            checked = Some(inner);
        }
    }

    /// The value an `Rc` at `place` shares, the third part of its block's
    /// one slot (04 §11.02), or that a `RefCell` guard borrows, through its
    /// first field.
    pub(super) fn shared_value(
        &mut self,
        mut place: Place,
        ty: &IrType,
        loc: Loc,
    ) -> Option<(Place, IrType)> {
        let IrType::Named(index) = ty else {
            return None;
        };
        let TypeDefKind::Record(fields) = &self.cx.module.types.get(*index as usize)?.kind else {
            return None;
        };
        let slot_type = match &fields.first()?.ty {
            IrType::Buffer(slot_type) => slot_type,
            IrType::Ptr { target, .. } => {
                let target = (**target).clone();
                place.projections.push(Projection::Field(0));
                place.projections.push(Projection::Deref);
                return Some((place, target));
            }
            _ => return None,
        };
        let IrType::Tuple(parts) = &**slot_type else {
            return None;
        };
        let value_type = parts.get(2)?.clone();
        place.projections.push(Projection::Field(0));
        let mut slot = self.shared_slot(place, loc);
        slot.projections.push(Projection::Field(2));
        Some((slot, value_type))
    }

    fn has_ir_field(&self, ty: &IrType, name: &str) -> bool {
        let IrType::Named(index) = ty else {
            return false;
        };
        matches!(
            self.cx.module.types.get(*index as usize).map(|def| &def.kind),
            Some(TypeDefKind::Record(fields)) if fields.iter().any(|field| field.name == name)
        )
    }

    pub(super) fn shared_slot(&mut self, buffer: Place, loc: Loc) -> Place {
        let index = self.local(USIZE, None);
        self.assign(Place::local(index), Rvalue::Use(count(0)), loc);
        let mut slot = buffer;
        slot.projections.push(Projection::Index(index));
        slot
    }
}
