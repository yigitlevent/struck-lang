//! Optimization passes over the typed IR (04 §11.04),
//! run between lowering and emission. Each keeps the program's meaning:
//! what it returns, prints and aborts with (and where), what it allocates
//! and when it destroys what. Each can be switched off ([`Passes`]), and
//! each reports what it did as [`Remark`]s with their source locations.
//!
//! - `fold`: integer and `bool` arithmetic, comparisons and casts of
//!   constants become constants, and a local assigned one constant once is
//!   replaced by it where it is read. Overflow checks of constants
//!   (`checked`) fold too, so a branch to an abort that can't happen goes.
//!   A branch or switch on a constant becomes a jump. Floats are not
//!   folded, which keeps strict IEEE behavior without a proof.
//! - `dead_code`: blocks no path reaches, and assignments of a pure value
//!   to a local nothing reads.
//! - `inline`: a call of a small function that doesn't call itself is
//!   replaced by its body (once; inlined bodies are not inlined again).
//!
//! - `elide`: allocation elimination (02 §06.03). A box that never leaves
//!   its function may become a local, so an optimized program may run
//!   out of memory later than the source says, or not at all.
//! - `ranges`: a `checked` add, sub or mul of operands widened from
//!   narrower integers loses its abort branch when their ranges prove the
//!   result fits (`i64.from(a) * i64.from(b)` with `i32` operands).
//! - `loops`: a counted loop with a straight-line body gets its fixed
//!   statements moved before it and, when its bounds checks can be tested
//!   once before it, a copy without them (`loops.rs`).

mod elide;
mod loops;
mod ranges;
#[cfg(test)]
mod tests;

use crate::ir::{
    AbortKind, AggregateKind, BinOp, Block, Callee, CastKind, CmpOp, Constant, Function, IntKind,
    IrType, Linkage, Loc, Module, Operand, Place, Projection, Root, Rvalue, Statement,
    StatementKind, Terminator, TerminatorKind, UnOp,
};
use std::collections::HashMap;

/// Which passes run. `-O0` runs none, any other level all of them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Passes {
    pub fold: bool,
    pub dead_code: bool,
    pub inline: bool,
    /// Allocation elimination (02 §06.03).
    pub elide: bool,
    /// Overflow checks that the operands' ranges prove can't fail.
    pub ranges: bool,
    /// A checked loop's fast copy (04 §11.04).
    pub loops: bool,
}

impl Passes {
    pub const ALL: Passes = Passes {
        fold: true,
        dead_code: true,
        inline: true,
        elide: true,
        ranges: true,
        loops: true,
    };
    pub const NONE: Passes = Passes {
        fold: false,
        dead_code: false,
        inline: false,
        elide: false,
        ranges: false,
        loops: false,
    };

    /// The passes of a `clang` optimization level.
    pub fn for_level(level: &str) -> Passes {
        if level == "-O0" {
            Passes::NONE
        } else {
            Passes::ALL
        }
    }
}

/// What a pass did, or why it didn't, where.
#[derive(Clone, Debug, PartialEq)]
pub struct Remark {
    pub pass: &'static str,
    /// Whether the pass changed the program here (`false`: it was missed).
    pub applied: bool,
    /// The function it is about, by symbol.
    pub function: String,
    pub message: String,
    pub loc: Option<Loc>,
    /// The abort blocks of the bounds checks a `loops` copy tests once,
    /// before the loop (04 §11.04): the function's blocks after every pass.
    pub proven_checks: Vec<u32>,
}

/// The largest body (statements and terminators) `inline` copies.
const INLINE_LIMIT: usize = 12;

/// How often `fold` and `dead_code` repeat at most; each round may expose
/// more to the next.
const ROUNDS: usize = 8;

/// Runs `passes` over `module` and gives their remarks.
pub fn optimize(module: &mut Module, passes: &Passes) -> Vec<Remark> {
    let mut remarks = Vec::new();
    if passes.inline {
        inline(module, &mut remarks);
    }
    if passes.elide {
        elide::elide(module, &mut remarks);
    }
    let types = &module.types;
    for function in &mut module.functions {
        for _ in 0..ROUNDS {
            let mut changed = false;
            if passes.fold {
                changed |= fold(function, &mut remarks);
            }
            if passes.dead_code {
                changed |= dead_code(function, &mut remarks);
            }
            if !changed {
                break;
            }
        }
        if passes.ranges && ranges::ranges(function, &mut remarks) && passes.dead_code {
            dead_code(function, &mut remarks);
        }
        if passes.loops {
            loops::loops(types, function, &mut remarks);
        }
    }
    remarks
}

// ----- visiting places and operands ------------------------------------

/// Calls `visit` on every operand of the function.
fn each_operand(function: &mut Function, visit: &mut dyn FnMut(&mut Operand)) {
    for block in &mut function.blocks {
        for statement in &mut block.statements {
            match &mut statement.kind {
                StatementKind::Assign(_, rvalue) => rvalue_operands(rvalue, visit),
                StatementKind::Resize { old, new, .. } => {
                    visit(old);
                    visit(new);
                }
                StatementKind::MoveSlots { count, .. } => visit(count),
                StatementKind::AtomicStore(_, value) => visit(value),
                StatementKind::TableResize {
                    count, old, new, ..
                } => {
                    visit(count);
                    visit(old);
                    visit(new);
                }
                StatementKind::Drop(_) | StatementKind::Free(_) => {}
            }
        }
        terminator_operands(&mut block.terminator.kind, visit);
    }
}

fn rvalue_operands(rvalue: &mut Rvalue, visit: &mut dyn FnMut(&mut Operand)) {
    match rvalue {
        Rvalue::Use(a)
        | Rvalue::Unary(_, a)
        | Rvalue::Cast(_, a, _)
        | Rvalue::Length(a)
        | Rvalue::Repeat(a, _)
        | Rvalue::AtomicRmw(_, _, a) => visit(a),
        Rvalue::CompareExchange { expected, new, .. } => {
            visit(expected);
            visit(new);
        }
        Rvalue::Binary(_, a, b) | Rvalue::Checked(_, a, b) | Rvalue::Compare(_, a, b) => {
            visit(a);
            visit(b);
        }
        Rvalue::Aggregate(_, operands) => operands.iter_mut().for_each(visit),
        Rvalue::MakeDyn { pointer, .. } => visit(pointer),
        Rvalue::EmptyBuffer(_, arena) | Rvalue::Reserve(_, arena) => {
            if let Some(arena) = arena {
                visit(arena);
            }
        }
        Rvalue::MakeSlice { length, .. } => visit(length),
        Rvalue::Column {
            columns, capacity, ..
        } => {
            visit(columns);
            visit(capacity);
        }
        Rvalue::Ref { .. } | Rvalue::Discriminant(_) | Rvalue::AtomicLoad(_) => {}
    }
}

fn terminator_operands(kind: &mut TerminatorKind, visit: &mut dyn FnMut(&mut Operand)) {
    match kind {
        TerminatorKind::Branch { condition, .. } => visit(condition),
        TerminatorKind::Switch { value, .. } => visit(value),
        TerminatorKind::Call { callee, args, .. } => {
            if let Callee::Indirect(pointer) = callee {
                visit(pointer);
            }
            args.iter_mut().for_each(visit);
        }
        TerminatorKind::Return(value) => visit(value),
        TerminatorKind::Abort(abort) => match abort {
            AbortKind::Bounds { index, length } => {
                visit(index);
                visit(length);
            }
            AbortKind::Panic(message) => visit(message),
            AbortKind::Boundary(offset) => visit(offset),
            AbortKind::Assert(Some((left, right))) => {
                visit(left);
                visit(right);
            }
            AbortKind::Overflow
            | AbortKind::DivideByZero
            | AbortKind::Unreachable
            | AbortKind::Assert(None) => {}
        },
        TerminatorKind::Goto(_) => {}
    }
}

/// Calls `visit` on every place of the function, those in operands too.
fn each_place(function: &mut Function, visit: &mut dyn FnMut(&mut Place)) {
    for block in &mut function.blocks {
        for statement in &mut block.statements {
            statement_places(&mut statement.kind, visit);
        }
        terminator_places(&mut block.terminator.kind, visit);
    }
}

fn operand_place(operand: &mut Operand, visit: &mut dyn FnMut(&mut Place)) {
    if let Operand::Copy(place) | Operand::Move(place) = operand {
        visit(place);
    }
}

fn statement_places(kind: &mut StatementKind, visit: &mut dyn FnMut(&mut Place)) {
    match kind {
        StatementKind::Assign(place, rvalue) => {
            visit(place);
            match rvalue {
                Rvalue::Ref { place, .. }
                | Rvalue::Discriminant(place)
                | Rvalue::AtomicLoad(place)
                | Rvalue::AtomicRmw(_, place, _)
                | Rvalue::CompareExchange { place, .. } => visit(place),
                Rvalue::MakeSlice { start, .. } => visit(start),
                _ => {}
            }
            rvalue_operands(rvalue, &mut |operand| operand_place(operand, visit));
        }
        StatementKind::Drop(place) | StatementKind::Free(place) => visit(place),
        StatementKind::AtomicStore(place, value) => {
            visit(place);
            operand_place(value, visit);
        }
        StatementKind::Resize {
            buffer,
            old,
            new,
            ok,
        } => {
            visit(buffer);
            operand_place(old, visit);
            operand_place(new, visit);
            if let Some(ok) = ok {
                visit(ok);
            }
        }
        StatementKind::MoveSlots { from, to, count } => {
            visit(from);
            visit(to);
            operand_place(count, visit);
        }
        StatementKind::TableResize {
            columns,
            count,
            old,
            new,
            ok,
            ..
        } => {
            visit(columns);
            operand_place(count, visit);
            operand_place(old, visit);
            operand_place(new, visit);
            if let Some(ok) = ok {
                visit(ok);
            }
        }
    }
}

fn terminator_places(kind: &mut TerminatorKind, visit: &mut dyn FnMut(&mut Place)) {
    if let TerminatorKind::Call {
        destination: Some(place),
        ..
    } = kind
    {
        visit(place);
    }
    terminator_operands(kind, &mut |operand| operand_place(operand, visit));
}

/// The locals a place mentions: its root's and its index locals.
fn mentioned(place: &Place) -> impl Iterator<Item = u32> + '_ {
    let root = match place.root {
        Root::Local(local) => Some(local),
        Root::Global(_) => None,
    };
    root.into_iter().chain(
        place
            .projections
            .iter()
            .filter_map(|projection| match projection {
                Projection::Index(local) => Some(*local),
                _ => None,
            }),
    )
}

/// How often each local is mentioned in the function.
fn mentions(function: &mut Function) -> Vec<usize> {
    let mut counts = vec![0; function.locals.len()];
    each_place(function, &mut |place| {
        for local in mentioned(place) {
            counts[local as usize] += 1;
        }
    });
    counts
}

fn bare_local(place: &Place) -> Option<u32> {
    match (&place.root, place.projections.is_empty()) {
        (Root::Local(local), true) => Some(*local),
        _ => None,
    }
}

// ----- fold ------------------------------------------------------------

/// A value `fold` knows: a constant, or a tuple of them (a `checked`
/// result).
#[derive(Clone, Debug, PartialEq)]
enum Known {
    One(Constant),
    Tuple(Vec<Constant>),
}

fn fold(function: &mut Function, remarks: &mut Vec<Remark>) -> bool {
    let symbol = function.symbol.clone();
    let mut changed = false;
    // Rvalues of constants become constants.
    for block in &mut function.blocks {
        for statement in &mut block.statements {
            if let StatementKind::Assign(_, rvalue) = &mut statement.kind {
                if let Some(folded) = fold_rvalue(rvalue) {
                    if *rvalue != folded {
                        *rvalue = folded;
                        changed = true;
                    }
                }
            }
        }
    }
    // A local assigned one known value once, and only read as a whole
    // (or a tuple's field), is that value where it is read.
    let counts = mentions(function);
    let mut assigned: HashMap<u32, (usize, Option<Known>)> = HashMap::new();
    for block in &function.blocks {
        for statement in &block.statements {
            if let StatementKind::Assign(place, rvalue) = &statement.kind {
                if let Some(local) = bare_local(place) {
                    let entry = assigned.entry(local).or_insert((0, None));
                    entry.0 += 1;
                    entry.1 = known(rvalue);
                }
            }
        }
    }
    let mut values: HashMap<u32, Known> = HashMap::new();
    for (local, (count, value)) in assigned {
        if local < function.params || count != 1 {
            continue;
        }
        let Some(value) = value else {
            continue;
        };
        // Every mention but the assignment must be a read we can replace.
        let mut reads = 0;
        each_operand(function, &mut |operand| {
            if let Operand::Copy(place) | Operand::Move(place) = operand {
                if replacement(place, local, &value).is_some() {
                    reads += 1;
                }
            }
        });
        if counts[local as usize] == reads + 1 {
            values.insert(local, value);
        }
    }
    if !values.is_empty() {
        let mut replaced = 0;
        each_operand(function, &mut |operand| {
            if let Operand::Copy(place) | Operand::Move(place) = operand {
                let constant = match &place.root {
                    Root::Local(local) => values
                        .get(local)
                        .and_then(|value| replacement(place, *local, value)),
                    Root::Global(_) => None,
                };
                if let Some(constant) = constant {
                    *operand = Operand::Const(constant);
                    replaced += 1;
                }
            }
        });
        if replaced > 0 {
            changed = true;
            remarks.push(Remark {
                pass: "fold",
                applied: true,
                function: symbol.clone(),
                message: format!("replaced {replaced} reads of constant locals"),
                loc: function.loc,
                proven_checks: Vec::new(),
            });
        }
    }
    // A branch or switch on a constant is a jump.
    for block in &mut function.blocks {
        let target = match &block.terminator.kind {
            TerminatorKind::Branch {
                condition: Operand::Const(Constant::Bool(value)),
                then,
                otherwise,
            } => Some(if *value { *then } else { *otherwise }),
            TerminatorKind::Switch {
                value: Operand::Const(Constant::Int(value, _)),
                cases,
                default,
            } => Some(
                cases
                    .iter()
                    .find(|(case, _)| case == value)
                    .map_or(*default, |(_, block)| *block),
            ),
            _ => None,
        };
        if let Some(target) = target {
            block.terminator.kind = TerminatorKind::Goto(target);
            changed = true;
            remarks.push(Remark {
                pass: "fold",
                applied: true,
                function: symbol.clone(),
                message: "a branch on a constant became a jump".to_owned(),
                loc: block.terminator.loc,
                proven_checks: Vec::new(),
            });
        }
    }
    changed
}

/// The constant `place` reads when `local` holds `value`: the whole of a
/// constant, or a field of a tuple of them.
fn replacement(place: &Place, local: u32, value: &Known) -> Option<Constant> {
    if place.root != Root::Local(local) {
        return None;
    }
    match (value, &place.projections[..]) {
        (Known::One(constant), []) => Some(constant.clone()),
        (Known::Tuple(constants), [Projection::Field(field)]) => {
            constants.get(*field as usize).cloned()
        }
        _ => None,
    }
}

/// What an assignment gives when `fold` can name it.
fn known(rvalue: &Rvalue) -> Option<Known> {
    match rvalue {
        Rvalue::Use(Operand::Const(constant)) if foldable(constant) => {
            Some(Known::One(constant.clone()))
        }
        Rvalue::Aggregate(AggregateKind::Tuple, operands) => operands
            .iter()
            .map(|operand| match operand {
                Operand::Const(constant) if foldable(constant) => Some(constant.clone()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(Known::Tuple),
        _ => None,
    }
}

/// The constants `fold` propagates: integers, `bool`s, `char`s and `()`.
fn foldable(constant: &Constant) -> bool {
    match constant {
        Constant::Int(_, kind) => !is_wide(*kind),
        Constant::Bool(_) | Constant::Char(_) | Constant::Unit => true,
        _ => false,
    }
}

/// `fold` leaves 128-bit integers alone: its arithmetic is on `i128`s,
/// and a `u128` is held as its bits (04 §11.02.06).
fn is_wide(kind: IntKind) -> bool {
    matches!(kind, IntKind::I128 | IntKind::U128)
}

/// `value` wrapped to `kind`'s width and signedness.
fn wrap(value: i128, kind: IntKind) -> i128 {
    let bits = kind.bits();
    let mask = (1i128 << bits) - 1;
    let low = value & mask;
    if kind.signed() && low >> (bits - 1) & 1 == 1 {
        low - (1i128 << bits)
    } else {
        low
    }
}

/// The value of `kind` an integer, `bool` or `char` constant is.
fn int_of(constant: &Constant) -> Option<(i128, Option<IntKind>)> {
    match constant {
        Constant::Int(value, kind) if !is_wide(*kind) => Some((*value, Some(*kind))),
        Constant::Bool(value) => Some((i128::from(*value), None)),
        Constant::Char(value) => Some((i128::from(u32::from(*value)), None)),
        _ => None,
    }
}

/// The constant `rvalue` computes, when its operands are constants.
fn fold_rvalue(rvalue: &Rvalue) -> Option<Rvalue> {
    let constant = |operand: &Operand| match operand {
        Operand::Const(constant) if foldable(constant) => Some(constant.clone()),
        _ => None,
    };
    let int =
        |value: i128, kind: IntKind| Some(Rvalue::Use(Operand::Const(Constant::Int(value, kind))));
    match rvalue {
        Rvalue::Binary(op, a, b) => match (constant(a)?, constant(b)?) {
            (Constant::Int(a, kind), Constant::Int(b, _)) => {
                let value = match op {
                    BinOp::Add => a + b,
                    BinOp::Sub => a - b,
                    BinOp::Mul => a.checked_mul(b)?,
                    // Lowering checks the divisor and the overflow first;
                    // what it didn't rule out stays for the program.
                    BinOp::Div | BinOp::Rem if b == 0 => return None,
                    BinOp::Div | BinOp::Rem if wrap(a, kind) != a || wrap(a / b, kind) != a / b => {
                        return None
                    }
                    BinOp::Div => a / b,
                    BinOp::Rem => a % b,
                    BinOp::And => a & b,
                    BinOp::Or => a | b,
                    BinOp::Xor => a ^ b,
                    // A shift by the width or more is LLVM's poison.
                    BinOp::Shl | BinOp::Shr if !(0..i128::from(kind.bits())).contains(&b) => {
                        return None
                    }
                    BinOp::Shl => a << b,
                    BinOp::Shr if kind.signed() => a >> b,
                    BinOp::Shr => unsigned(a, kind) >> b,
                };
                int(wrap(value, kind), kind)
            }
            (Constant::Bool(a), Constant::Bool(b)) => {
                let value = match op {
                    BinOp::And => a & b,
                    BinOp::Or => a | b,
                    BinOp::Xor => a ^ b,
                    _ => return None,
                };
                Some(Rvalue::Use(Operand::Const(Constant::Bool(value))))
            }
            _ => None,
        },
        Rvalue::Checked(op, a, b) => {
            let (Constant::Int(a, kind), Constant::Int(b, _)) = (constant(a)?, constant(b)?) else {
                return None;
            };
            let value = match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a.checked_mul(b)?,
                _ => return None,
            };
            let result = wrap(value, kind);
            Some(Rvalue::Aggregate(
                AggregateKind::Tuple,
                vec![
                    Operand::Const(Constant::Int(result, kind)),
                    Operand::Const(Constant::Bool(result != value)),
                ],
            ))
        }
        Rvalue::Unary(op, a) => match (op, constant(a)?) {
            (UnOp::Neg, Constant::Int(a, kind)) => int(wrap(-a, kind), kind),
            (UnOp::Not, Constant::Int(a, kind)) => int(wrap(!a, kind), kind),
            (UnOp::Not, Constant::Bool(a)) => Some(Rvalue::Use(Operand::Const(Constant::Bool(!a)))),
            _ => None,
        },
        Rvalue::Compare(op, a, b) => {
            let (a, a_kind) = int_of(&constant(a)?)?;
            let (b, _) = int_of(&constant(b)?)?;
            let (a, b) = match a_kind {
                Some(kind) if !kind.signed() => (unsigned(a, kind), unsigned(b, kind)),
                _ => (a, b),
            };
            let value = match op {
                CmpOp::Eq => a == b,
                CmpOp::Ne => a != b,
                CmpOp::Lt => a < b,
                CmpOp::Le => a <= b,
                CmpOp::Gt => a > b,
                CmpOp::Ge => a >= b,
            };
            Some(Rvalue::Use(Operand::Const(Constant::Bool(value))))
        }
        Rvalue::Cast(CastKind::IntToInt, a, IrType::Int(kind)) if !is_wide(*kind) => {
            let (value, _) = int_of(&constant(a)?)?;
            int(wrap(value, *kind), *kind)
        }
        _ => None,
    }
}

/// An integer constant of `kind` read as unsigned.
fn unsigned(value: i128, kind: IntKind) -> i128 {
    value & ((1i128 << kind.bits()) - 1)
}

// ----- dead code -------------------------------------------------------

fn dead_code(function: &mut Function, remarks: &mut Vec<Remark>) -> bool {
    let symbol = function.symbol.clone();
    let mut changed = thread_jumps(function);
    // Blocks no path from the entry reaches.
    let mut reached = vec![false; function.blocks.len()];
    let mut work = vec![0u32];
    while let Some(block) = work.pop() {
        if std::mem::replace(&mut reached[block as usize], true) {
            continue;
        }
        work.extend(successors(&function.blocks[block as usize].terminator.kind));
    }
    let unreached = reached.iter().filter(|reached| !**reached).count();
    if unreached > 0 {
        let mut renumber = Vec::with_capacity(reached.len());
        let mut next = 0u32;
        for reached in &reached {
            renumber.push(next);
            next += u32::from(*reached);
        }
        let blocks = std::mem::take(&mut function.blocks);
        function.blocks = blocks
            .into_iter()
            .zip(&reached)
            .filter(|(_, reached)| **reached)
            .map(|(mut block, _)| {
                retarget(&mut block.terminator.kind, &renumber);
                block
            })
            .collect();
        changed = true;
        remarks.push(Remark {
            pass: "dead_code",
            applied: true,
            function: symbol.clone(),
            message: format!("removed {unreached} unreachable blocks"),
            loc: function.loc,
            proven_checks: Vec::new(),
        });
    }
    // Pure assignments to locals nothing else mentions.
    let counts = mentions(function);
    let mut pure_targets = vec![0; function.locals.len()];
    for block in &function.blocks {
        for statement in &block.statements {
            if let StatementKind::Assign(place, rvalue) = &statement.kind {
                if let Some(local) = bare_local(place) {
                    if is_pure(rvalue) {
                        pure_targets[local as usize] += 1;
                    }
                }
            }
        }
    }
    let dead: Vec<bool> = (0..function.locals.len())
        .map(|local| {
            local as u32 >= function.params
                && pure_targets[local] > 0
                && pure_targets[local] == counts[local]
        })
        .collect();
    let mut removed = 0;
    for block in &mut function.blocks {
        block.statements.retain(|statement| {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                return true;
            };
            let keep =
                !(bare_local(place).is_some_and(|local| dead[local as usize]) && is_pure(rvalue));
            removed += usize::from(!keep);
            keep
        });
    }
    if removed > 0 {
        changed = true;
        remarks.push(Remark {
            pass: "dead_code",
            applied: true,
            function: symbol,
            message: format!("removed {removed} assignments nothing reads"),
            loc: function.loc,
            proven_checks: Vec::new(),
        });
    }
    changed
}

/// Sends each jump to a block that only jumps on straight to where that
/// block goes; the emptied blocks become unreachable.
fn thread_jumps(function: &mut Function) -> bool {
    let only_jumps = |block: &Block| match block.terminator.kind {
        TerminatorKind::Goto(next) if block.statements.is_empty() => Some(next),
        _ => None,
    };
    let count = function.blocks.len();
    let mut forward: Vec<u32> = (0..count as u32).collect();
    for (start, slot) in forward.iter_mut().enumerate() {
        let mut at = start as u32;
        let mut steps = 0;
        // A loop of empty blocks runs forever; leave it as it is.
        while let Some(next) = only_jumps(&function.blocks[at as usize]) {
            steps += 1;
            if next == start as u32 || steps > count {
                at = start as u32;
                break;
            }
            at = next;
        }
        *slot = at;
    }
    if forward
        .iter()
        .enumerate()
        .all(|(index, to)| *to as usize == index)
    {
        return false;
    }
    let mut changed = false;
    for block in &mut function.blocks {
        let before = block.terminator.kind.clone();
        retarget(&mut block.terminator.kind, &forward);
        changed |= block.terminator.kind != before;
    }
    changed
}

/// An rvalue that only computes: no allocation, no move, no abort.
fn is_pure(rvalue: &Rvalue) -> bool {
    let plain = |operand: &Operand| matches!(operand, Operand::Const(_) | Operand::Copy(_));
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, a) | Rvalue::Cast(_, a, _) | Rvalue::Length(a) => {
            plain(a)
        }
        Rvalue::Binary(_, a, b) | Rvalue::Checked(_, a, b) | Rvalue::Compare(_, a, b) => {
            plain(a) && plain(b)
        }
        Rvalue::Aggregate(AggregateKind::Box, _) => false,
        Rvalue::Aggregate(_, operands) => operands.iter().all(plain),
        Rvalue::Repeat(a, _) => plain(a),
        Rvalue::Ref { .. } | Rvalue::Discriminant(_) => true,
        _ => false,
    }
}

fn successors(kind: &TerminatorKind) -> Vec<u32> {
    match kind {
        TerminatorKind::Goto(next) => vec![*next],
        TerminatorKind::Branch {
            then, otherwise, ..
        } => vec![*then, *otherwise],
        TerminatorKind::Switch { cases, default, .. } => cases
            .iter()
            .map(|(_, block)| *block)
            .chain([*default])
            .collect(),
        TerminatorKind::Call { next, .. } => next.iter().copied().collect(),
        TerminatorKind::Return(_) | TerminatorKind::Abort(_) => Vec::new(),
    }
}

fn retarget(kind: &mut TerminatorKind, map: &[u32]) {
    match kind {
        TerminatorKind::Goto(next) => *next = map[*next as usize],
        TerminatorKind::Branch {
            then, otherwise, ..
        } => {
            *then = map[*then as usize];
            *otherwise = map[*otherwise as usize];
        }
        TerminatorKind::Switch { cases, default, .. } => {
            for (_, block) in cases {
                *block = map[*block as usize];
            }
            *default = map[*default as usize];
        }
        TerminatorKind::Call { next, .. } => {
            if let Some(next) = next {
                *next = map[*next as usize];
            }
        }
        TerminatorKind::Return(_) | TerminatorKind::Abort(_) => {}
    }
}

// ----- inline ----------------------------------------------------------

fn inline(module: &mut Module, remarks: &mut Vec<Remark>) {
    // The bodies as they were: inlined code isn't inlined again.
    let bodies: HashMap<String, Function> = module
        .functions
        .iter()
        .map(|function| (function.symbol.clone(), function.clone()))
        .collect();
    for function in &mut module.functions {
        let mut at = 0;
        while at < function.blocks.len() {
            let TerminatorKind::Call {
                callee: Callee::Direct(symbol),
                destination,
                next: Some(_),
                ..
            } = &function.blocks[at].terminator.kind
            else {
                at += 1;
                continue;
            };
            let Some(callee) = bodies.get(symbol) else {
                at += 1;
                continue;
            };
            let why_not =
                if callee.linkage != Linkage::Internal || callee.abi != crate::ir::Abi::Struck {
                    Some("it is called from outside the module")
                } else if calls_itself(callee) {
                    Some("it calls itself")
                } else if callee.blocks.iter().any(|block| {
                    matches!(block.terminator.kind, TerminatorKind::Abort(_))
                        && block.terminator.loc.is_none()
                }) {
                    // Its abort report names it, not a source location.
                    Some("it aborts without a source location")
                } else if callee.size() > INLINE_LIMIT {
                    Some("its body is too large")
                } else if destination.is_none() && callee.result != IrType::Unit {
                    Some("its result is not used")
                } else {
                    None
                };
            let loc = function.blocks[at].terminator.loc;
            if let Some(reason) = why_not {
                if callee.symbol != function.symbol && callee.linkage == Linkage::Internal {
                    remarks.push(Remark {
                        pass: "inline",
                        applied: false,
                        function: function.symbol.clone(),
                        message: format!("`{}` not inlined: {reason}", callee.symbol),
                        loc,
                        proven_checks: Vec::new(),
                    });
                }
                at += 1;
                continue;
            }
            let callee = callee.clone();
            remarks.push(Remark {
                pass: "inline",
                applied: true,
                function: function.symbol.clone(),
                message: format!("inlined `{}`", callee.symbol),
                loc,
                proven_checks: Vec::new(),
            });
            splice(function, at, &callee);
            at += 1;
        }
    }
}

fn calls_itself(function: &Function) -> bool {
    function.blocks.iter().any(|block| {
        matches!(&block.terminator.kind, TerminatorKind::Call { callee: Callee::Direct(symbol), .. }
            if *symbol == function.symbol)
    })
}

/// Replaces the call ending block `at` with `callee`'s body: its locals
/// and blocks are appended, its parameters take the arguments, and each
/// `return` stores into the call's destination and jumps to its `next`.
fn splice(function: &mut Function, at: usize, callee: &Function) {
    let TerminatorKind::Call {
        args,
        destination,
        next: Some(next),
        ..
    } = function.blocks[at].terminator.kind.clone()
    else {
        return;
    };
    let base = function.locals.len() as u32;
    let first = function.blocks.len() as u32;
    function.locals.extend(callee.locals.iter().cloned());
    let loc = function.blocks[at].terminator.loc;
    // Code inlined into inlined code keeps the outer call's site.
    let inlined_at = function.blocks[at].inlined_at.or(loc);
    for (index, arg) in args.into_iter().enumerate() {
        function.blocks[at].statements.push(Statement {
            kind: StatementKind::Assign(Place::local(base + index as u32), Rvalue::Use(arg)),
            loc,
        });
    }
    function.blocks[at].terminator = Terminator {
        kind: TerminatorKind::Goto(first),
        loc,
    };
    let mut body = callee.clone();
    each_place(&mut body, &mut |place| {
        if let Root::Local(local) = &mut place.root {
            *local += base;
        }
        for projection in &mut place.projections {
            if let Projection::Index(local) = projection {
                *local += base;
            }
        }
    });
    let shift: Vec<u32> = (0..body.blocks.len() as u32)
        .map(|block| block + first)
        .collect();
    for mut block in body.blocks {
        retarget(&mut block.terminator.kind, &shift);
        if let TerminatorKind::Return(value) = &block.terminator.kind {
            if let Some(destination) = &destination {
                block.statements.push(Statement {
                    kind: StatementKind::Assign(destination.clone(), Rvalue::Use(value.clone())),
                    loc: block.terminator.loc,
                });
            }
            block.terminator.kind = TerminatorKind::Goto(next);
        }
        block.inlined_at = inlined_at;
        function.blocks.push(block);
    }
}
