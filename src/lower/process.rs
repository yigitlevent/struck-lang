//! `RawProcess`'s operations (02 §07.06.10): each is a call of the C
//! runtime, which keeps the arguments and reads the environment.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Callee, CmpOp, Constant, IntKind, IrType, Loc, Operand, Rvalue, TerminatorKind};
use crate::project::ProcessOp;
use crate::runtime::{ARG_BYTE, ARG_COUNT, ARG_LENGTH, ENTROPY, EXIT, VAR_BYTE, VAR_LENGTH};

impl<'a> FnLowerer<'_, 'a> {
    /// `RawProcess.name(arguments)`.
    pub(super) fn raw_process(
        &mut self,
        op: ProcessOp,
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
        let byte = IrType::Int(IntKind::U8);
        let length = IrType::Int(IntKind::I64);
        let text = IrType::ptr(false, IrType::Str);
        let mut values = values.into_iter();
        let mut next = |ty: &IrType| {
            (
                values.next().unwrap_or(Operand::Const(Constant::Unit)),
                ty.clone(),
            )
        };
        let value = match op {
            ProcessOp::ArgCount => self.runtime_call(ARG_COUNT, Vec::new(), word, loc),
            ProcessOp::ArgLength => {
                let index = next(&word);
                self.runtime_call(ARG_LENGTH, vec![index], word, loc)
            }
            ProcessOp::ArgByte => {
                let arguments = vec![next(&word), next(&word)];
                self.runtime_call(ARG_BYTE, arguments, byte, loc)
            }
            ProcessOp::HasVar => {
                let name = next(&text);
                let found = self.runtime_call(VAR_LENGTH, vec![name], length, loc);
                let zero = Operand::Const(Constant::Int(0, IntKind::I64));
                self.temp(IrType::Bool, Rvalue::Compare(CmpOp::Ge, found, zero), loc)
            }
            ProcessOp::VarLength => {
                let name = next(&text);
                let found = self.runtime_call(VAR_LENGTH, vec![name], length.clone(), loc);
                self.temp(
                    word.clone(),
                    Rvalue::Cast(crate::ir::CastKind::IntToInt, found, word),
                    loc,
                )
            }
            ProcessOp::VarByte => {
                let arguments = vec![next(&text), next(&word)];
                self.runtime_call(VAR_BYTE, arguments, byte, loc)
            }
            ProcessOp::Entropy => {
                self.runtime_call(ENTROPY, Vec::new(), IrType::Int(IntKind::U64), loc)
            }
            ProcessOp::End => {
                let code = next(&IrType::Int(IntKind::I32));
                self.cx.runtime_extern(EXIT, vec![code.1], IrType::Never);
                self.terminate(
                    TerminatorKind::Call {
                        callee: Callee::Direct(EXIT.to_owned()),
                        args: vec![code.0],
                        destination: None,
                        next: None,
                    },
                    loc,
                );
                return Ok(None);
            }
        };
        Ok(Some(value))
    }
}
