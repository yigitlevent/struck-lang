//! Integer values as the interpreter and the typed IR hold them (04
//! §11.02.06): one `i128` for a value of every integer type. A `u128` from
//! 2^127 doesn't fit an `i128`, so a `u128` is held as its 128 bits, and
//! the operations here read them as unsigned: `u128::MAX` is held as `-1`.
//! Every other type's values fit an `i128` as they are.

use std::cmp::Ordering;

/// An integer type: its sign and its width in bits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Width {
    pub signed: bool,
    pub bits: u16,
}

/// A checked arithmetic operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

/// A bit operation (01 §05.04.08).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bits {
    And,
    Or,
    Xor,
    ShiftLeft,
    ShiftRight,
}

impl Width {
    /// `a op b` on held values. A shift's `b` is its amount: `None` when it
    /// is the width or more. `>>` copies the sign bit of a signed type.
    pub fn bits(self, op: Bits, a: i128, b: i128) -> Option<i128> {
        let amount = || u32::try_from(b).ok().filter(|n| *n < u32::from(self.bits));
        Some(match op {
            Bits::And => a & b,
            Bits::Or => a | b,
            Bits::Xor => a ^ b,
            Bits::ShiftLeft => self.wrap(a.wrapping_shl(amount()?)),
            Bits::ShiftRight if self.held_as_bits() => ((a as u128) >> amount()?) as i128,
            Bits::ShiftRight => a >> amount()?,
        })
    }

    /// `!a`: every bit flipped.
    pub fn not(self, a: i128) -> i128 {
        self.wrap(!a)
    }

    /// `a` rotated left (or right) by `n` modulo the width.
    pub fn rotate(self, a: i128, n: i128, left: bool) -> i128 {
        let bits = u32::from(self.bits);
        let n = n.rem_euclid(i128::from(bits)) as u32;
        let n = if left { n } else { (bits - n) % bits };
        if bits >= 128 {
            return (a as u128).rotate_left(n) as i128;
        }
        let mask = (1u128 << bits) - 1;
        let value = (a as u128) & mask;
        let rotated = if n == 0 {
            value
        } else {
            ((value << n) | (value >> (bits - n))) & mask
        };
        self.wrap(rotated as i128)
    }

    /// Whether this is `u128`, held as its bits.
    pub fn held_as_bits(self) -> bool {
        !self.signed && self.bits >= 128
    }

    /// Whether `value`, an integer that fits an `i128`, is in this type's
    /// range.
    pub fn fits(self, value: i128) -> bool {
        if self.bits >= 128 {
            return self.signed || value >= 0;
        }
        if self.signed {
            let half = 1i128 << (self.bits - 1);
            (-half..half).contains(&value)
        } else {
            (0..(1i128 << self.bits)).contains(&value)
        }
    }

    /// The smallest value, held.
    pub fn min(self) -> i128 {
        match (self.signed, self.bits >= 128) {
            (false, _) => 0,
            (true, true) => i128::MIN,
            (true, false) => -(1i128 << (self.bits - 1)),
        }
    }

    /// The largest value, held: `u128::MAX` is `-1`.
    pub fn max(self) -> i128 {
        match (self.signed, self.bits >= 128) {
            (false, true) => u128::MAX as i128,
            (true, true) => i128::MAX,
            (true, false) => (1i128 << (self.bits - 1)) - 1,
            (false, false) => (1i128 << self.bits) - 1,
        }
    }

    /// `value` reduced to this type's width in two's complement, as
    /// wrapping arithmetic and `fromLossy` give it. At 128 bits the bits
    /// stay as they are.
    pub fn wrap(self, value: i128) -> i128 {
        if self.bits >= 128 {
            return value;
        }
        let modulus = 1i128 << self.bits;
        let mut wrapped = value.rem_euclid(modulus);
        if self.signed && wrapped > self.max() {
            wrapped -= modulus;
        }
        wrapped
    }

    /// The order of two held values.
    pub fn compare(self, a: i128, b: i128) -> Ordering {
        if self.held_as_bits() {
            (a as u128).cmp(&(b as u128))
        } else {
            a.cmp(&b)
        }
    }

    /// `a op b`, or `None` when the exact result is outside the type or
    /// `b` is 0 for a division.
    pub fn checked(self, op: Arithmetic, a: i128, b: i128) -> Option<i128> {
        if self.held_as_bits() {
            let (a, b) = (a as u128, b as u128);
            let exact = match op {
                Arithmetic::Add => a.checked_add(b),
                Arithmetic::Subtract => a.checked_sub(b),
                Arithmetic::Multiply => a.checked_mul(b),
                Arithmetic::Divide => a.checked_div(b),
                Arithmetic::Remainder => a.checked_rem(b),
            };
            return exact.map(|value| value as i128);
        }
        let exact = match op {
            Arithmetic::Add => a.checked_add(b),
            Arithmetic::Subtract => a.checked_sub(b),
            Arithmetic::Multiply => a.checked_mul(b),
            Arithmetic::Divide => a.checked_div(b),
            // `MIN % -1` overflows as `MIN / -1` does.
            Arithmetic::Remainder if self.signed && a == self.min() && b == -1 => None,
            Arithmetic::Remainder => a.checked_rem(b),
        };
        exact.filter(|value| self.fits(*value))
    }

    /// `a op b` held at the nearer bound when it is outside the type, for
    /// `+`, `-` and `*`.
    pub fn saturating(self, op: Arithmetic, a: i128, b: i128) -> i128 {
        if let Some(value) = self.checked(op, a, b) {
            return value;
        }
        if self.held_as_bits() {
            // An unsigned result leaves the type upward, except a `-`.
            return if op == Arithmetic::Subtract {
                0
            } else {
                self.max()
            };
        }
        let upward = match op {
            Arithmetic::Add => b > 0,
            Arithmetic::Subtract => b < 0,
            _ => (a < 0) == (b < 0),
        };
        if upward {
            self.max()
        } else {
            self.min()
        }
    }

    /// `-value`, or `None` when it is outside the type.
    pub fn negate(self, value: i128) -> Option<i128> {
        if self.held_as_bits() {
            return (value == 0).then_some(0);
        }
        value.checked_neg().filter(|negated| self.fits(*negated))
    }

    /// The held `value` of type `self` as a value of type `to`, or `None`
    /// when it is outside `to`.
    pub fn convert(self, value: i128, to: Width) -> Option<i128> {
        if self.held_as_bits() && value < 0 {
            return to.held_as_bits().then_some(value);
        }
        to.fits(value).then_some(value)
    }

    /// The held `value` as a float.
    pub fn to_f64(self, value: i128) -> f64 {
        if self.held_as_bits() {
            value as u128 as f64
        } else {
            value as f64
        }
    }

    /// A float's whole part held at the type's nearer bound, as
    /// `fromLossy` gives it; NaN is 0.
    pub fn saturating_from_f64(self, value: f64) -> i128 {
        if value.is_nan() {
            return 0;
        }
        let whole = value.trunc();
        if self.held_as_bits() {
            // `as` saturates at the bounds.
            return whole as u128 as i128;
        }
        if whole <= self.min() as f64 {
            self.min()
        } else if whole >= self.max() as f64 {
            self.max()
        } else {
            whole as i128
        }
    }

    /// A finite float's whole part when it is in the type, for `tryFrom`.
    pub fn exact_from_f64(self, value: f64) -> Option<i128> {
        if !value.is_finite() {
            return None;
        }
        let whole = value.trunc();
        if self.held_as_bits() {
            return (whole >= 0.0 && whole < u128::MAX as f64).then_some(whole as u128 as i128);
        }
        (whole >= self.min() as f64 && whole <= self.max() as f64)
            .then_some(whole as i128)
            .filter(|whole| self.fits(*whole))
    }

    /// The held `value` in decimal.
    pub fn text(self, value: i128) -> String {
        if self.held_as_bits() {
            (value as u128).to_string()
        } else {
            value.to_string()
        }
    }
}

/// The value of an integer literal's digits, ignoring separators and the
/// type suffix, or `None` when it does not fit in 128 bits.
pub fn literal_value(raw: &str) -> Option<u128> {
    let digits = raw.replace('_', "");
    let (radix, digits) = match digits.get(..2) {
        Some("0x" | "0X") => (16, &digits[2..]),
        Some("0o" | "0O") => (8, &digits[2..]),
        Some("0b" | "0B") => (2, &digits[2..]),
        _ => (10, digits.as_str()),
    };
    // A suffix starts at its `i` or `u`; neither is a hexadecimal digit.
    let end = digits.find(['i', 'u']).unwrap_or(digits.len());
    u128::from_str_radix(&digits[..end], radix).ok()
}

#[cfg(test)]
mod tests;
