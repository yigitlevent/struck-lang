//! Scalars as bytes: integers, floats and their operations, as the
//! native backend computes them (04 §11.02).

use crate::ir::{BinOp, CmpOp, FloatKind, IntKind, IrType, UnOp};

/// The value of an integer of `kind` held in `bytes`, extended by its
/// sign; a `u128` keeps its bits.
pub(super) fn int(bytes: &[u8], kind: IntKind) -> i128 {
    let bits = kind.bits();
    let raw = unsigned(bytes, bits);
    if kind.signed() && bits < 128 {
        let shift = 128 - bits;
        ((raw << shift) as i128) >> shift
    } else {
        raw as i128
    }
}

/// The bits of the first `bits` bits of `bytes`, extended with zeros.
pub(super) fn unsigned(bytes: &[u8], bits: u32) -> u128 {
    let n = (bits as usize).div_ceil(8);
    let mut wide = [0; 16];
    wide[..n].copy_from_slice(&bytes[..n]);
    let value = u128::from_le_bytes(wide);
    if bits >= 128 {
        value
    } else {
        value & ((1u128 << bits) - 1)
    }
}

/// `value`'s low `kind.bits()` bits, as bytes.
pub(super) fn int_bytes(value: i128, kind: IntKind) -> Vec<u8> {
    value.to_le_bytes()[..(kind.bits() / 8) as usize].to_vec()
}

pub(super) fn float(bytes: &[u8], kind: FloatKind) -> f64 {
    match kind {
        FloatKind::F64 => f64::from_le_bytes(bytes[..8].try_into().unwrap_or_default()),
        FloatKind::F32 => f64::from(f32::from_le_bytes(
            bytes[..4].try_into().unwrap_or_default(),
        )),
        FloatKind::F16 => half_to_f64(u16::from_le_bytes(
            bytes[..2].try_into().unwrap_or_default(),
        )),
    }
}

/// `value` as a float of `kind`, rounded to nearest, ties to even.
pub(super) fn float_bytes(value: f64, kind: FloatKind) -> Vec<u8> {
    match kind {
        FloatKind::F64 => value.to_le_bytes().to_vec(),
        FloatKind::F32 => (value as f32).to_le_bytes().to_vec(),
        FloatKind::F16 => f64_to_half(value).to_le_bytes().to_vec(),
    }
}

fn half_to_f64(bits: u16) -> f64 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f64::from(bits & 0x3ff);
    sign * match exponent {
        0 => fraction * f64::powi(2.0, -24),
        0x1f if fraction == 0.0 => f64::INFINITY,
        0x1f => f64::NAN,
        _ => (1.0 + fraction / 1024.0) * f64::powi(2.0, exponent - 15),
    }
}

/// The `f16` nearest `value`, ties to even.
fn f64_to_half(value: f64) -> u16 {
    let sign: u16 = if value.is_sign_negative() { 0x8000 } else { 0 };
    let magnitude = value.abs();
    if magnitude.is_nan() {
        return sign | 0x7e00;
    }
    // Counts of 2^-24, the smallest subnormal; past the largest finite
    // value, halfway to the next power, is infinity.
    if magnitude >= 65520.0 {
        return sign | 0x7c00;
    }
    if magnitude < f64::powi(2.0, -14) {
        let units = (magnitude * f64::powi(2.0, 24)).round_ties_even();
        return sign | units as u16;
    }
    let exponent = magnitude.log2().floor() as i32;
    let exponent = if f64::powi(2.0, exponent) > magnitude {
        exponent - 1
    } else {
        exponent
    };
    let scaled = (magnitude / f64::powi(2.0, exponent) - 1.0) * 1024.0;
    let mut fraction = scaled.round_ties_even() as u32;
    let mut biased = (exponent + 15) as u32;
    if fraction == 1024 {
        fraction = 0;
        biased += 1;
    }
    if biased >= 0x1f {
        return sign | 0x7c00;
    }
    sign | ((biased as u16) << 10) | fraction as u16
}

/// The width and sign of an integer-like type: an integer, `char` or
/// `bool`.
pub(super) fn int_like(ty: &IrType) -> Option<(u32, bool)> {
    match ty {
        IrType::Int(kind) => Some((kind.bits(), kind.signed())),
        IrType::Char => Some((32, false)),
        IrType::Bool => Some((1, false)),
        _ => None,
    }
}

/// An integer-like value's bits, extended to 128 by its sign.
fn wide(bytes: &[u8], bits: u32, signed: bool) -> i128 {
    let raw = unsigned(bytes, bits.max(1));
    if signed && bits < 128 {
        let shift = 128 - bits;
        ((raw << shift) as i128) >> shift
    } else {
        raw as i128
    }
}

/// The bytes of an integer-like value of `bits` bits.
fn narrow(value: i128, bits: u32) -> Vec<u8> {
    if bits == 1 {
        return vec![(value & 1) as u8];
    }
    value.to_le_bytes()[..(bits / 8) as usize].to_vec()
}

/// `a op b` on two values of type `ty`, wrapping as LLVM's instructions
/// do; `None` for a division by zero.
pub(super) fn binary(op: BinOp, ty: &IrType, a: &[u8], b: &[u8]) -> Option<Vec<u8>> {
    if let IrType::Float(kind) = ty {
        let (x, y) = (float(a, *kind), float(b, *kind));
        let value = match kind {
            FloatKind::F64 => float_op(op, x, y),
            _ => f64::from(float_op32(op, x as f32, y as f32)),
        };
        return Some(float_bytes(value, *kind));
    }
    let (bits, signed) = int_like(ty)?;
    let (x, y) = (wide(a, bits, signed), wide(b, bits, signed));
    let (ux, uy) = (unsigned(a, bits.max(1)), unsigned(b, bits.max(1)));
    let shift = (uy % u128::from(bits.max(1))) as u32;
    let value = match op {
        BinOp::Add => x.wrapping_add(y),
        BinOp::Sub => x.wrapping_sub(y),
        BinOp::Mul => x.wrapping_mul(y),
        BinOp::Div if uy == 0 => return None,
        BinOp::Rem if uy == 0 => return None,
        BinOp::Div if signed => x.wrapping_div(y),
        BinOp::Rem if signed => x.wrapping_rem(y),
        BinOp::Div => (ux / uy) as i128,
        BinOp::Rem => (ux % uy) as i128,
        BinOp::And => x & y,
        BinOp::Or => x | y,
        BinOp::Xor => x ^ y,
        BinOp::Shl => ((ux << shift) & mask(bits)) as i128,
        BinOp::Shr if signed => x >> shift,
        BinOp::Shr => (ux >> shift) as i128,
    };
    Some(narrow(value, bits))
}

fn mask(bits: u32) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

fn float_op(op: BinOp, x: f64, y: f64) -> f64 {
    match op {
        BinOp::Add => x + y,
        BinOp::Sub => x - y,
        BinOp::Mul => x * y,
        BinOp::Div => x / y,
        _ => x % y,
    }
}

fn float_op32(op: BinOp, x: f32, y: f32) -> f32 {
    match op {
        BinOp::Add => x + y,
        BinOp::Sub => x - y,
        BinOp::Mul => x * y,
        BinOp::Div => x / y,
        _ => x % y,
    }
}

/// `a op b` on two integers of `kind` and whether it overflowed, as
/// LLVM's `*.with.overflow` intrinsics give them.
pub(super) fn checked(op: BinOp, kind: IntKind, a: &[u8], b: &[u8]) -> (Vec<u8>, bool) {
    let bits = kind.bits();
    let (x, y) = (int(a, kind), int(b, kind));
    let result = if kind.signed() {
        let exact = match op {
            BinOp::Add => x.checked_add(y),
            BinOp::Sub => x.checked_sub(y),
            _ => x.checked_mul(y),
        };
        match exact {
            Some(value) if kind.width().fits(value) => (value, false),
            _ => {
                let wrapped = match op {
                    BinOp::Add => x.wrapping_add(y),
                    BinOp::Sub => x.wrapping_sub(y),
                    _ => x.wrapping_mul(y),
                };
                (wrapped, true)
            }
        }
    } else {
        let (ux, uy) = (unsigned(a, bits), unsigned(b, bits));
        let exact = match op {
            BinOp::Add => ux.checked_add(uy),
            BinOp::Sub => ux.checked_sub(uy),
            _ => ux.checked_mul(uy),
        };
        match exact {
            Some(value) if value <= mask(bits) => (value as i128, false),
            _ => {
                let wrapped = match op {
                    BinOp::Add => ux.wrapping_add(uy),
                    BinOp::Sub => ux.wrapping_sub(uy),
                    _ => ux.wrapping_mul(uy),
                };
                (wrapped as i128, true)
            }
        }
    };
    (int_bytes(result.0, kind), result.1)
}

pub(super) fn compare(op: CmpOp, ty: &IrType, a: &[u8], b: &[u8]) -> bool {
    if let IrType::Float(kind) = ty {
        let (x, y) = (float(a, *kind), float(b, *kind));
        return match op {
            CmpOp::Eq => x == y,
            CmpOp::Ne => x != y,
            CmpOp::Lt => x < y,
            CmpOp::Le => x <= y,
            CmpOp::Gt => x > y,
            CmpOp::Ge => x >= y,
        };
    }
    let order = match int_like(ty) {
        Some((bits, true)) => wide(a, bits, true).cmp(&wide(b, bits, true)),
        Some((bits, false)) => unsigned(a, bits).cmp(&unsigned(b, bits)),
        // Pointers and function addresses: their words.
        None => super::memory::word(a).cmp(&super::memory::word(b)),
    };
    match op {
        CmpOp::Eq => order.is_eq(),
        CmpOp::Ne => order.is_ne(),
        CmpOp::Lt => order.is_lt(),
        CmpOp::Le => order.is_le(),
        CmpOp::Gt => order.is_gt(),
        CmpOp::Ge => order.is_ge(),
    }
}

pub(super) fn unary(op: UnOp, ty: &IrType, a: &[u8]) -> Option<Vec<u8>> {
    if let IrType::Float(kind) = ty {
        let x = float(a, *kind);
        let single = *kind != FloatKind::F64;
        let value = match op {
            UnOp::Neg => -x,
            UnOp::Floor if single => f64::from((x as f32).floor()),
            UnOp::Ceil if single => f64::from((x as f32).ceil()),
            UnOp::Round if single => f64::from((x as f32).round()),
            UnOp::Trunc if single => f64::from((x as f32).trunc()),
            UnOp::Floor => x.floor(),
            UnOp::Ceil => x.ceil(),
            UnOp::Round => x.round(),
            UnOp::Trunc => x.trunc(),
            UnOp::Not => return None,
        };
        return Some(float_bytes(value, *kind));
    }
    let (bits, signed) = int_like(ty)?;
    let x = wide(a, bits, signed);
    Some(match op {
        UnOp::Neg => narrow(0i128.wrapping_sub(x), bits),
        UnOp::Not => narrow(!x, bits),
        _ => return None,
    })
}

/// An integer-like value of type `from` as one of `to`: truncated, or
/// extended by the source's sign.
pub(super) fn int_cast(from: &IrType, to: &IrType, a: &[u8]) -> Option<Vec<u8>> {
    let (bits, signed) = int_like(from)?;
    let (to_bits, _) = int_like(to)?;
    Some(narrow(wide(a, bits, signed), to_bits))
}

pub(super) fn int_to_float(kind: IntKind, to: FloatKind, a: &[u8]) -> Vec<u8> {
    let value = int(a, kind);
    match to {
        FloatKind::F64 if kind.signed() => (value as f64).to_le_bytes().to_vec(),
        FloatKind::F64 => ((value as u128) as f64).to_le_bytes().to_vec(),
        FloatKind::F32 if kind.signed() => (value as f32).to_le_bytes().to_vec(),
        FloatKind::F32 => ((value as u128) as f32).to_le_bytes().to_vec(),
        FloatKind::F16 if kind.signed() => float_bytes(value as f64, to),
        FloatKind::F16 => float_bytes((value as u128) as f64, to),
    }
}

/// A float as an integer of `kind`: toward zero, saturating; NaN is 0.
pub(super) fn float_to_int(from: FloatKind, kind: IntKind, a: &[u8]) -> Vec<u8> {
    let x = float(a, from);
    let value: i128 = match kind {
        IntKind::I8 => i128::from(x as i8),
        IntKind::I16 => i128::from(x as i16),
        IntKind::I32 => i128::from(x as i32),
        IntKind::I64 | IntKind::Isize => i128::from(x as i64),
        IntKind::I128 => x as i128,
        IntKind::U8 => i128::from(x as u8),
        IntKind::U16 => i128::from(x as u16),
        IntKind::U32 => i128::from(x as u32),
        IntKind::U64 | IntKind::Usize => i128::from(x as u64),
        IntKind::U128 => (x as u128) as i128,
    };
    int_bytes(value, kind)
}
