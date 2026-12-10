//! `ranges`: overflow checks that can't fail because each operand was
//! widened from a narrower integer (04 §11.04). The `checked` operation
//! stays, so its result is unchanged; only the branch to its abort goes.

use super::{bare_local, Remark};
use crate::ir::{
    AbortKind, BinOp, CastKind, Constant, Function, IntKind, IrType, Operand, Place, Projection,
    Root, Rvalue, StatementKind, TerminatorKind,
};
use std::collections::{HashMap, HashSet};

/// The values an integer operand can have, as `(lowest, highest)`.
type Range = (i128, i128);

/// Drops the abort branches of the overflow checks in `function` that
/// can't fail; whether it dropped any.
pub(super) fn ranges(function: &mut Function, remarks: &mut Vec<Remark>) -> bool {
    let widened = widened_locals(function);
    let mut safe = HashSet::new();
    for block in &function.blocks {
        for statement in &block.statements {
            let StatementKind::Assign(place, Rvalue::Checked(op, left, right)) = &statement.kind
            else {
                continue;
            };
            let (Some(result), Some(IrType::Tuple(parts))) =
                (bare_local(place), local_type(function, place))
            else {
                continue;
            };
            let Some(IrType::Int(kind)) = parts.first() else {
                continue;
            };
            let range = |operand: &Operand| match operand {
                Operand::Copy(place) | Operand::Move(place) => {
                    bare_local(place).and_then(|local| widened.get(&local).copied())
                }
                Operand::Const(Constant::Int(value, _)) => Some((*value, *value)),
                Operand::Const(_) => None,
            };
            let (Some(a), Some(b)) = (range(left), range(right)) else {
                continue;
            };
            if combined(*op, a, b).is_some_and(|(low, high)| fits(low, high, *kind)) {
                safe.insert(result);
            }
        }
    }
    let mut dropped = false;
    for index in 0..function.blocks.len() {
        let TerminatorKind::Branch {
            condition: Operand::Copy(condition),
            then,
            otherwise,
        } = &function.blocks[index].terminator.kind
        else {
            continue;
        };
        let checked = match (&condition.root, condition.projections.as_slice()) {
            (Root::Local(local), [Projection::Field(1)]) => *local,
            _ => continue,
        };
        let aborts = matches!(
            function.blocks[*then as usize].terminator.kind,
            TerminatorKind::Abort(AbortKind::Overflow)
        );
        if !aborts || !safe.contains(&checked) {
            continue;
        }
        let next = *otherwise;
        let loc = function.blocks[*then as usize].terminator.loc;
        function.blocks[index].terminator.kind = TerminatorKind::Goto(next);
        remarks.push(Remark {
            pass: "ranges",
            applied: true,
            function: function.symbol.clone(),
            message: "overflow check dropped: the operands' ranges prove the result fits"
                .to_owned(),
            loc,
            proven_checks: Vec::new(),
        });
        dropped = true;
    }
    dropped
}

/// Each local set once, by a cast that widens an integer, `bool` or `char`,
/// with the range of the value it was widened from.
fn widened_locals(function: &Function) -> HashMap<u32, Range> {
    let mut assigned: HashMap<u32, usize> = HashMap::new();
    for block in &function.blocks {
        for statement in &block.statements {
            if let StatementKind::Assign(place, _) = &statement.kind {
                if let Root::Local(local) = place.root {
                    *assigned.entry(local).or_default() += 1;
                }
            }
        }
        if let TerminatorKind::Call {
            destination: Some(place),
            ..
        } = &block.terminator.kind
        {
            if let Root::Local(local) = place.root {
                *assigned.entry(local).or_default() += 2;
            }
        }
    }
    let mut widened = HashMap::new();
    for block in &function.blocks {
        for statement in &block.statements {
            let StatementKind::Assign(place, Rvalue::Cast(CastKind::IntToInt, from, to)) =
                &statement.kind
            else {
                continue;
            };
            let (Some(local), IrType::Int(to)) = (bare_local(place), to) else {
                continue;
            };
            if local < function.params || assigned.get(&local) != Some(&1) {
                continue;
            }
            let source = match from {
                Operand::Copy(place) | Operand::Move(place) => local_type(function, place),
                Operand::Const(_) => None,
            };
            let range = match source {
                Some(IrType::Int(from)) if from.bits() < to.bits() => kind_range(*from),
                Some(IrType::Bool) => (0, 1),
                Some(IrType::Char) => (0, 0x10FFFF),
                _ => continue,
            };
            if fits(range.0, range.1, *to) {
                widened.insert(local, range);
            }
        }
    }
    widened
}

/// The type of a place that is a local or a field of one.
fn local_type<'f>(function: &'f Function, place: &Place) -> Option<&'f IrType> {
    match (&place.root, place.projections.is_empty()) {
        (Root::Local(local), true) => function.locals.get(*local as usize).map(|l| &l.ty),
        _ => None,
    }
}

/// The values of `kind`. 128-bit kinds are left out.
fn kind_range(kind: IntKind) -> Range {
    let bits = kind.bits();
    if kind.signed() {
        (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1)
    } else {
        (0, (1i128 << bits) - 1)
    }
}

fn fits(low: i128, high: i128, kind: IntKind) -> bool {
    if kind.bits() >= 128 {
        return false;
    }
    let (min, max) = kind_range(kind);
    min <= low && high <= max
}

/// The range of `op` over two ranges, when it fits an `i128`.
fn combined(op: BinOp, a: Range, b: Range) -> Option<Range> {
    let corners = match op {
        BinOp::Add => [a.0.checked_add(b.0)?, a.1.checked_add(b.1)?, 0, 0],
        BinOp::Sub => [a.0.checked_sub(b.1)?, a.1.checked_sub(b.0)?, 0, 0],
        BinOp::Mul => [
            a.0.checked_mul(b.0)?,
            a.0.checked_mul(b.1)?,
            a.1.checked_mul(b.0)?,
            a.1.checked_mul(b.1)?,
        ],
        _ => return None,
    };
    let used = if op == BinOp::Mul { 4 } else { 2 };
    let corners = &corners[..used];
    Some((*corners.iter().min()?, *corners.iter().max()?))
}
