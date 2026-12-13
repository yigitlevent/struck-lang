//! `loops`: a checked loop's fast copy (04 §11.04).
//!
//! A counted loop `for (let i in a..n)` whose body is one straight line of
//! blocks (no call, no branch but checks, only assignments, every store an
//! element store of a scalar) gets:
//!
//! - its statements that don't change in the body moved before it, such
//!   as a `Vec`'s length or a table's column address;
//! - a test before it, `n <= length`, for each bounds check whose index is
//!   `i` and whose length is known before it. When every test holds, a
//!   copy of the loop runs without those checks; otherwise the loop runs as
//!   written, and aborts at the same iteration with the same report;
//! - when the only check left in the copy is one overflow check, the copy
//!   records whether it failed and aborts after it with its report, so its
//!   body has no branch.
//!
//! Nothing else changes: the copy does what the loop does, up to an abort
//! nothing can tell apart (03 §09.05).

use super::{bare_local, Remark};
use crate::ir::{
    AbortKind, BinOp, Block, CmpOp, Constant, Function, IrType, Loc, Local, Operand, Place,
    Projection, Root, Rvalue, Statement, StatementKind, Terminator, TerminatorKind, TypeDef,
    TypeDefKind,
};
use std::collections::{HashMap, HashSet};

/// The most statements a loop's body may have to be copied.
const LOOP_LIMIT: usize = 64;

/// Runs the pass over every function of the module.
pub(super) fn loops(types: &[TypeDef], function: &mut Function, remarks: &mut Vec<Remark>) {
    let mut header = 0;
    while header < function.blocks.len() {
        if let Some(found) = counted_loop(function, header) {
            let loc = function.blocks[header].terminator.loc;
            match copy_loop(types, function, &found) {
                Ok((message, proven_checks)) => remarks.push(Remark {
                    proven_checks,
                    ..remark(function, true, message, loc)
                }),
                Err(why) => remarks.push(remark(
                    function,
                    false,
                    format!("loop left as written: {why}"),
                    loc,
                )),
            }
        }
        header += 1;
    }
}

fn remark(function: &Function, applied: bool, message: String, loc: Option<Loc>) -> Remark {
    Remark {
        pass: "loops",
        applied,
        function: function.symbol.clone(),
        message,
        loc,
        proven_checks: Vec::new(),
    }
}

/// A loop `header: c = lt i, n; branch c, body, exit` entered from one
/// block that jumps to it.
struct CountedLoop {
    header: usize,
    preheader: usize,
    counter: u32,
    bound: Operand,
    exit: u32,
    first: u32,
}

/// The loop whose header is block `header`, when it has the counted form.
fn counted_loop(function: &Function, header: usize) -> Option<CountedLoop> {
    let block = &function.blocks[header];
    let [Statement {
        kind: StatementKind::Assign(test, Rvalue::Compare(CmpOp::Lt, Operand::Copy(counter), bound)),
        ..
    }] = block.statements.as_slice()
    else {
        return None;
    };
    let TerminatorKind::Branch {
        condition: Operand::Copy(condition),
        then,
        otherwise,
    } = &block.terminator.kind
    else {
        return None;
    };
    let test = bare_local(test)?;
    if bare_local(condition)? != test {
        return None;
    }
    let counter = bare_local(counter)?;
    // The back edge comes from a block the body reaches; the entry doesn't.
    let inside = reached_from(function, *then, header);
    let (back, entries): (Vec<usize>, Vec<usize>) = predecessors(function, header as u32)
        .into_iter()
        .partition(|from| inside.contains(from));
    let ([preheader], [_]) = (entries.as_slice(), back.as_slice()) else {
        return None;
    };
    if !matches!(function.blocks[*preheader].terminator.kind, TerminatorKind::Goto(to) if to as usize == header)
    {
        return None;
    }
    Some(CountedLoop {
        header,
        preheader: *preheader,
        counter,
        bound: bound.clone(),
        exit: *otherwise,
        first: *then,
    })
}

/// The blocks reached from `start` without passing through `header`.
fn reached_from(function: &Function, start: u32, header: usize) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut work = vec![start as usize];
    while let Some(at) = work.pop() {
        if at == header || !seen.insert(at) {
            continue;
        }
        work.extend(
            super::successors(&function.blocks[at].terminator.kind)
                .into_iter()
                .map(|next| next as usize),
        );
    }
    seen
}

/// Whether `statement` is `counter = add counter, 1`.
fn increments(statement: &Statement, counter: u32) -> bool {
    matches!(&statement.kind,
        StatementKind::Assign(place, Rvalue::Binary(BinOp::Add, Operand::Copy(read), Operand::Const(Constant::Int(1, _))))
            if bare_local(place) == Some(counter) && bare_local(read) == Some(counter))
}

fn predecessors(function: &Function, target: u32) -> Vec<usize> {
    function
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| super::successors(&block.terminator.kind).contains(&target))
        .map(|(index, _)| index)
        .collect()
}

/// A body block and how it ends.
struct BodyBlock {
    index: usize,
    end: End,
}

enum End {
    /// To the next body block, or back to the header.
    Next(u32),
    /// A check: `then` aborts, `next` goes on.
    Check { abort: u32, next: u32 },
}

/// The body's blocks in order, from the header's `first` to the block that
/// jumps back to it.
fn body_blocks(function: &Function, found: &CountedLoop) -> Result<Vec<BodyBlock>, String> {
    let header = found.header as u32;
    let mut body = Vec::new();
    let mut at = found.first;
    let mut from = header as usize;
    loop {
        let index = at as usize;
        if index == found.header || body.iter().any(|b: &BodyBlock| b.index == index) {
            return Err("its body loops inside".to_owned());
        }
        if predecessors(function, at) != [from] {
            return Err("its body is entered from elsewhere".to_owned());
        }
        let block = &function.blocks[index];
        let end = match &block.terminator.kind {
            TerminatorKind::Goto(next) => End::Next(*next),
            TerminatorKind::Branch {
                then, otherwise, ..
            } if aborts(function, *then) => End::Check {
                abort: *then,
                next: *otherwise,
            },
            TerminatorKind::Call { .. } => return Err("its body has a call".to_owned()),
            _ => return Err("its body branches".to_owned()),
        };
        body.push(BodyBlock { index, end });
        match body.last().map(|b| &b.end) {
            Some(End::Next(next)) if *next == header => return Ok(body),
            Some(End::Next(next) | End::Check { next, .. }) => {
                from = index;
                at = *next;
            }
            None => unreachable!(),
        }
    }
}

/// Moves the body's one step of `counter` to its end, when nothing after
/// the step reads it: a chain's loop steps its index right after taking
/// the element (03 §09.04).
fn step_at_end(function: &mut Function, body: &[BodyBlock], counter: u32) -> Result<(), String> {
    let not_stepped = || "its counter isn't stepped by one at its end".to_owned();
    let mut step: Option<(usize, usize)> = None;
    let mut read_after = false;
    for b in body {
        let block = &function.blocks[b.index];
        for (s, statement) in block.statements.iter().enumerate() {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                continue;
            };
            let mut reads =
                !place.projections.is_empty() && mentioned(place).any(|local| local == counter);
            let mut copy = rvalue.clone();
            super::rvalue_operands(&mut copy, &mut |operand| {
                if let Operand::Copy(read) | Operand::Move(read) = operand {
                    reads |= mentioned(read).any(|local| local == counter);
                }
            });
            if bare_local(place) == Some(counter) {
                if step.is_some() || !increments(statement, counter) {
                    return Err(not_stepped());
                }
                step = Some((b.index, s));
                continue;
            }
            read_after |= step.is_some() && reads;
        }
        if let TerminatorKind::Branch {
            condition: Operand::Copy(condition),
            ..
        } = &block.terminator.kind
        {
            read_after |= step.is_some() && mentioned(condition).any(|local| local == counter);
        }
    }
    let Some((block, at)) = step else {
        return Err(not_stepped());
    };
    if read_after {
        return Err(not_stepped());
    }
    let latch = body.last().map(|b| b.index).unwrap_or(block);
    let statement = function.blocks[block].statements.remove(at);
    function.blocks[latch].statements.push(statement);
    Ok(())
}

/// Whether block `index` does nothing but abort.
fn aborts(function: &Function, index: u32) -> bool {
    let block = &function.blocks[index as usize];
    block.statements.is_empty() && matches!(block.terminator.kind, TerminatorKind::Abort(_))
}

/// What the body does, as the pass needs it.
struct Facts {
    /// Locals the body assigns as a whole.
    written: HashSet<u32>,
    /// The scalar types the body stores to elements.
    stored: Vec<IrType>,
    /// Locals equal to the counter in every iteration.
    counters: HashSet<u32>,
}

fn copy_loop(
    types: &[TypeDef],
    function: &mut Function,
    found: &CountedLoop,
) -> Result<(String, Vec<u32>), String> {
    let body = body_blocks(function, found)?;
    let statements: usize = body
        .iter()
        .map(|b| function.blocks[b.index].statements.len())
        .sum();
    if statements > LOOP_LIMIT {
        return Err(format!(
            "its body has {statements} statements, over the size limit of {LOOP_LIMIT}"
        ));
    }
    step_at_end(function, &body, found.counter)?;
    let assigned = assignments(types, function);
    let facts = facts(types, function, &body, found, &assigned)?;
    if let Operand::Copy(place) = &found.bound {
        if mentioned(place).any(|local| facts.written.contains(&local)) {
            return Err("its bound changes in its body".to_owned());
        }
    }
    let taken = address_taken(function);
    forward_fields(types, function, &body, &facts, &assigned, &taken);
    // Statements that don't change in the body, in order.
    let mut hoisted: Vec<(usize, usize)> = Vec::new();
    let mut moved: HashSet<u32> = HashSet::new();
    for b in &body {
        for (s, statement) in function.blocks[b.index].statements.iter().enumerate() {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                continue;
            };
            let Some(local) = bare_local(place) else {
                continue;
            };
            if assigned.get(&local) != Some(&1) || facts.counters.contains(&local) {
                continue;
            }
            let fixed = |place: &Place| invariant(types, function, place, &facts, &moved, &taken);
            if speculable(rvalue, &fixed) {
                hoisted.push((b.index, s));
                moved.insert(local);
            }
        }
    }
    // Bounds checks whose index is the counter and whose length is known
    // before the loop.
    let mut proven: Vec<(usize, Operand)> = Vec::new();
    // Their abort blocks, which the original loop alone reaches after the
    // rewrite; the pass only adds blocks, so their numbers stay.
    let mut proven_aborts: Vec<u32> = Vec::new();
    for b in &body {
        let End::Check { abort, .. } = b.end else {
            continue;
        };
        if !matches!(
            function.blocks[abort as usize].terminator.kind,
            TerminatorKind::Abort(AbortKind::Bounds { .. })
        ) {
            continue;
        }
        let block = &function.blocks[b.index];
        let TerminatorKind::Branch {
            condition: Operand::Copy(condition),
            ..
        } = &block.terminator.kind
        else {
            continue;
        };
        let Some(Statement {
            kind:
                StatementKind::Assign(test, Rvalue::Compare(CmpOp::Ge, Operand::Copy(index), length)),
            ..
        }) = block.statements.last()
        else {
            continue;
        };
        if bare_local(test).is_none() || bare_local(test) != bare_local(condition) {
            continue;
        }
        if !bare_local(index).is_some_and(|index| facts.counters.contains(&index)) {
            continue;
        }
        let known = match length {
            Operand::Const(_) => true,
            Operand::Copy(place) => invariant(types, function, place, &facts, &moved, &taken),
            Operand::Move(_) => false,
        };
        if known {
            proven.push((b.index, length.clone()));
            proven_aborts.push(abort);
        }
    }
    let checked: HashSet<usize> = proven.iter().map(|(block, _)| *block).collect();
    let (delayed, kept) = match delayed_check(function, &body, &checked) {
        Ok(site) => (site, None),
        Err(why) => (None, Some(why)),
    };
    if proven.is_empty() && hoisted.is_empty() && delayed.is_none() {
        return Err(kept.unwrap_or_else(|| "nothing in it is known before it".to_owned()));
    }
    let hoisted_count = hoisted.len();
    let proven_count = proven.len();
    let delays = delayed.is_some();
    rewrite(function, found, &body, &hoisted, &proven, delayed.as_ref());
    let mut message = if proven_count == 0 && !delays {
        format!("loop kept, {hoisted_count} statements moved before it")
    } else {
        format!(
            "loop copied: {proven_count} bounds checks tested once before it, \
             {hoisted_count} statements moved before it"
        )
    };
    if delays {
        message += ", 1 overflow check recorded and tested after it";
    }
    if let Some(why) = kept {
        message += &format!(", overflow checks kept: {why}");
    }
    Ok((message, proven_aborts))
}

/// An overflow check of the copy that records whether it failed instead of
/// aborting: block `block` ends `branch copy r.1, abort, next`.
struct Delayed {
    block: usize,
    abort: u32,
}

/// The copy's overflow check that can wait until the loop ends (04 §11.04):
/// it is the only check left in the copy, and no result that may have
/// wrapped becomes an index, a divisor, a shift, a length or a branch, or
/// is carried to the next iteration. `Ok(None)` when the copy has no
/// overflow check; `Err` names why the checks stay.
fn delayed_check(
    function: &Function,
    body: &[BodyBlock],
    checked: &HashSet<usize>,
) -> Result<Option<Delayed>, String> {
    let checked_results: HashSet<u32> = body
        .iter()
        .flat_map(|b| &function.blocks[b.index].statements)
        .filter_map(|statement| match &statement.kind {
            StatementKind::Assign(place, Rvalue::Checked(..)) => bare_local(place),
            _ => None,
        })
        .collect();
    let mut sites = Vec::new();
    let mut tainted: HashSet<u32> = HashSet::new();
    let mut other = false;
    for b in body {
        let End::Check { abort, .. } = b.end else {
            continue;
        };
        if checked.contains(&b.index) {
            continue;
        }
        let overflow = matches!(
            function.blocks[abort as usize].terminator.kind,
            TerminatorKind::Abort(AbortKind::Overflow)
        );
        let flag = match &function.blocks[b.index].terminator.kind {
            TerminatorKind::Branch {
                condition: Operand::Copy(place),
                ..
            } => match (&place.root, place.projections.as_slice()) {
                (Root::Local(r), [Projection::Field(1)]) if checked_results.contains(r) => Some(*r),
                _ => None,
            },
            _ => None,
        };
        match flag {
            Some(r) if overflow => {
                tainted.insert(r);
                sites.push(Delayed {
                    block: b.index,
                    abort,
                });
            }
            _ => other = true,
        }
    }
    if sites.is_empty() {
        return Ok(None);
    }
    if other {
        return Err("another check in it may abort first".to_owned());
    }
    // Which of two checks failed first needs the iteration each failed in,
    // and keeping the earliest costs more than the checks on x86-64 without
    // SSE4.1 (07 §16.01 "Not vectorized").
    if sites.len() > 1 {
        return Err(format!(
            "it has {} of them, and finding the first that failed costs more than the checks",
            sites.len()
        ));
    }
    // A wrapped result may reach later iterations through a local or an
    // element, so the taint runs to a fixed point.
    let mut memory = false;
    loop {
        let before = (tainted.len(), memory);
        for b in body {
            for statement in &function.blocks[b.index].statements {
                let StatementKind::Assign(place, rvalue) = &statement.kind else {
                    continue;
                };
                let reads = |place: &Place| match place.root {
                    Root::Local(local) => {
                        tainted.contains(&local)
                            || (memory
                                && place
                                    .projections
                                    .iter()
                                    .any(|p| matches!(p, Projection::Index(_) | Projection::Deref)))
                    }
                    _ => false,
                };
                let indexes = |place: &Place| {
                    place
                        .projections
                        .iter()
                        .any(|p| matches!(p, Projection::Index(index) if tainted.contains(index)))
                };
                if indexes(place) {
                    return Err("a result that may have wrapped is an index".to_owned());
                }
                let mut copy = rvalue.clone();
                let mut read = false;
                let mut index = false;
                super::rvalue_operands(&mut copy, &mut |operand| {
                    if let Operand::Copy(place) | Operand::Move(place) = operand {
                        read |= reads(place);
                        index |= indexes(place);
                    }
                });
                if let Rvalue::MakeSlice { start, .. } = rvalue {
                    index |= indexes(start) || reads(start);
                }
                if index {
                    return Err("a result that may have wrapped is an index".to_owned());
                }
                if read {
                    match rvalue {
                        Rvalue::Binary(BinOp::Div | BinOp::Rem | BinOp::Shl | BinOp::Shr, ..) => {
                            return Err(
                                "a result that may have wrapped is a divisor or a shift".to_owned()
                            );
                        }
                        Rvalue::Length(_) | Rvalue::MakeSlice { .. } | Rvalue::Column { .. } => {
                            return Err("a result that may have wrapped is a length".to_owned());
                        }
                        _ => {}
                    }
                    match bare_local(place) {
                        Some(local) => {
                            tainted.insert(local);
                        }
                        None => memory = true,
                    }
                }
            }
        }
        if (tainted.len(), memory) == before {
            break;
        }
    }
    // A local read before the body assigns it holds the last iteration's
    // value. When that value may have wrapped, as a running sum's does, the
    // loop can't be vectorized, so delaying its checks only adds work.
    let mut assigned: HashSet<u32> = HashSet::new();
    for b in body {
        for statement in &function.blocks[b.index].statements {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                continue;
            };
            let mut copy = rvalue.clone();
            let mut carried = false;
            super::rvalue_operands(&mut copy, &mut |operand| {
                if let Operand::Copy(read) | Operand::Move(read) = operand {
                    if let Root::Local(local) = read.root {
                        carried |= tainted.contains(&local) && !assigned.contains(&local);
                    }
                }
            });
            if carried {
                return Err(
                    "a result that may have wrapped is carried to the next iteration".to_owned(),
                );
            }
            if let Some(local) = bare_local(place) {
                assigned.insert(local);
            }
        }
    }
    Ok(sites.pop())
}

/// Reads of a record's field in the body read the operand the record was
/// built from, when that operand doesn't change in the body: a row view's
/// buffer and capacity become the table's own (02 §07.02). The record is a
/// local the function assigns once, in the body, from an aggregate or a
/// copy or move of one.
fn forward_fields(
    types: &[TypeDef],
    function: &mut Function,
    body: &[BodyBlock],
    facts: &Facts,
    assigned: &HashMap<u32, usize>,
    taken: &HashSet<u32>,
) {
    let mut parts: HashMap<u32, Vec<Operand>> = HashMap::new();
    for b in body {
        for statement in &function.blocks[b.index].statements {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                continue;
            };
            let Some(local) = bare_local(place).filter(|local| assigned.get(local) == Some(&1))
            else {
                continue;
            };
            let built = match rvalue {
                Rvalue::Aggregate(_, operands) => Some(operands.clone()),
                Rvalue::Use(Operand::Copy(from) | Operand::Move(from)) => {
                    bare_local(from).and_then(|from| parts.get(&from).cloned())
                }
                _ => None,
            };
            if let Some(built) = built {
                parts.insert(local, built);
            }
        }
    }
    if parts.is_empty() {
        return;
    }
    let none = HashSet::new();
    let fixed: HashMap<u32, Vec<Option<Operand>>> = parts
        .into_iter()
        .map(|(local, operands)| {
            let operands = operands
                .into_iter()
                .map(|operand| match &operand {
                    Operand::Const(_) => Some(operand),
                    Operand::Copy(place)
                        if invariant(types, function, place, facts, &none, taken) =>
                    {
                        Some(operand)
                    }
                    _ => None,
                })
                .collect();
            (local, operands)
        })
        .collect();
    let forward = |operand: &mut Operand| {
        let Operand::Copy(place) = operand else {
            return;
        };
        let Root::Local(local) = place.root else {
            return;
        };
        let Some(Projection::Field(k)) = place.projections.first() else {
            return;
        };
        let Some(Some(source)) = fixed.get(&local).and_then(|f| f.get(*k as usize)) else {
            return;
        };
        let rest = &place.projections[1..];
        match source {
            Operand::Copy(from) => {
                let mut from = from.clone();
                from.projections.extend_from_slice(rest);
                *operand = Operand::Copy(from);
            }
            _ if rest.is_empty() => *operand = source.clone(),
            _ => {}
        }
    };
    let mut forward = forward;
    for b in body {
        for statement in &mut function.blocks[b.index].statements {
            if let StatementKind::Assign(_, rvalue) = &mut statement.kind {
                super::rvalue_operands(rvalue, &mut forward);
            }
        }
    }
}

/// How often each local is assigned as a whole, a call's result counting
/// as two (never moved). A store through a pointer or into a buffer's slot
/// changes memory the local reaches, not the local.
fn assignments(types: &[TypeDef], function: &Function) -> HashMap<u32, usize> {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for local in 0..function.params {
        counts.insert(local, 2);
    }
    for block in &function.blocks {
        for statement in &block.statements {
            match &statement.kind {
                StatementKind::Assign(place, _) => {
                    if let Root::Local(local) = place.root {
                        let weight = if place.projections.is_empty() {
                            1
                        } else if changes_local(types, function, place) {
                            2
                        } else {
                            0
                        };
                        *counts.entry(local).or_default() += weight;
                    }
                }
                _ => {
                    let mut kind = statement.kind.clone();
                    super::statement_places(&mut kind, &mut |place| {
                        if let Root::Local(local) = place.root {
                            *counts.entry(local).or_default() += 2;
                        }
                    });
                }
            }
        }
        if let TerminatorKind::Call {
            destination: Some(place),
            ..
        } = &block.terminator.kind
        {
            if let Root::Local(local) = place.root {
                *counts.entry(local).or_default() += 2;
            }
        }
    }
    counts
}

/// The body's writes and counter copies; an error names what the pass
/// doesn't handle.
fn facts(
    types: &[TypeDef],
    function: &Function,
    body: &[BodyBlock],
    found: &CountedLoop,
    assigned: &HashMap<u32, usize>,
) -> Result<Facts, String> {
    let mut facts = Facts {
        written: HashSet::new(),
        stored: Vec::new(),
        counters: HashSet::from([found.counter]),
    };
    for b in body {
        for statement in &function.blocks[b.index].statements {
            let StatementKind::Assign(place, rvalue) = &statement.kind else {
                return Err("its body does more than assign".to_owned());
            };
            if !allowed(rvalue) {
                return Err("its body borrows, allocates or uses an atomic".to_owned());
            }
            if let Some(local) = bare_local(place) {
                facts.written.insert(local);
                if let Rvalue::Use(Operand::Copy(read)) = rvalue {
                    let copies = bare_local(read).is_some_and(|r| facts.counters.contains(&r));
                    if copies && assigned.get(&local) == Some(&1) {
                        facts.counters.insert(local);
                    }
                }
                continue;
            }
            if !matches!(place.projections.last(), Some(Projection::Index(_))) {
                return Err("its body writes a field".to_owned());
            }
            let mut leaves = Vec::new();
            match place_type(types, function, place) {
                Some(ty) if numbers(types, &ty, &mut leaves, &mut Vec::new()) => {
                    for ty in leaves {
                        if !facts.stored.contains(&ty) {
                            facts.stored.push(ty);
                        }
                    }
                }
                _ => return Err("its body stores an element that isn't a number".to_owned()),
            }
        }
    }
    Ok(facts)
}

/// The rvalues a body may compute: no borrow, allocation or atomic.
fn allowed(rvalue: &Rvalue) -> bool {
    matches!(
        rvalue,
        Rvalue::Use(_)
            | Rvalue::Binary(..)
            | Rvalue::Checked(..)
            | Rvalue::Unary(..)
            | Rvalue::Compare(..)
            | Rvalue::Cast(..)
            | Rvalue::Aggregate(..)
            | Rvalue::Repeat(..)
            | Rvalue::Length(_)
            | Rvalue::MakeSlice { .. }
            | Rvalue::Column { .. }
    )
}

/// Whether computing `rvalue` before the loop is safe: it can't trap, and
/// every place it reads is fixed.
fn speculable(rvalue: &Rvalue, fixed: &dyn Fn(&Place) -> bool) -> bool {
    let operand = |operand: &Operand| match operand {
        Operand::Const(_) => true,
        Operand::Copy(place) => fixed(place),
        Operand::Move(_) => false,
    };
    match rvalue {
        Rvalue::Use(a) | Rvalue::Unary(_, a) | Rvalue::Cast(_, a, _) | Rvalue::Length(a) => {
            operand(a)
        }
        Rvalue::Binary(op, a, b) => {
            !matches!(op, BinOp::Div | BinOp::Rem | BinOp::Shl | BinOp::Shr)
                && operand(a)
                && operand(b)
        }
        Rvalue::Compare(_, a, b) => operand(a) && operand(b),
        Rvalue::Aggregate(_, parts) => parts.iter().all(operand),
        Rvalue::Repeat(a, _) => operand(a),
        // Address arithmetic: the start place isn't read.
        Rvalue::MakeSlice { start, length, .. } => {
            mentioned(start).all(|local| fixed(&Place::local(local))) && operand(length)
        }
        Rvalue::Column {
            columns, capacity, ..
        } => operand(columns) && operand(capacity),
        _ => false,
    }
}

/// Whether `place` holds the same value in every iteration: no local it
/// names is assigned in the body (or each was moved before it), and no
/// element store in the body has a type its value contains. Struck has no
/// pointer casts, so a store of an `f32` can't change a `usize`.
fn invariant(
    types: &[TypeDef],
    function: &Function,
    place: &Place,
    facts: &Facts,
    moved: &HashSet<u32>,
    taken: &HashSet<u32>,
) -> bool {
    if !matches!(place.root, Root::Local(_)) {
        return false;
    }
    if mentioned(place).any(|local| facts.written.contains(&local) && !moved.contains(&local)) {
        return false;
    }
    if place.projections.is_empty() {
        return true;
    }
    let Some(ty) = place_type(types, function, place) else {
        return false;
    };
    // A whole local the body assigns may be what a pointer reaches.
    let reached = facts
        .written
        .iter()
        .filter(|local| taken.contains(local))
        .filter_map(|local| function.locals.get(*local as usize).map(|l| &l.ty));
    !facts
        .stored
        .iter()
        .chain(reached)
        .any(|stored| contains(types, &ty, stored, &mut Vec::new()))
}

/// Locals whose address the function takes.
fn address_taken(function: &Function) -> HashSet<u32> {
    let mut taken = HashSet::new();
    for block in &function.blocks {
        for statement in &block.statements {
            if let StatementKind::Assign(
                _,
                Rvalue::Ref { place, .. } | Rvalue::MakeSlice { start: place, .. },
            ) = &statement.kind
            {
                if let Root::Local(local) = place.root {
                    taken.insert(local);
                }
            }
        }
    }
    taken
}

/// Every local `place` names: its root and its indexes.
fn mentioned(place: &Place) -> impl Iterator<Item = u32> + '_ {
    super::mentioned(place)
}

fn scalar(ty: &IrType) -> bool {
    matches!(
        ty,
        IrType::Bool | IrType::Char | IrType::Int(_) | IrType::Float(_)
    )
}

/// Whether every value in `ty`'s bytes is a number, `bool` or `char`; `ty`
/// and the types inside it go in `found`. A record, tuple or array of
/// numbers counts; a pointer or a union doesn't.
fn numbers(types: &[TypeDef], ty: &IrType, found: &mut Vec<IrType>, seen: &mut Vec<u32>) -> bool {
    found.push(ty.clone());
    match ty {
        _ if scalar(ty) => true,
        IrType::Tuple(parts) => parts.iter().all(|part| numbers(types, part, found, seen)),
        IrType::Array(element, _) => numbers(types, element, found, seen),
        IrType::Named(index) => {
            if seen.contains(index) {
                return false;
            }
            seen.push(*index);
            match types.get(*index as usize).map(|def| &def.kind) {
                Some(TypeDefKind::Record(fields)) => fields
                    .iter()
                    .all(|field| numbers(types, &field.ty, found, seen)),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether a value of type `outer` holds a value of the scalar `inner`
/// anywhere in its own bytes.
fn contains(types: &[TypeDef], outer: &IrType, inner: &IrType, seen: &mut Vec<u32>) -> bool {
    if outer == inner {
        return true;
    }
    match outer {
        IrType::Tuple(parts) => parts.iter().any(|part| contains(types, part, inner, seen)),
        IrType::Array(element, _) => contains(types, element, inner, seen),
        IrType::Named(index) => {
            if seen.contains(index) {
                return false;
            }
            seen.push(*index);
            let Some(def) = types.get(*index as usize) else {
                return true;
            };
            match &def.kind {
                TypeDefKind::Record(fields) => fields
                    .iter()
                    .any(|field| contains(types, &field.ty, inner, seen)),
                TypeDefKind::Union(variants) => variants.iter().any(|variant| {
                    variant
                        .fields
                        .iter()
                        .any(|field| contains(types, &field.ty, inner, seen))
                }),
            }
        }
        _ => false,
    }
}

/// Whether a store to `place` changes its root local's own bytes: it
/// reaches no pointer's target and no buffer's slot on the way.
fn changes_local(types: &[TypeDef], function: &Function, place: &Place) -> bool {
    for end in 0..place.projections.len() {
        let projection = &place.projections[end];
        if matches!(projection, Projection::Deref) {
            return false;
        }
        if matches!(projection, Projection::Index(_)) {
            let base = Place {
                root: place.root.clone(),
                projections: place.projections[..end].to_vec(),
            };
            match place_type(types, function, &base) {
                Some(IrType::Array(..)) => {}
                Some(IrType::Buffer(_) | IrType::ArenaBuffer(_)) => return false,
                _ => return true,
            }
        }
    }
    true
}

/// The type of `place`, as the verifier gives it.
fn place_type(types: &[TypeDef], function: &Function, place: &Place) -> Option<IrType> {
    let Root::Local(local) = place.root else {
        return None;
    };
    let mut current = function.locals.get(local as usize)?.ty.clone();
    let mut variant: Option<u32> = None;
    for projection in &place.projections {
        current = match (projection, &current, variant.take()) {
            (Projection::Deref, IrType::Ptr { target, .. }, None)
            | (Projection::Deref, IrType::Box(target) | IrType::ArenaBox(target), None) => {
                (**target).clone()
            }
            (Projection::Field(field), IrType::Tuple(parts), None) => {
                parts.get(*field as usize)?.clone()
            }
            (Projection::Field(field), IrType::Named(index), chosen) => {
                match (&types.get(*index as usize)?.kind, chosen) {
                    (TypeDefKind::Record(fields), None) => fields.get(*field as usize)?.ty.clone(),
                    (TypeDefKind::Union(variants), Some(chosen)) => variants
                        .get(chosen as usize)?
                        .fields
                        .get(*field as usize)?
                        .ty
                        .clone(),
                    _ => return None,
                }
            }
            (Projection::Variant(chosen), IrType::Named(_), None) => {
                variant = Some(*chosen);
                continue;
            }
            (
                Projection::Index(_),
                IrType::Array(element, _)
                | IrType::Slice(element)
                | IrType::Buffer(element)
                | IrType::ArenaBuffer(element),
                None,
            ) => (**element).clone(),
            (Projection::Index(_), IrType::Str, None) => IrType::Int(crate::ir::IntKind::U8),
            (Projection::Field(0), IrType::ArenaBuffer(element), None) => {
                IrType::Buffer(element.clone())
            }
            _ => return None,
        };
    }
    variant.is_none().then_some(current)
}

/// Moves the hoisted statements before the loop and, when bounds checks
/// are proven, adds the test and the fast copy.
fn rewrite(
    function: &mut Function,
    found: &CountedLoop,
    body: &[BodyBlock],
    hoisted: &[(usize, usize)],
    proven: &[(usize, Operand)],
    delayed: Option<&Delayed>,
) {
    let mut moved: Vec<Statement> = hoisted
        .iter()
        .map(|&(block, statement)| function.blocks[block].statements[statement].clone())
        .collect();
    let header_loc = function.blocks[found.header].terminator.loc;
    let header_inlined = function.blocks[found.header].inlined_at;
    // Whether the delayed check failed in any iteration of the copy.
    let failed = delayed.map(|_| {
        let failed = fresh(&mut function.locals, IrType::Bool);
        moved.push(Statement {
            kind: StatementKind::Assign(
                Place::local(failed),
                Rvalue::Use(Operand::Const(Constant::Bool(false))),
            ),
            loc: header_loc,
        });
        failed
    });
    // The moved statements can't trap, so they run before the tests.
    function.blocks[found.preheader].statements.extend(moved);
    if proven.is_empty() && delayed.is_none() {
        // Nothing else changes.
        for &(block, statement) in hoisted.iter().rev() {
            function.blocks[block].statements.remove(statement);
        }
        return;
    }
    let base = function.blocks.len() as u32;
    // New blocks: the tests, the copy's header, then its body, then the
    // delayed check.
    let limits: Vec<&Operand> = proven.iter().map(|(_, length)| length).collect();
    let tests = limits.len() as u32;
    let fast_header = base + tests;
    let copy_of: HashMap<usize, u32> = body
        .iter()
        .enumerate()
        .map(|(n, b)| (b.index, fast_header + 1 + n as u32))
        .collect();
    let first_copy = copy_of[&body[0].index];
    let mut new_blocks: Vec<Block> = Vec::new();
    for (n, length) in limits.iter().enumerate() {
        let holds = function.locals.len() as u32;
        function.locals.push(Local {
            ty: IrType::Bool,
            name: None,
        });
        let statements = vec![Statement {
            kind: StatementKind::Assign(
                Place::local(holds),
                Rvalue::Compare(CmpOp::Le, found.bound.clone(), (*length).clone()),
            ),
            loc: header_loc,
        }];
        let next = if n + 1 == limits.len() {
            fast_header
        } else {
            base + n as u32 + 1
        };
        new_blocks.push(Block {
            statements,
            terminator: Terminator {
                kind: TerminatorKind::Branch {
                    condition: Operand::Copy(Place::local(holds)),
                    then: next,
                    otherwise: found.header as u32,
                },
                loc: header_loc,
            },
            inlined_at: header_inlined,
        });
    }
    let after = fast_header + 1 + body.len() as u32;
    let mut header = function.blocks[found.header].clone();
    if let TerminatorKind::Branch {
        then, otherwise, ..
    } = &mut header.terminator.kind
    {
        *then = first_copy;
        if delayed.is_some() {
            *otherwise = after;
        }
    }
    new_blocks.push(header);
    let skipped: HashSet<(usize, usize)> = hoisted.iter().copied().collect();
    let checked: HashSet<usize> = proven.iter().map(|(block, _)| *block).collect();
    for b in body {
        let original = function.blocks[b.index].clone();
        let mut statements: Vec<Statement> = original
            .statements
            .iter()
            .enumerate()
            .filter(|(s, _)| !skipped.contains(&(b.index, *s)))
            .map(|(_, statement)| statement.clone())
            .collect();
        let retarget = |next: u32| {
            if next as usize == found.header {
                fast_header
            } else {
                copy_of[&(next as usize)]
            }
        };
        let site = failed.filter(|_| delayed.is_some_and(|site| site.block == b.index));
        let kind = match b.end {
            End::Next(next) => TerminatorKind::Goto(retarget(next)),
            End::Check { next, .. } if site.is_some() => {
                let TerminatorKind::Branch { condition, .. } = &original.terminator.kind else {
                    unreachable!("a check ends in a branch")
                };
                let failed = site.unwrap_or_default();
                statements.push(Statement {
                    kind: StatementKind::Assign(
                        Place::local(failed),
                        Rvalue::Binary(
                            BinOp::Or,
                            Operand::Copy(Place::local(failed)),
                            condition.clone(),
                        ),
                    ),
                    loc: original.terminator.loc,
                });
                TerminatorKind::Goto(retarget(next))
            }
            End::Check { next, .. } if checked.contains(&b.index) => {
                TerminatorKind::Goto(retarget(next))
            }
            End::Check { abort, next } => match &original.terminator.kind {
                TerminatorKind::Branch { condition, .. } => TerminatorKind::Branch {
                    condition: condition.clone(),
                    then: abort,
                    otherwise: retarget(next),
                },
                _ => unreachable!("a check ends in a branch"),
            },
        };
        new_blocks.push(Block {
            statements,
            terminator: Terminator {
                kind,
                loc: original.terminator.loc,
            },
            inlined_at: original.inlined_at,
        });
    }
    if let (Some(site), Some(failed)) = (delayed, failed) {
        // After the copy: its report when the check failed in any iteration.
        new_blocks.push(Block {
            statements: Vec::new(),
            terminator: Terminator {
                kind: TerminatorKind::Branch {
                    condition: Operand::Copy(Place::local(failed)),
                    then: site.abort,
                    otherwise: found.exit,
                },
                loc: header_loc,
            },
            inlined_at: header_inlined,
        });
    }
    function.blocks.extend(new_blocks);
    function.blocks[found.preheader].terminator.kind = TerminatorKind::Goto(base);
}

fn fresh(locals: &mut Vec<Local>, ty: IrType) -> u32 {
    locals.push(Local { ty, name: None });
    locals.len() as u32 - 1
}
