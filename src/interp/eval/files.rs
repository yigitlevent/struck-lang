//! Files in the interpreter (02 §07.06.21): the run's in-memory files
//! (04 §11.01.06 "Run inputs"), by handle.

use super::*;
use crate::project::FileOp;

/// An `i32` or `i64` value.
fn int<'a>(value: i64, bits: u16) -> Value<'a> {
    Value::Int(
        i128::from(value),
        IntType::of(&Type::Integer { signed: true, bits }).expect("a signed integer"),
    )
}

impl<'a> Interpreter<'a> {
    /// `RawFile.name(values)`.
    pub(super) fn raw_file(&mut self, op: FileOp, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let number = |at: usize| -> Eval<'a, i128> {
            match values.get(at) {
                Some(Value::Int(value, _)) => Ok(*value),
                _ => fault("a `RawFile` operation is missing a number"),
            }
        };
        let handle = || -> Eval<'a, i64> { Ok(i64::try_from(number(0)?).unwrap_or(-1)) };
        let status = |value: i32| Ok(int(i64::from(value), 32));
        match op {
            FileOp::Open => {
                let path = self.file_path(&values, 0)?;
                let mode = u32::try_from(number(1)?).unwrap_or(u32::MAX);
                Ok(int(self.inputs.open_file(&path, mode), 64))
            }
            FileOp::ReadByte => {
                let handle = handle()?;
                status(self.inputs.read_file_byte(handle))
            }
            FileOp::WriteByte => {
                let (handle, byte) = (handle()?, u8::try_from(number(1)?).unwrap_or_default());
                status(self.inputs.write_file_byte(handle, byte))
            }
            FileOp::Seek => {
                let (handle, position) = (handle()?, u64::try_from(number(1)?).unwrap_or(u64::MAX));
                status(self.inputs.seek_file(handle, position))
            }
            FileOp::Position => {
                let handle = handle()?;
                Ok(int(self.inputs.file_position(handle), 64))
            }
            FileOp::Flush | FileOp::Sync => {
                let handle = handle()?;
                status(self.inputs.sync_file(handle))
            }
            FileOp::Close => {
                let handle = handle()?;
                status(self.inputs.close_file(handle))
            }
            FileOp::Rename => {
                let (source, target) = (self.file_path(&values, 0)?, self.file_path(&values, 1)?);
                status(self.inputs.rename_file(&source, &target))
            }
            FileOp::Remove => {
                let path = self.file_path(&values, 0)?;
                status(self.inputs.remove_file(&path))
            }
            FileOp::LastError => status(self.inputs.last_file_error()),
        }
    }

    /// The path text of the argument at `at`.
    fn file_path(&self, values: &[Value<'a>], at: usize) -> Eval<'a, String> {
        match values.get(at) {
            Some(path) => self.text_of(path),
            None => fault("a `RawFile` operation is missing its path"),
        }
    }
}
