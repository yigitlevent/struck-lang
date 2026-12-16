//! `RawCell`'s operations (02 §06.04): a cell is a record of one field whose
//! type is marked `collection cell`, so the field is written through `&`
//! (04 §11.02).

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{
    AggregateKind, AtomicOp, Constant, IrType, Loc, Operand, Place, Projection, Rvalue,
    StatementKind,
};
use crate::project::CellOp;

impl<'a> FnLowerer<'_, 'a> {
    /// `Mem.replace(mut place, value)`: moves the old value out of the
    /// place, then puts `value` in (02 §06.01.03).
    pub(super) fn mem_replace(
        &mut self,
        call: &'a Expression,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let [place, value] = arguments else {
            return Err(self.error(call.span, "`Mem.replace` without its two arguments"));
        };
        let pointer = self.type_of(place)?;
        let IrType::Ptr { target, .. } = &pointer else {
            return Err(self.error(call.span, "`Mem.replace` on a non-reference"));
        };
        let value_type = (**target).clone();
        let Some(reference) = self.expression(place)? else {
            return Ok(None);
        };
        let Some(value) = self.expression(value)? else {
            return Ok(None);
        };
        let holder = self.local(pointer.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(reference), loc);
        let mut slot = Place::local(holder);
        slot.projections.push(Projection::Deref);
        let old = self.temp(value_type, Rvalue::Use(Operand::Move(slot.clone())), loc);
        self.assign(slot, Rvalue::Use(value), loc);
        Ok(Some(old))
    }

    /// `RawCell.name(arguments)`.
    pub(super) fn raw_cell(
        &mut self,
        call: &'a Expression,
        op: CellOp,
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
        let mut values = values.into_iter();
        let Some(first) = values.next() else {
            return Err(self.error(call.span, "a `RawCell` operation without its arguments"));
        };
        if op == CellOp::New {
            let ty = self.type_of(call)?;
            let IrType::Named(index) = ty else {
                return Err(self.error(call.span, "`RawCell.new` that isn't a cell"));
            };
            return Ok(Some(self.temp(
                ty,
                Rvalue::Aggregate(AggregateKind::Record(index), vec![first]),
                loc,
            )));
        }
        // The other operations take `&RawCell<T>`: the value is its field.
        let pointer = self.type_of(&arguments[0])?;
        let IrType::Ptr { target, .. } = &pointer else {
            return Err(self.error(call.span, "a `RawCell` operation on a non-reference"));
        };
        let value_type = match &**target {
            IrType::Named(index) => match &self.cx.module.types[*index as usize].kind {
                crate::ir::TypeDefKind::Record(fields) => fields.first().map(|f| f.ty.clone()),
                _ => None,
            },
            _ => None,
        };
        let Some(value_type) = value_type else {
            return Err(self.error(call.span, "a `RawCell` operation on a non-cell"));
        };
        // `through` gives the cell back, for a guard's `drop` (02 §06.04).
        if op == CellOp::Through {
            return Ok(Some(self.temp(pointer, Rvalue::Use(first), loc)));
        }
        let holder = self.local(pointer.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(first), loc);
        let mut field = Place::local(holder);
        field.projections.push(Projection::Deref);
        field.projections.push(Projection::Field(0));
        Ok(Some(match op {
            CellOp::Get | CellOp::GetMut | CellOp::GetMutThrough => {
                let mutable = op != CellOp::Get;
                self.temp(
                    IrType::ptr(mutable, value_type),
                    Rvalue::Ref {
                        mutable,
                        place: field,
                    },
                    loc,
                )
            }
            CellOp::Replace => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawCell.replace` without its value"));
                };
                let old = self.temp(value_type, Rvalue::Use(Operand::Move(field.clone())), loc);
                self.assign(field, Rvalue::Use(value), loc);
                old
            }
            CellOp::Load => self.temp(value_type, Rvalue::AtomicLoad(field), loc),
            CellOp::Store => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawCell.store` without its value"));
                };
                self.statement_kind(StatementKind::AtomicStore(field, value), loc);
                Operand::Const(Constant::Unit)
            }
            CellOp::Swap
            | CellOp::FetchAdd
            | CellOp::FetchSub
            | CellOp::FetchAnd
            | CellOp::FetchOr => {
                let Some(value) = values.next() else {
                    return Err(self.error(
                        call.span,
                        "an atomic `RawCell` operation without its operand",
                    ));
                };
                let rmw = match op {
                    CellOp::Swap => AtomicOp::Xchg,
                    CellOp::FetchAdd => AtomicOp::Add,
                    CellOp::FetchSub => AtomicOp::Sub,
                    CellOp::FetchAnd => AtomicOp::And,
                    _ => AtomicOp::Or,
                };
                self.temp(value_type, Rvalue::AtomicRmw(rmw, field, value), loc)
            }
            CellOp::CompareSwap => {
                let (Some(expected), Some(new)) = (values.next(), values.next()) else {
                    return Err(self.error(call.span, "`RawCell.compareSwap` without its values"));
                };
                let pair = self.local(IrType::Tuple(vec![value_type, IrType::Bool]), None);
                self.assign(
                    Place::local(pair),
                    Rvalue::CompareExchange {
                        place: field,
                        expected,
                        new,
                    },
                    loc,
                );
                let mut found = Place::local(pair);
                found.projections.push(Projection::Field(0));
                Operand::Copy(found)
            }
            CellOp::Wait | CellOp::Wake => {
                let Some(value) = values.next() else {
                    return Err(self.error(call.span, "`RawCell.wait` or `wake` without its value"));
                };
                let word = IrType::ptr(true, value_type);
                let at = self.temp(
                    word.clone(),
                    Rvalue::Ref {
                        mutable: true,
                        place: field,
                    },
                    loc,
                );
                let symbol = if op == CellOp::Wait {
                    crate::runtime::WAIT
                } else {
                    crate::runtime::WAKE
                };
                self.runtime_call(
                    symbol,
                    vec![(at, word), (value, IrType::Int(crate::ir::IntKind::U32))],
                    IrType::Unit,
                    loc,
                );
                Operand::Const(Constant::Unit)
            }
            CellOp::New | CellOp::Through => {
                return Err(self.error(call.span, "a `RawCell` operation lowered twice"))
            }
        }))
    }
}
