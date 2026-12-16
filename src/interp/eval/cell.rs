//! `RawCell`, the value `Cell` and `RefCell` change through `&Self`
//! (02 §06.04): a record of one field, which the interpreter writes through
//! any reference.

use super::*;
use crate::project::CellOp;

impl<'a> Interpreter<'a> {
    /// `Mem.replace(mut place, value)`: puts `value` in the place and gives
    /// the old value back (02 §06.01.03).
    pub(super) fn mem_replace(&mut self, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let (Some(place), Some(value)) = (values.next(), values.next()) else {
            return fault("`Mem.replace` is missing an argument");
        };
        let target = self.target(&place)?;
        with_place(&target, |old| std::mem::replace(old, value))
    }

    pub(super) fn raw_cell(&mut self, op: CellOp, values: Vec<Value<'a>>) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values
                .next()
                .map_or_else(|| fault("a `RawCell` operation is missing an argument"), Ok)
        };
        let first = next()?;
        if op == CellOp::New {
            return Ok(Value::Record {
                ty: SymbolKey {
                    module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                    name: "RawCell".to_owned(),
                    kind: SymbolKind::Type,
                },
                fields: vec![("value".to_owned(), first)],
            });
        }
        if op == CellOp::Through {
            return Ok(Value::Ref(self.target(&first)?));
        }
        let field = self.target(&first)?.step(Step::Field(0));
        Ok(match op {
            CellOp::Get | CellOp::GetMut | CellOp::GetMutThrough => Value::Ref(field),
            CellOp::Replace => {
                let value = next()?;
                with_place(&field, |old| std::mem::replace(old, value))?
            }
            CellOp::Load => with_place(&field, |value| value.clone())?,
            CellOp::Store => {
                let value = next()?;
                with_place(&field, |old| *old = value)?;
                Value::Unit
            }
            CellOp::Swap => {
                let value = next()?;
                with_place(&field, |old| std::mem::replace(old, value))?
            }
            CellOp::CompareSwap => {
                let (expected, new) = (next()?, next()?);
                with_place(&field, |old| {
                    let found = old.clone();
                    if same_word(&found, &expected) {
                        *old = new;
                    }
                    found
                })?
            }
            CellOp::FetchAdd | CellOp::FetchSub | CellOp::FetchAnd | CellOp::FetchOr => {
                let Value::Int(n, _) = next()? else {
                    return fault("an atomic operation on a value that isn't an integer");
                };
                with_place(&field, |old| match old {
                    Value::Int(value, kind) => {
                        let found = Value::Int(*value, *kind);
                        let changed = match op {
                            CellOp::FetchAdd => value.wrapping_add(n),
                            CellOp::FetchSub => value.wrapping_sub(n),
                            CellOp::FetchAnd => *value & n,
                            _ => *value | n,
                        };
                        *value = kind.wrap(changed);
                        Some(found)
                    }
                    _ => None,
                })?
                .map_or_else(
                    || fault("an atomic operation on a value that isn't an integer"),
                    Ok,
                )?
            }
            // The interpreter runs a thread to its end when it is spawned
            // (03 §10.01), so a value another thread must change first
            // never changes.
            CellOp::Wait => {
                let expected = next()?;
                if with_place(&field, |value| same_word(value, &expected))? {
                    return fault(
                        "waits for a lock another thread holds: the interpreter runs each thread to its end when it is spawned",
                    );
                }
                Value::Unit
            }
            CellOp::Wake => Value::Unit,
            CellOp::Through => return fault("a `RawCell` operation run twice"),
            CellOp::New => return fault("a `RawCell` operation run twice"),
        })
    }
}

/// Whether two values are the same integer, or pointers to the same place
/// (02 §06.06), for `compareSwap` and `wait`.
fn same_word<'a>(a: &Value<'a>, b: &Value<'a>) -> bool {
    match (a, b) {
        (Value::Int(x, _), Value::Int(y, _)) => x == y,
        (Value::Pointer(x), Value::Pointer(y)) => Rc::ptr_eq(&x.slot, &y.slot) && x.path == y.path,
        _ => false,
    }
}
