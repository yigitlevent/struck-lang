//! `Pointer` and `PointerMut` (02 §06.06): a pointer is the place it was
//! made from, so the interpreter runs only addresses it made.

use super::*;
use crate::project::PointerOp;

impl<'a> Interpreter<'a> {
    /// `Pointer.of(x)` and `PointerMut.of(mut x)`: the place the argument
    /// names, evaluated as a place, never read.
    pub(super) fn pointer_of(&mut self, argument: &'a Expression) -> Eval<'a, Value<'a>> {
        let mut argument = argument;
        while let ExpressionKind::Unary {
            operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
            operand,
        } = &argument.kind
        {
            argument = operand;
        }
        Ok(Value::Pointer(self.place_or_temporary(argument)?))
    }

    pub(super) fn raw_pointer(
        &mut self,
        op: PointerOp,
        values: Vec<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let Some(Value::Pointer(place)) = values.next().map(|value| match value {
            Value::Ref(place) => peek(&place).unwrap_or(Value::Moved),
            other => other,
        }) else {
            return fault("a pointer operation on a value that isn't a pointer");
        };
        Ok(match op {
            PointerOp::Read => peek(&place)?,
            PointerOp::Write => {
                let Some(value) = values.next() else {
                    return fault("`write` is missing its value");
                };
                with_place(&place, |old| *old = value)?;
                Value::Unit
            }
            PointerOp::Offset => {
                let Some(Value::Int(n, _)) = values.next() else {
                    return fault("`offset` is missing its count");
                };
                Value::Pointer(offset(place, n)?)
            }
            // The interpreter keeps each value whole, so a pointer read
            // as another type keeps its place; reading it gives the value
            // there.
            PointerOp::Cast => Value::Pointer(place),
            PointerOp::Of => return fault("`of` takes a place, not a value"),
        })
    }
}

/// The place `n` elements past `place`: its last step must be an element
/// of an array or a `Vec`.
fn offset<'a>(mut place: Place<'a>, n: i128) -> Eval<'a, Place<'a>> {
    let moved = match place.path.last_mut() {
        Some(Step::Index(at)) => i128::try_from(*at)
            .ok()
            .and_then(|at| usize::try_from(at + n).ok())
            .map(|to| *at = to),
        _ if n == 0 => Some(()),
        _ => None,
    };
    if moved.is_none() {
        return fault("`offset` moves a pointer off the elements it points into");
    }
    if peek(&place).is_err() {
        return fault("`offset` moves a pointer past the elements it points into");
    }
    Ok(place)
}
