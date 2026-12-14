//! The number conversions `T.from`, `T.fromLossy` and `T.tryFrom` (06
//! §15.09). `from` is exact, so the
//! checker has already ruled out a value that doesn't fit. `fromLossy`
//! wraps an integer to the target's width, truncates a float toward zero
//! and saturates it at the target's bounds (NaN is 0), and rounds to the
//! nearest float. `tryFrom` is `None` for a value outside the target's
//! range, and for a NaN or infinite float. The roundings (`T.floor` and
//! the others) round a float, then take it into `T` as `tryFrom` does.

use super::*;

impl<'a> Interpreter<'a> {
    /// The conversion `name` of `value` to the number type the call `call`
    /// has, or `None` when `call` is no number conversion.
    pub(super) fn conversion(
        &self,
        call: &'a Expression,
        name: &str,
        value: Value<'a>,
    ) -> Eval<'a, Value<'a>> {
        let result = self.index.types.get(&self.key(call.id)).copied();
        self.convert(call, name, value, result)
    }

    /// The conversion `name` of `value` in a generic body, to the type the
    /// call has in this instance: `T.fromLossy(n)` with `T` an `i32`
    /// (01 §05.04.09).
    pub(super) fn instance_conversion(
        &self,
        call: &'a Expression,
        name: &str,
        value: Value<'a>,
    ) -> Eval<'a, Value<'a>> {
        let subst = self
            .frames
            .last()
            .map(|frame| frame.subst.clone())
            .unwrap_or_default();
        let result = self
            .index
            .types
            .get(&self.key(call.id))
            .map(|ty| self.checked.analysis.types.instantiate(ty, &subst));
        self.convert(call, name, value, result.as_ref())
    }

    /// The conversion `name` named as a value at `site` (`i64.from`),
    /// called with `value`: its target is the result of the function type
    /// the checker gave `site` (03 §09.01 rule 7).
    pub(super) fn conversion_value(
        &self,
        module: ModuleId,
        site: &'a Expression,
        name: &str,
        value: Value<'a>,
    ) -> Eval<'a, Value<'a>> {
        let key = NodeKey {
            module,
            node: site.id,
        };
        let result = match self.index.types.get(&key) {
            Some(Type::Function(_, result)) => Some(&**result),
            _ => None,
        };
        self.convert(site, name, value, result)
    }

    /// The conversion `name` of `value` into `result`, the type the call
    /// or the value at `call` gives.
    fn convert(
        &self,
        call: &'a Expression,
        name: &str,
        value: Value<'a>,
        result: Option<&Type>,
    ) -> Eval<'a, Value<'a>> {
        let value = match value {
            Value::Ref(place) => peek(&place)?,
            Value::Char(c) => Value::Int(
                i128::from(u32::from(c)),
                IntType {
                    signed: false,
                    bits: 32,
                },
            ),
            other => other,
        };
        let target = match result {
            Some(Type::Named(option, arguments))
                if name.starts_with("try") && option.name == "Option" =>
            {
                arguments.first()
            }
            ty => ty,
        };
        let Some(target) = target else {
            return fault(format!("`{name}` has no target type"));
        };
        if let Some((rounding, tries)) = crate::typecheck::conversions::rounding(name) {
            return self.rounding(call, name, rounding, tries, target, value);
        }
        if let Type::Float { bits } = target {
            let wide = match value {
                Value::Int(value, from) => from.to_f64(value),
                Value::Float(value, _) => value,
                other => return fault(format!("`{name}` of `{other}`")),
            };
            let rounded = match bits {
                16 => half(wide),
                32 => wide as f32 as f64,
                _ => wide,
            };
            return Ok(Value::Float(rounded, *bits));
        }
        let Some(ty) = IntType::of(target) else {
            return fault(format!("`{name}` to a type that is no number"));
        };
        let converted = match (name, value) {
            (_, Value::Int(value, from)) if from.convert(value, ty).is_some() => Some(value),
            ("fromLossy", Value::Int(value, _)) => Some(ty.wrap(value)),
            ("fromLossy", Value::Float(value, _)) => Some(ty.saturating_from_f64(value)),
            (_, Value::Float(value, _)) => ty.exact_from_f64(value),
            (_, Value::Int(..)) => None,
            (_, other) => return fault(format!("`{name}` of `{other}`")),
        };
        match (name, converted) {
            ("tryFrom", Some(value)) => self.some(Value::Int(value, ty)),
            ("tryFrom", None) => self.unit_variant("Option", "None"),
            (_, Some(value)) => Ok(Value::Int(value, ty)),
            (_, None) => fault(format!("`{name}` of a value that doesn't fit")),
        }
    }
}

impl<'a> Interpreter<'a> {
    /// `target.name(value)`, which rounds the float `value` as `rounding`
    /// says, then takes it into the integer type `target`: `None` from the
    /// `try` form, else a panic, when it is no value of `target` (06 §15.09
    /// "Float to integer").
    fn rounding(
        &self,
        call: &'a Expression,
        name: &str,
        rounding: &str,
        tries: bool,
        target: &Type,
        value: Value<'a>,
    ) -> Eval<'a, Value<'a>> {
        let Value::Float(float, _) = value else {
            return fault(format!("`{name}` of `{value}`"));
        };
        let Some(ty) = IntType::of(target) else {
            return fault(format!("`{name}` to a type that is no integer"));
        };
        let rounded = match rounding {
            "floor" => float.floor(),
            "ceil" => float.ceil(),
            // Half away from zero.
            "round" => float.round(),
            _ => float.trunc(),
        };
        match (ty.exact_from_f64(rounded), tries) {
            (Some(whole), true) => self.some(Value::Int(whole, ty)),
            (None, true) => self.unit_variant("Option", "None"),
            (Some(whole), false) => Ok(Value::Int(whole, ty)),
            (None, false) => Err(Flow::Abort(Abort::Panic {
                message: crate::typecheck::conversions::rounding_panic(name, target),
                range: self.range(call.span),
            })),
        }
    }
}

/// The text of `x`, a float of `bits` bits (02 §07.06): the shortest digits
/// that read back as the same value of that type, plain for a decimal
/// exponent from -5 to 16, else with `e` and the exponent.
pub(super) fn float_text(x: f64, bits: u8) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let scientific = if bits == 32 {
        format!("{:e}", (x as f32).abs())
    } else {
        format!("{:e}", x.abs())
    };
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i32 = exponent.parse().expect("`{:e}` writes a number");
    format!("{sign}{}", lay_out(&digits, exponent))
}

/// The most decimals a float's exact value has: an `f64` below 1 is a
/// multiple of 2^-1074. Past them every digit is 0.
pub(crate) const FIXED_DIGITS: usize = 1074;

/// `x` with `decimals` digits after the point, rounded half to even from
/// its exact binary value (02 §07.06.14). `nan`, `inf` and `-inf` as
/// `Show` writes them.
pub(super) fn fixed_text(x: f64, decimals: usize) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    let exact = decimals.min(FIXED_DIGITS);
    let mut text = format!("{x:.exact$}");
    text.extend(std::iter::repeat_n('0', decimals - exact));
    text
}

/// `d1.d2…dn × 10^e` as 02 §07.06 writes it.
fn lay_out(digits: &str, exponent: i32) -> String {
    if !(-5..17).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        return format!("{first}.{rest}e{exponent}");
    }
    if exponent < 0 {
        let zeros = "0".repeat((-exponent - 1) as usize);
        return format!("0.{zeros}{digits}");
    }
    let whole = exponent as usize + 1;
    if digits.len() <= whole {
        let zeros = "0".repeat(whole - digits.len());
        format!("{digits}{zeros}.0")
    } else {
        format!("{}.{}", &digits[..whole], &digits[whole..])
    }
}

/// `value` rounded to the nearest `f16`, ties to even, as one rounding
/// from `value` (06 §15.09.06): past the largest `f16` is infinity, and NaN
/// and the sign of zero stay.
pub(crate) fn half(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let magnitude = value.abs();
    // Half the smallest subnormal, 2^-25, and below round to zero.
    if magnitude <= f64::powi(2.0, -25) {
        return 0.0f64.copysign(value);
    }
    let exponent = ((magnitude.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    // An `f16` has 10 fraction bits, and its exponent is at least -14.
    let quantum = f64::powi(2.0, exponent.max(-14) - 10);
    let rounded = (magnitude / quantum).round_ties_even() * quantum;
    let rounded = if rounded > 65504.0 {
        f64::INFINITY
    } else {
        rounded
    };
    rounded.copysign(value)
}
