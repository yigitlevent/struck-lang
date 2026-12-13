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
            ProcessOp::End => match values.first() {
                Some(Value::Int(code, _)) => Err(Flow::Abort(Abort::Exit {
                    code: i32::try_from(*code).unwrap_or_default(),
                    range,
                })),
                _ => fault("`RawProcess.end` without its code"),
            },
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
