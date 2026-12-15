//! `RawFile`'s operations (02 §07.06.21): each is a call of the C runtime,
//! which keeps each open file behind its handle.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Constant, IntKind, IrType, Loc, Operand};
use crate::project::FileOp;
use crate::runtime::{
    FILE_CLOSE, FILE_FLUSH, FILE_LAST_ERROR, FILE_OPEN, FILE_POSITION, FILE_READ_BYTE, FILE_REMOVE,
    FILE_RENAME, FILE_SEEK, FILE_SYNC, FILE_WRITE_BYTE,
};

impl<'a> FnLowerer<'_, 'a> {
    /// `RawFile.name(arguments)`.
    pub(super) fn raw_file(
        &mut self,
        op: FileOp,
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
        let text = IrType::ptr(false, IrType::Str);
        let handle = IrType::Int(IntKind::I64);
        let status = IrType::Int(IntKind::I32);
        let mut values = values.into_iter();
        let mut next = |ty: &IrType| {
            (
                values.next().unwrap_or(Operand::Const(Constant::Unit)),
                ty.clone(),
            )
        };
        let (symbol, arguments, result) = match op {
            FileOp::Open => (
                FILE_OPEN,
                vec![next(&text), next(&IrType::Int(IntKind::U32))],
                handle,
            ),
            FileOp::ReadByte => (FILE_READ_BYTE, vec![next(&handle)], status),
            FileOp::WriteByte => (
                FILE_WRITE_BYTE,
                vec![next(&handle), next(&IrType::Int(IntKind::U8))],
                status,
            ),
            FileOp::Seek => (
                FILE_SEEK,
                vec![next(&handle), next(&IrType::Int(IntKind::U64))],
                status,
            ),
            FileOp::Position => (FILE_POSITION, vec![next(&handle)], handle),
            FileOp::Flush => (FILE_FLUSH, vec![next(&handle)], status),
            FileOp::Sync => (FILE_SYNC, vec![next(&handle)], status),
            FileOp::Close => (FILE_CLOSE, vec![next(&handle)], status),
            FileOp::Rename => (FILE_RENAME, vec![next(&text), next(&text)], status),
            FileOp::Remove => (FILE_REMOVE, vec![next(&text)], status),
            FileOp::LastError => (FILE_LAST_ERROR, Vec::new(), status),
        };
        Ok(Some(self.runtime_call(symbol, arguments, result, loc)))
    }
}
