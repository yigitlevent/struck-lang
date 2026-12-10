//! `RawShared`, the block `Rc` and `Arc` are written over (02 §06.04): one
//! allocation holding two counts and a value. The interpreter runs one
//! thread at a time, so its atomic forms are plain.

use super::transform::usize_value;
use super::*;
use crate::project::SharedOp;

impl<'a> Interpreter<'a> {
    pub(super) fn raw_shared(
        &mut self,
        op: SharedOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault("a `RawShared` operation is missing an argument"),
                Ok,
            )
        };
        if op == SharedOp::New {
            let value = next()?;
            if self.budget_full() {
                let range = self.caller.clone().unwrap_or(range);
                return Err(Flow::Abort(Abort::OutOfMemory { range }));
            }
            self.live += 1;
            return Ok(Value::Shared(Rc::new(SharedBlock {
                strong: Cell::new(1),
                weak: Cell::new(1),
                value: slot(value),
            })));
        }
        if op == SharedOp::Empty {
            return Ok(Value::Shared(Rc::new(SharedBlock {
                strong: Cell::new(0),
                weak: Cell::new(0),
                value: slot(Value::Moved),
            })));
        }
        let block = match next()? {
            Value::Shared(block) => block,
            reference @ Value::Ref(_) => match peek(&self.target(&reference)?)? {
                Value::Shared(block) => block,
                other => return fault(format!("`{other}` is not a shared block")),
            },
            other => return fault(format!("`{other}` is not a shared block")),
        };
        let mut count = || -> Eval<'a, usize> {
            match next()? {
                Value::Int(value, _) => usize::try_from(value)
                    .map_or_else(|_| fault(format!("count {value} is not a `usize`")), Ok),
                other => fault(format!("count `{other}`")),
            }
        };
        let change = |cell: &Cell<usize>, to: usize| usize_value(cell.replace(to));
        Ok(match op {
            SharedOp::New | SharedOp::Empty => unreachable!("handled above"),
            SharedOp::TryAllocate => {
                if self.budget_full() {
                    return Ok(Value::Bool(false));
                }
                self.live += 1;
                Value::Bool(true)
            }
            SharedOp::Init => {
                *block.value.borrow_mut() = next()?;
                block.strong.set(1);
                block.weak.set(1);
                Value::Unit
            }
            SharedOp::Get | SharedOp::GetMut => Value::Ref(Place {
                slot: block.value.clone(),
                path: Vec::new(),
            }),
            SharedOp::Strong => usize_value(block.strong.get()),
            SharedOp::Weak => usize_value(block.weak.get()),
            SharedOp::SetStrong => {
                block.strong.set(count()?);
                Value::Unit
            }
            SharedOp::SetWeak => {
                block.weak.set(count()?);
                Value::Unit
            }
            SharedOp::AddStrong => {
                let n = count()?;
                change(&block.strong, block.strong.get().wrapping_add(n))
            }
            SharedOp::SubStrong => {
                let n = count()?;
                change(&block.strong, block.strong.get().wrapping_sub(n))
            }
            SharedOp::AddWeak => {
                let n = count()?;
                change(&block.weak, block.weak.get().wrapping_add(n))
            }
            SharedOp::SubWeak => {
                let n = count()?;
                change(&block.weak, block.weak.get().wrapping_sub(n))
            }
            SharedOp::CompareStrong => {
                let (expected, new) = (count()?, count()?);
                let stored = block.strong.get() == expected;
                if stored {
                    block.strong.set(new);
                }
                Value::Bool(stored)
            }
            SharedOp::Take => std::mem::replace(&mut *block.value.borrow_mut(), Value::Moved),
            SharedOp::Destroy => {
                let value = std::mem::replace(&mut *block.value.borrow_mut(), Value::Moved);
                self.release(value)?;
                Value::Unit
            }
            SharedOp::Free => {
                self.live -= 1;
                Value::Unit
            }
        })
    }
}
