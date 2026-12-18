//! `RawFile`'s operations (02 §07.06.21, 02 §07.06.23): each is a call of the C runtime,
//! which keeps each open file behind its handle.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Constant, IntKind, IrType, Loc, Operand};
use crate::project::FileOp;
use crate::runtime::{
    FILE_CANONICAL, FILE_CLOSE, FILE_CURRENT, FILE_FLUSH, FILE_KIND, FILE_LAST_ERROR, FILE_LIST,
    FILE_MAKE_FOLDER, FILE_MODIFIED, FILE_NAME_BYTE, FILE_NAME_LENGTH, FILE_OPEN, FILE_POSITION,
    FILE_READ_BYTE, FILE_REMOVE, FILE_REMOVE_FOLDER, FILE_RENAME, FILE_SEEK, FILE_SET_PERMISSIONS,
    FILE_SIZE, FILE_SYNC, FILE_SYSTEM, FILE_WRITE_BYTE,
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
        let word = IrType::Int(IntKind::Usize);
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
            FileOp::System => (FILE_SYSTEM, Vec::new(), status),
            FileOp::Kind => (FILE_KIND, vec![next(&text), next(&IrType::Bool)], status),
            FileOp::Size => (FILE_SIZE, vec![next(&text)], handle),
            FileOp::Modified => (FILE_MODIFIED, vec![next(&text)], handle),
            FileOp::MakeFolder => (FILE_MAKE_FOLDER, vec![next(&text)], status),
            FileOp::RemoveFolder => (FILE_REMOVE_FOLDER, vec![next(&text)], status),
            FileOp::SetPermissions => (
                FILE_SET_PERMISSIONS,
                vec![next(&text), next(&IrType::Int(IntKind::U32))],
                status,
            ),
            FileOp::List => (FILE_LIST, vec![next(&text)], handle),
            FileOp::Current => (FILE_CURRENT, Vec::new(), handle),
            FileOp::Canonical => (FILE_CANONICAL, vec![next(&text)], handle),
            FileOp::NameLength => (FILE_NAME_LENGTH, vec![next(&word)], word),
            FileOp::NameByte => (
                FILE_NAME_BYTE,
                vec![next(&word), next(&word)],
                IrType::Int(IntKind::U8),
            ),
        };
        Ok(Some(self.runtime_call(symbol, arguments, result, loc)))
    }
}
