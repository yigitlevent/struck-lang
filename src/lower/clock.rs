//! `RawClock`'s operations (02 §07.06.20): each is a call of the C
//! runtime, which reads the clocks and sleeps.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{Constant, IntKind, IrType, Loc, Operand};
use crate::project::ClockOp;
use crate::runtime::{CLOCK_MONOTONIC, CLOCK_SYSTEM, SLEEP};

impl<'a> FnLowerer<'_, 'a> {
    /// `RawClock.name(arguments)`.
    pub(super) fn raw_clock(
        &mut self,
        op: ClockOp,
        arguments: &'a [Expression],
        loc: Loc,
    ) -> Lowered<Value> {
        let mut values = Vec::new();
        for argument in arguments {
            let Some(value) = self.expression(argument)? else {
                return Ok(None);
            };
            values.push(value);
        }
        let nanos = IrType::Int(IntKind::I64);
        let value = match op {
            ClockOp::Monotonic => self.runtime_call(CLOCK_MONOTONIC, Vec::new(), nanos, loc),
            ClockOp::System => self.runtime_call(CLOCK_SYSTEM, Vec::new(), nanos, loc),
            ClockOp::Sleep => {
                let duration = values
                    .into_iter()
                    .next()
                    .unwrap_or(Operand::Const(Constant::Unit));
                self.runtime_call(SLEEP, vec![(duration, nanos)], IrType::Unit, loc)
            }
        };
        Ok(Some(value))
    }
}
