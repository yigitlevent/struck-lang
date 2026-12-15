//! The clocks in the interpreter (02 §07.06.20): both read the run's
//! `clock` (04 §11.01.06 "Run inputs"), and a sleep returns at once.

use super::*;
use crate::project::ClockOp;

impl<'a> Interpreter<'a> {
    /// `RawClock.name(values)`.
    pub(super) fn raw_clock(
        &mut self,
        op: ClockOp,
        _values: Vec<Value<'a>>,
    ) -> Eval<'a, Value<'a>> {
        match op {
            ClockOp::Monotonic | ClockOp::System => {
                let now = i128::from(self.inputs.clock());
                Ok(Value::Int(
                    now,
                    IntType::of(&Type::Integer {
                        signed: true,
                        bits: 64,
                    })
                    .expect("i64"),
                ))
            }
            ClockOp::Sleep => Ok(Value::Unit),
        }
    }
}
