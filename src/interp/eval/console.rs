//! The console in the interpreter (02 §07.06.09): standard input is the
//! run's `lines`, each with its `\n` (04 §11.01.06 "Run inputs"), and the
//! run keeps standard output and standard error apart from `print`.

use super::transform::usize_value;
use super::*;
use crate::project::ConsoleOp;

impl<'a> Interpreter<'a> {
    /// `RawConsole.name(values)`.
    pub(super) fn raw_console(
        &mut self,
        op: ConsoleOp,
        values: Vec<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        match op {
            ConsoleOp::ReadByte => {
                let byte = self.inputs.read_byte().map_or(-1, i128::from);
                Ok(Value::Int(
                    byte,
                    IntType::of(&Type::Integer {
                        signed: true,
                        bits: 32,
                    })
                    .expect("i32"),
                ))
            }
            ConsoleOp::Buffered => Ok(usize_value(self.inputs.buffered())),
            ConsoleOp::WriteByte => match values.first() {
                Some(Value::Int(byte, _)) => {
                    self.output.push(u8::try_from(*byte).unwrap_or_default());
                    Ok(Value::Unit)
                }
                _ => fault("`RawConsole.writeByte` without its byte"),
            },
            ConsoleOp::Flush => Ok(Value::Unit),
            ConsoleOp::Error => {
                let message = match values.first() {
                    Some(message) => self.text_of(message)?,
                    None => return fault("`RawConsole.error` without its message"),
                };
                self.errors.push(message);
                Ok(Value::Unit)
            }
        }
    }
}
