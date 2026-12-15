//! `RawConsole`'s operations (02 §07.06.09): each is a call of the C
//! runtime, which holds what it read of standard input.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Constant, IntKind, IrType, Loc, Operand};
use crate::project::ConsoleOp;
use crate::runtime::{
    CONSOLE_BUFFERED, CONSOLE_ERROR, CONSOLE_FLUSH, CONSOLE_READ_BYTE, CONSOLE_WRITE_BYTE,
};

impl<'a> FnLowerer<'_, 'a> {
    /// `RawConsole.name(arguments)`.
    pub(super) fn raw_console(
        &mut self,
        op: ConsoleOp,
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
        let mut next = |ty: IrType| (values.next().unwrap_or(Operand::Const(Constant::Unit)), ty);
        let value = match op {
            ConsoleOp::ReadByte => self.runtime_call(
                CONSOLE_READ_BYTE,
                Vec::new(),
                IrType::Int(IntKind::I32),
                loc,
            ),
            ConsoleOp::Buffered => self.runtime_call(
                CONSOLE_BUFFERED,
                Vec::new(),
                IrType::Int(IntKind::Usize),
                loc,
            ),
            ConsoleOp::WriteByte => {
                let byte = next(IrType::Int(IntKind::U8));
                self.runtime_call(CONSOLE_WRITE_BYTE, vec![byte], IrType::Unit, loc)
            }
            ConsoleOp::Flush => self.runtime_call(CONSOLE_FLUSH, Vec::new(), IrType::Unit, loc),
            ConsoleOp::Error => {
                let message = next(IrType::ptr(false, IrType::Str));
                self.runtime_call(CONSOLE_ERROR, vec![message], IrType::Unit, loc)
            }
        };
        Ok(Some(value))
    }
}
