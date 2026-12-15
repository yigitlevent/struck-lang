//! The resolver in the interpreter (02 §07.06.19): a lookup reads the
//! run's `hosts` (04 §11.01.06 "Run inputs").

use super::transform::usize_value;
use super::*;
use crate::interp::inputs::InputError;
use crate::project::NetOp;

impl<'a> Interpreter<'a> {
    /// `RawNet.name(values)`.
    pub(super) fn raw_net(&mut self, op: NetOp, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let index = |at: usize| -> Eval<'a, usize> {
            values.get(at).map_or_else(
                || fault("a `RawNet` operation is missing an argument"),
                collections::index_of,
            )
        };
        match op {
            NetOp::Lookup => {
                let host = match values.first() {
                    Some(host) => self.text_of(host)?,
                    None => return fault("a `RawNet` lookup without its host"),
                };
                // 1 is the status of a host not found (02 §07.06.19).
                let status = match self.inputs.resolve(&host) {
                    Ok(()) => 0,
                    Err(InputError::NotFound | InputError::EndOfInput) => 1,
                };
                Ok(Value::Int(
                    status,
                    IntType::of(&Type::Integer {
                        signed: true,
                        bits: 32,
                    })
                    .expect("i32"),
                ))
            }
            NetOp::Count => Ok(usize_value(self.inputs.found().len())),
            NetOp::AddressLength => Ok(usize_value(self.found_address(index(0)?)?.len())),
            NetOp::AddressByte => {
                let address = self.found_address(index(0)?)?;
                match address.get(index(1)?) {
                    Some(byte) => Ok(Value::Int(
                        i128::from(*byte),
                        IntType::of(&Type::Integer {
                            signed: false,
                            bits: 8,
                        })
                        .expect("u8"),
                    )),
                    None => fault("a `RawNet` byte past the address"),
                }
            }
        }
    }

    fn found_address(&self, index: usize) -> Eval<'a, Vec<u8>> {
        match self.inputs.found().get(index) {
            Some(address) => Ok(address.clone()),
            None => fault(format!("no address {index} found")),
        }
    }
}
