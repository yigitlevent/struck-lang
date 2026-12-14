//! `Math` in the interpreter (02 §07.06.11): each float function is the
//! host's, which calls the same C library a native program links, so the
//! two agree on one machine.

use super::*;
use crate::project::MathOp;

impl<'a> Interpreter<'a> {
    /// `Math.name(values)`, whose result has the type of `call`.
    pub(super) fn math(
        &mut self,
        call: &'a Expression,
        op: MathOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let values: Vec<Value<'a>> = values
            .into_iter()
            .map(through_borrowed_this)
            .collect::<Eval<'a, _>>()?;
        if op.arity() == 0 {
            let bits = match self.index.types.get(&self.key(call.id)) {
                Some(Type::Float { bits }) => *bits,
                _ => return fault("a `Math` constant without its float type"),
            };
            let value = match op {
                MathOp::Pi => std::f64::consts::PI,
                MathOp::E => std::f64::consts::E,
                _ => std::f64::consts::TAU,
            };
            return Ok(Value::Float(narrow(value, bits), bits));
        }
        if let (MathOp::Abs, [Value::Int(value, ty)]) = (op, values.as_slice()) {
            // `abs` of the smallest integer aborts, as `-x` does.
            if *value >= 0 {
                return Ok(Value::Int(*value, *ty));
            }
            return match ty.negate(*value) {
                Some(negated) => Ok(Value::Int(negated, *ty)),
                None => Err(Flow::Abort(Abort::Overflow { range })),
            };
        }
        let mut floats = Vec::with_capacity(values.len());
        let mut bits = 64;
        for value in &values {
            match value {
                Value::Float(x, size) => {
                    floats.push(*x);
                    bits = *size;
                }
                other => return fault(format!("`Math` of `{other}`")),
            }
        }
        if floats.len() != op.arity() {
            return fault("a `Math` function with the wrong number of operands");
        }
        let result = if bits == 32 {
            let x = floats[0] as f32;
            let y = floats.get(1).map_or(0.0, |y| *y as f32);
            f64::from(single(op, x, y))
        } else {
            double(op, floats[0], floats.get(1).copied().unwrap_or(0.0))
        };
        Ok(Value::Float(result, bits))
    }
}

/// `x` as a float of `bits` bits.
fn narrow(x: f64, bits: u8) -> f64 {
    if bits == 32 {
        f64::from(x as f32)
    } else {
        x
    }
}

fn double(op: MathOp, x: f64, y: f64) -> f64 {
    match op {
        MathOp::Sqrt => x.sqrt(),
        MathOp::Floor => x.floor(),
        MathOp::Ceil => x.ceil(),
        // Half away from zero, as C's `round`.
        MathOp::Round => x.round(),
        MathOp::Trunc => x.trunc(),
        MathOp::Abs => x.abs(),
        MathOp::Pow => x.powf(y),
        MathOp::Exp => x.exp(),
        MathOp::Log => x.ln(),
        MathOp::Log2 => x.log2(),
        MathOp::Log10 => x.log10(),
        MathOp::Sin => x.sin(),
        MathOp::Cos => x.cos(),
        MathOp::Tan => x.tan(),
        MathOp::Asin => x.asin(),
        MathOp::Acos => x.acos(),
        MathOp::Atan => x.atan(),
        MathOp::Atan2 => x.atan2(y),
        MathOp::Hypot => x.hypot(y),
        MathOp::Pi | MathOp::E | MathOp::Tau => f64::NAN,
    }
}

fn single(op: MathOp, x: f32, y: f32) -> f32 {
    match op {
        MathOp::Sqrt => x.sqrt(),
        MathOp::Floor => x.floor(),
        MathOp::Ceil => x.ceil(),
        MathOp::Round => x.round(),
        MathOp::Trunc => x.trunc(),
        MathOp::Abs => x.abs(),
        MathOp::Pow => x.powf(y),
        MathOp::Exp => x.exp(),
        MathOp::Log => x.ln(),
        MathOp::Log2 => x.log2(),
        MathOp::Log10 => x.log10(),
        MathOp::Sin => x.sin(),
        MathOp::Cos => x.cos(),
        MathOp::Tan => x.tan(),
        MathOp::Asin => x.asin(),
        MathOp::Acos => x.acos(),
        MathOp::Atan => x.atan(),
        MathOp::Atan2 => x.atan2(y),
        MathOp::Hypot => x.hypot(y),
        MathOp::Pi | MathOp::E | MathOp::Tau => f32::NAN,
    }
}
