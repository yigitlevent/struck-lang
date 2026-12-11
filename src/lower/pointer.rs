//! `Pointer` and `PointerMut` (02 §06.06): a pointer lowers to a reference
//! the checker doesn't track, `read` and `write` to a load and a store
//! through it, and `offset` to an element of the memory it points into.

use super::{FnLowerer, Lowered, Value};
use crate::ast::{Expression, ExpressionKind, UnaryOperator};
use crate::ir::{CastKind, Constant, IntKind, IrType, Loc, Operand, Place, Projection, Rvalue};
use crate::project::PointerOp;

impl<'a> FnLowerer<'_, 'a> {
    /// `Pointer.name(arguments)` or `PointerMut.name(arguments)`.
    pub(super) fn raw_pointer(
        &mut self,
        call: &'a Expression,
        op: PointerOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let Some(first) = arguments.first() else {
            return Err(self.error(call.span, "a pointer operation without its arguments"));
        };
        if op == PointerOp::Of {
            let IrType::Ptr { mutable, .. } = self.type_of(call)? else {
                return Err(self.error(call.span, "`of` that doesn't give a pointer"));
            };
            // The place itself, whether or not the checker added a borrow.
            let mut place = first;
            while let ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } = &place.kind
            {
                place = operand;
            }
            return self.borrow(place, mutable, false, loc);
        }
        let pointer_type = self.type_of(first)?;
        let IrType::Ptr { mutable, target } = pointer_type.clone() else {
            return Err(self.error(call.span, "a pointer operation on a value that isn't one"));
        };
        let Some(pointer) = self.expression(first)? else {
            return Ok(None);
        };
        let holder = self.local(pointer_type.clone(), None);
        self.assign(Place::local(holder), Rvalue::Use(pointer), loc);
        let mut pointee = Place::local(holder);
        pointee.projections.push(Projection::Deref);
        Ok(Some(match op {
            PointerOp::Read => self.temp(*target, Rvalue::Use(Operand::Copy(pointee)), loc),
            PointerOp::Write => {
                let Some(value) = arguments.get(1) else {
                    return Err(self.error(call.span, "`write` without its value"));
                };
                let Some(value) = self.expression(value)? else {
                    return Ok(None);
                };
                self.assign(pointee, Rvalue::Use(value), loc);
                Operand::Const(Constant::Unit)
            }
            PointerOp::Cast => {
                let result = self.type_of(call)?;
                self.temp(
                    result.clone(),
                    Rvalue::Cast(
                        CastKind::Address,
                        Operand::Copy(Place::local(holder)),
                        result,
                    ),
                    loc,
                )
            }
            // The memory as a buffer, and the address of its slot `n`.
            PointerOp::Offset => {
                let Some(count) = arguments.get(1) else {
                    return Err(self.error(call.span, "`offset` without its count"));
                };
                let Some(count) = self.expression(count)? else {
                    return Ok(None);
                };
                let usize = IrType::Int(IntKind::Usize);
                let index = self.local(usize.clone(), None);
                self.assign(
                    Place::local(index),
                    Rvalue::Cast(CastKind::IntToInt, count, usize),
                    loc,
                );
                let buffer_type = IrType::Buffer(target);
                let buffer = self.local(buffer_type.clone(), None);
                self.assign(
                    Place::local(buffer),
                    Rvalue::Cast(
                        CastKind::Address,
                        Operand::Copy(Place::local(holder)),
                        buffer_type,
                    ),
                    loc,
                );
                let mut slot = Place::local(buffer);
                slot.projections.push(Projection::Index(index));
                self.temp(
                    pointer_type,
                    Rvalue::Ref {
                        mutable,
                        place: slot,
                    },
                    loc,
                )
            }
            PointerOp::Of => return Err(self.error(call.span, "`of` lowered twice")),
        }))
    }
}
