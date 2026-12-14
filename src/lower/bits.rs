//! Bit operators and rotation on integers (01 §05.04.08):
//! `&`, `|` and `^` are one IR operation; a shift checks its `u32` amount
//! against the width first and aborts with `overflow` past it.

use super::FnLowerer;
use crate::ast::BinaryOperator;
use crate::ir::{
    AbortKind, BinOp, CastKind, CmpOp, Constant, IntKind, IrType, Loc, Operand, Rvalue,
};

/// The IR operation behind a bit operator.
pub(super) fn bit_op(operator: BinaryOperator) -> Option<BinOp> {
    Some(match operator {
        BinaryOperator::BitAnd => BinOp::And,
        BinaryOperator::BitOr => BinOp::Or,
        BinaryOperator::BitXor => BinOp::Xor,
        BinaryOperator::ShiftLeft => BinOp::Shl,
        BinaryOperator::ShiftRight => BinOp::Shr,
        _ => return None,
    })
}

/// The unsigned type of `kind`'s width.
fn unsigned(kind: IntKind) -> IntKind {
    match kind {
        IntKind::I8 => IntKind::U8,
        IntKind::I16 => IntKind::U16,
        IntKind::I32 => IntKind::U32,
        IntKind::I64 => IntKind::U64,
        IntKind::I128 => IntKind::U128,
        IntKind::Isize => IntKind::Usize,
        other => other,
    }
}

fn int(value: i128, kind: IntKind) -> Operand {
    Operand::Const(Constant::Int(value, kind))
}

impl FnLowerer<'_, '_> {
    /// `a op b` for a bit operator on integers of `kind`; a shift's `b` is
    /// a `u32`.
    pub(super) fn bit_operation(
        &mut self,
        op: BinOp,
        kind: IntKind,
        a: Operand,
        b: Operand,
        loc: Loc,
    ) -> Operand {
        let ty = IrType::Int(kind);
        if !matches!(op, BinOp::Shl | BinOp::Shr) {
            return self.temp(ty, Rvalue::Binary(op, a, b), loc);
        }
        let width = int(i128::from(kind.bits()), IntKind::U32);
        let too_far = self.temp(
            IrType::Bool,
            Rvalue::Compare(CmpOp::Ge, b.clone(), width),
            loc,
        );
        self.abort_if(too_far, AbortKind::Overflow, loc);
        let amount = self.amount(b, kind, loc);
        self.temp(ty, Rvalue::Binary(op, a, amount), loc)
    }

    /// A `u32` amount as an operand of `kind`, for the IR's shifts.
    fn amount(&mut self, n: Operand, kind: IntKind, loc: Loc) -> Operand {
        if kind == IntKind::U32 {
            return n;
        }
        self.temp(
            IrType::Int(kind),
            Rvalue::Cast(CastKind::IntToInt, n, IrType::Int(kind)),
            loc,
        )
    }

    /// `a.rotateLeft(n)` or `a.rotateRight(n)`: the bits as an unsigned
    /// integer, `(x << m) | (x >> (width - m) % width)` with `m` the amount
    /// modulo the width, then the bits back as `kind`.
    pub(super) fn rotate(
        &mut self,
        kind: IntKind,
        a: Operand,
        n: Operand,
        left: bool,
        loc: Loc,
    ) -> Operand {
        let bits = i128::from(kind.bits());
        let raw = unsigned(kind);
        let raw_ty = IrType::Int(raw);
        let x = if raw == kind {
            a
        } else {
            self.temp(
                raw_ty.clone(),
                Rvalue::Cast(CastKind::IntToInt, a, raw_ty.clone()),
                loc,
            )
        };
        let n = self.temp(
            IrType::Int(IntKind::U32),
            Rvalue::Binary(BinOp::Rem, n, int(bits, IntKind::U32)),
            loc,
        );
        let m = self.amount(n, raw, loc);
        let rest = self.temp(
            raw_ty.clone(),
            Rvalue::Binary(BinOp::Sub, int(bits, raw), m.clone()),
            loc,
        );
        let rest = self.temp(
            raw_ty.clone(),
            Rvalue::Binary(BinOp::Rem, rest, int(bits, raw)),
            loc,
        );
        let (toward, away) = if left {
            (BinOp::Shl, BinOp::Shr)
        } else {
            (BinOp::Shr, BinOp::Shl)
        };
        let near = self.temp(raw_ty.clone(), Rvalue::Binary(toward, x.clone(), m), loc);
        let far = self.temp(raw_ty.clone(), Rvalue::Binary(away, x, rest), loc);
        let rotated = self.temp(raw_ty, Rvalue::Binary(BinOp::Or, near, far), loc);
        if raw == kind {
            return rotated;
        }
        self.temp(
            IrType::Int(kind),
            Rvalue::Cast(CastKind::IntToInt, rotated, IrType::Int(kind)),
            loc,
        )
    }
}
