//! `RawNet`'s operations (02 §07.06.19): each is a call of the C runtime,
//! which asks the resolver and keeps what it found.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Constant, IntKind, IrType, Loc, Operand};
use crate::project::NetOp;
use crate::runtime::{NET_ADDRESS_BYTE, NET_ADDRESS_LENGTH, NET_COUNT, NET_LOOKUP};

impl<'a> FnLowerer<'_, 'a> {
    /// `RawNet.name(arguments)`.
    pub(super) fn raw_net(
        &mut self,
        op: NetOp,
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
        let word = IrType::Int(IntKind::Usize);
        let mut values = values.into_iter();
        let mut next = |ty: &IrType| {
            (
                values.next().unwrap_or(Operand::Const(Constant::Unit)),
                ty.clone(),
            )
        };
        let value = match op {
            NetOp::Lookup => {
                let host = next(&IrType::ptr(false, IrType::Str));
                self.runtime_call(NET_LOOKUP, vec![host], IrType::Int(IntKind::I32), loc)
            }
            NetOp::Count => self.runtime_call(NET_COUNT, Vec::new(), word, loc),
            NetOp::AddressLength => {
                let index = next(&word);
                self.runtime_call(NET_ADDRESS_LENGTH, vec![index], word, loc)
            }
            NetOp::AddressByte => {
                let arguments = vec![next(&word), next(&word)];
                self.runtime_call(NET_ADDRESS_BYTE, arguments, IrType::Int(IntKind::U8), loc)
            }
        };
        Ok(Some(value))
    }
}
