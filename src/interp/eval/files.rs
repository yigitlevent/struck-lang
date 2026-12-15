//! Files and folders in the interpreter (02 §07.06.21, 02 §07.06.23): the
//! run's in-memory files and folders (04 §11.01.06 "Run inputs"), by handle
//! or by path.

use super::transform::usize_value;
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
            FileOp::Kind => {
                let path = self.file_path(&values, 0)?;
                let follow = matches!(values.get(1), Some(Value::Bool(true)));
                status(self.inputs.path_kind(&path, follow))
            }
            FileOp::Size => {
                let path = self.file_path(&values, 0)?;
                Ok(int(self.inputs.file_size(&path), 64))
            }
            FileOp::Modified => {
                let path = self.file_path(&values, 0)?;
                Ok(int(self.inputs.file_modified(&path), 64))
            }
            FileOp::MakeFolder => {
                let path = self.file_path(&values, 0)?;
                status(self.inputs.make_folder(&path))
            }
            FileOp::RemoveFolder => {
                let path = self.file_path(&values, 0)?;
                status(self.inputs.remove_folder(&path))
            }
            FileOp::SetPermissions => {
                let path = self.file_path(&values, 0)?;
                status(self.inputs.set_permissions(&path))
            }
            FileOp::List => {
                let path = self.file_path(&values, 0)?;
                Ok(int(self.inputs.list_folder(&path), 64))
            }
            FileOp::Current => Ok(int(self.inputs.current_folder(), 64)),
            FileOp::Canonical => {
                let path = self.file_path(&values, 0)?;
                Ok(int(self.inputs.canonical_path(&path), 64))
            }
            FileOp::NameLength => {
                let index = collections::index_of(values.first().unwrap_or(&Value::Unit))?;
                match self.inputs.names().get(index) {
                    Some(name) => Ok(usize_value(name.len())),
                    None => fault(format!("no name {index} listed")),
                }
            }
            FileOp::NameByte => {
                let index = collections::index_of(values.first().unwrap_or(&Value::Unit))?;
                let at = collections::index_of(values.get(1).unwrap_or(&Value::Unit))?;
                match self.inputs.names().get(index).and_then(|name| name.get(at)) {
                    Some(byte) => Ok(Value::Int(
                        i128::from(*byte),
                        IntType::of(&Type::Integer {
                            signed: false,
                            bits: 8,
                        })
                        .expect("u8"),
                    )),
                    None => fault("a `RawFile` name byte past the name"),
                }
            }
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
