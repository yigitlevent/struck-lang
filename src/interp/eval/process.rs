//! The process in the interpreter (02 §07.06.10): its arguments are the
//! program's name and the run's `arguments`, its variables the run's
//! `environment` (04 §11.01.06 "Run inputs").

use super::transform::usize_value;
use super::*;
use crate::project::ProcessOp;

impl<'a> Interpreter<'a> {
    /// `RawProcess.name(values)`.
    pub(super) fn raw_process(
        &mut self,
        op: ProcessOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let index = |at: usize| -> Eval<'a, usize> {
            values.get(at).map_or_else(
                || fault("a `RawProcess` operation is missing an argument"),
                collections::index_of,
            )
        };
        match op {
            ProcessOp::ArgCount => Ok(usize_value(self.inputs.arguments().len() + 1)),
            ProcessOp::ArgLength => Ok(usize_value(self.argument(index(0)?)?.len())),
            ProcessOp::ArgByte => {
                let argument = self.argument(index(0)?)?;
                byte(argument.as_bytes(), index(1)?)
            }
            ProcessOp::HasVar | ProcessOp::VarLength | ProcessOp::VarByte => {
                let name = match values.first() {
                    Some(name) => self.text_of(name)?,
                    None => return fault("a `RawProcess` variable without its name"),
                };
                let value = self.inputs.variable(&name).map(str::to_owned);
                match (op, value) {
                    (ProcessOp::HasVar, value) => Ok(Value::Bool(value.is_some())),
                    (ProcessOp::VarLength, Some(value)) => Ok(usize_value(value.len())),
                    (ProcessOp::VarByte, Some(value)) => byte(value.as_bytes(), index(1)?),
                    _ => fault(format!("no variable `{name}` to read")),
                }
            }
            ProcessOp::Entropy => Ok(Value::Int(
                i128::from(self.inputs.read_entropy()),
                IntType::of(&Type::Integer {
                    signed: false,
                    bits: 64,
                })
                .expect("u64"),
            )),
            ProcessOp::CommandBegin => {
                let program = self.text_arg(&values, 0)?;
                self.inputs.process_begin(&program);
                Ok(Value::Unit)
            }
            ProcessOp::CommandArgument => {
                let argument = self.text_arg(&values, 0)?;
                self.inputs.process_argument(&argument);
                Ok(Value::Unit)
            }
            // A scripted start matches its program and arguments only.
            ProcessOp::CommandVariable | ProcessOp::CommandFolder => Ok(Value::Unit),
            ProcessOp::Start => {
                let piped = matches!(values.first(), Some(Value::Bool(true)));
                Ok(int(self.inputs.process_start(piped), 64))
            }
            ProcessOp::Pipe => {
                let which = u32::try_from(number(&values, 1)?).unwrap_or(u32::MAX);
                Ok(int(self.inputs.process_pipe(handle(&values)?, which), 64))
            }
            ProcessOp::PipeRead => Ok(int(i64::from(self.inputs.pipe_read(handle(&values)?)), 32)),
            ProcessOp::PipeBuffered => Ok(usize_value(self.inputs.pipe_buffered(handle(&values)?))),
            ProcessOp::PipeWrite => {
                Ok(int(i64::from(self.inputs.pipe_write(handle(&values)?)), 32))
            }
            ProcessOp::PipeClose => {
                Ok(int(i64::from(self.inputs.pipe_close(handle(&values)?)), 32))
            }
            ProcessOp::PipeMove => Ok(int(self.inputs.pipe_move(handle(&values)?), 64)),
            // A scripted child's output is all there at once.
            ProcessOp::Drain => Ok(int(0, 32)),
            ProcessOp::Wait => Ok(int(self.inputs.process_wait(handle(&values)?), 64)),
            ProcessOp::Kill => Ok(int(
                i64::from(self.inputs.process_kill(handle(&values)?)),
                32,
            )),
            ProcessOp::Release => {
                self.inputs.process_release(handle(&values)?);
                Ok(Value::Unit)
            }
            ProcessOp::Executable => {
                let name = self.checked.program_name();
                Ok(int(self.inputs.executable(&name), 64))
            }
            ProcessOp::End => match values.first() {
                Some(Value::Int(code, _)) => Err(Flow::Abort(Abort::Exit {
                    code: i32::try_from(*code).unwrap_or_default(),
                    range,
                })),
                _ => fault("`RawProcess.end` without its code"),
            },
        }
    }

    /// The text of the argument at `at`.
    fn text_arg(&self, values: &[Value<'a>], at: usize) -> Eval<'a, String> {
        match values.get(at) {
            Some(text) => self.text_of(text),
            None => fault("a `RawProcess` operation is missing its text"),
        }
    }

    /// The argument at `index`: the program's name first.
    fn argument(&self, index: usize) -> Eval<'a, String> {
        if index == 0 {
            return Ok(self.checked.program_name());
        }
        self.inputs
            .arguments()
            .get(index - 1)
            .cloned()
            .map_or_else(|| fault(format!("no argument {index}")), Ok)
    }
}

fn byte<'a>(bytes: &[u8], at: usize) -> Eval<'a, Value<'a>> {
    match bytes.get(at) {
        Some(byte) => Ok(Value::Int(
            i128::from(*byte),
            IntType::of(&Type::Integer {
                signed: false,
                bits: 8,
            })
            .expect("u8"),
        )),
        None => fault(format!("no byte {at}")),
    }
}

/// An `i32` or `i64` value.
fn int<'a>(value: i64, bits: u16) -> Value<'a> {
    Value::Int(
        i128::from(value),
        IntType::of(&Type::Integer { signed: true, bits }).expect("a signed integer"),
    )
}

/// The integer at `at`.
fn number<'a>(values: &[Value<'a>], at: usize) -> Eval<'a, i128> {
    match values.get(at) {
        Some(Value::Int(value, _)) => Ok(*value),
        _ => fault("a `RawProcess` operation is missing a number"),
    }
}

/// The handle or child id that comes first.
fn handle<'a>(values: &[Value<'a>]) -> Eval<'a, i64> {
    Ok(i64::try_from(number(values, 0)?).unwrap_or(-1))
}
