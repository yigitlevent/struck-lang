//! `Math`'s float functions and `abs` (02 §07.06.11): each float function
//! is a call of the C library's function for its width, which the
//! interpreter's host also calls; `abs` of an integer is inline.

use super::{FnLowerer, Lowered, Value};
use crate::ast::Expression;
use crate::ir::{BinOp, Constant, FloatKind, IrType, Loc, Operand, Rvalue};
use crate::project::MathOp;

impl<'a> FnLowerer<'_, 'a> {
    /// `Math.name(arguments)`.
    pub(super) fn math(
        &mut self,
        call: &'a Expression,
        op: MathOp,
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
        let ty = self.type_of(call)?;
        match (&ty, op.c_function(32)) {
            (IrType::Int(kind), _) if op == MathOp::Abs => {
                let Some(x) = values.into_iter().next() else {
                    return Err(self.error(call.span, "`Math.abs` without its operand"));
                };
                // `(x ^ m) - m` with `m` the sign spread over every bit; the
                // subtraction overflows for the smallest integer alone, which
                // aborts as `-x` does.
                let shift = Operand::Const(Constant::Int(i128::from(kind.bits() - 1), *kind));
                let sign = self.temp(
                    ty.clone(),
                    Rvalue::Binary(BinOp::Shr, x.clone(), shift),
                    loc,
                );
                let flipped =
                    self.temp(ty.clone(), Rvalue::Binary(BinOp::Xor, x, sign.clone()), loc);
                Ok(Some(self.checked(BinOp::Sub, ty, flipped, sign, loc)))
            }
            (IrType::Float(kind), None) => {
                let value = match op {
                    MathOp::Pi => std::f64::consts::PI,
                    MathOp::E => std::f64::consts::E,
                    _ => std::f64::consts::TAU,
                };
                let value = if *kind == FloatKind::F32 {
                    f64::from(value as f32)
                } else {
                    value
                };
                Ok(Some(Operand::Const(Constant::Float(value, *kind))))
            }
            (IrType::Float(kind), Some(_)) => {
                let symbol = op
                    .c_function(kind.bits() as u8)
                    .expect("every `Math` function but a constant has one");
                let arguments = values
                    .into_iter()
                    .map(|value| (value, ty.clone()))
                    .collect();
                Ok(Some(self.runtime_call(symbol, arguments, ty.clone(), loc)))
            }
            _ => Err(self.error(call.span, "`Math` of a type that is no float")),
        }
    }
}
