//! `elide`: allocation elimination (02 §06.03). A box in `Global` that
//! never leaves the function that made it becomes a local of its value's
//! type.
//!
//! A box's *web* is the box locals linked by moves (`_2 = move _1`). The
//! box stays in the function when every local of its web is assigned only
//! by its one `box(v)` statement or by a move from the web, and is used
//! only through `.*` (read, written or borrowed), moved within the web,
//! dropped or freed. A borrow of the value is allowed: the checker ends
//! every borrow before the box is dropped. Anything else leaves: returned,
//! passed to a call, put into another value, made a `dyn` value, stored
//! elsewhere, or a parameter.
//!
//! A box that stays is still kept when it is made in a loop, its value is
//! unsized, the function's replaced values would pass [`FRAME_LIMIT`]
//! bytes, or the function may call itself (through direct calls, an
//! indirect or `dyn` call to a function whose address is taken, or a
//! `drop` that runs a destructor): so the frame stays bounded and running
//! out of memory never becomes a stack overflow.

use super::{successors, Remark};
use crate::ir::{
    Callee, Constant, Function, IrType, Module, Operand, Place, Projection, Root, Rvalue,
    StatementKind, TerminatorKind,
};
use std::collections::{HashMap, HashSet};

/// The most bytes of boxed values one function's frame takes in.
pub(super) const FRAME_LIMIT: u64 = 4096;

/// What happens to one `box` statement.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BoxFate {
    pub block: usize,
    pub statement: usize,
    /// The box locals of its web, in order.
    pub web: Vec<u32>,
    /// The value's type.
    pub value: IrType,
    /// Why it stays an allocation; `None` when it becomes a local.
    pub kept: Option<String>,
}

/// The functions that may call themselves, directly or through others.
/// An indirect or `dyn` call may reach any function whose address is
/// taken (a function value or a vtable slot), and a `drop` any destructor.
///
/// The call graph has a node for each function, then one that calls every
/// function whose address is taken and one that calls every destructor. A
/// function calls itself when it is on a cycle: in a group of nodes that
/// all reach each other, or a callee of its own.
pub(super) fn may_recurse(module: &Module) -> HashSet<String> {
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    for function in &module.functions {
        let next = numbers.len();
        numbers.entry(function.symbol.as_str()).or_insert(next);
    }
    let taken = numbers.len();
    let destructors = taken + 1;
    let mut calls: Vec<Vec<usize>> = vec![Vec::new(); taken + 2];
    let push = |callees: &mut Vec<usize>, symbol: &str| {
        if let Some(&number) = numbers.get(symbol) {
            callees.push(number);
        }
    };
    for vtable in &module.vtables {
        for method in &vtable.methods {
            push(&mut calls[taken], method);
        }
        if let Some(drop) = &vtable.drop {
            push(&mut calls[destructors], drop);
        }
    }
    for ty in &module.types {
        if let Some(drop) = &ty.drop {
            push(&mut calls[destructors], drop);
        }
    }
    for global in &module.globals {
        if let Some(Constant::Function(symbol)) = &global.init {
            push(&mut calls[taken], symbol);
        }
    }
    for function in &module.functions {
        let number = numbers[function.symbol.as_str()];
        let mut body = function.clone();
        super::each_operand(&mut body, &mut |operand| {
            if let Operand::Const(Constant::Function(symbol)) = operand {
                push(&mut calls[taken], symbol);
            }
        });
        let mut indirect = false;
        let mut drops = false;
        for block in &function.blocks {
            drops |= block
                .statements
                .iter()
                .any(|statement| matches!(statement.kind, StatementKind::Drop(_)));
            if let TerminatorKind::Call { callee, .. } = &block.terminator.kind {
                match callee {
                    Callee::Direct(symbol) => push(&mut calls[number], symbol),
                    Callee::Indirect(_) | Callee::Dynamic(_) => indirect = true,
                }
            }
        }
        if indirect {
            calls[number].push(taken);
        }
        if drops {
            calls[number].push(destructors);
        }
    }
    let cyclic = on_cycles(&calls);
    module
        .functions
        .iter()
        .filter(|function| cyclic[numbers[function.symbol.as_str()]])
        .map(|function| function.symbol.clone())
        .collect()
}

/// Whether each node is on a cycle: a callee of its own, or in a group of
/// two or more nodes that all reach each other.
fn on_cycles(edges: &[Vec<usize>]) -> Vec<bool> {
    let count = edges.len();
    let mut ended = Vec::with_capacity(count);
    let mut seen = vec![false; count];
    for start in 0..count {
        walk_from(edges, start, &mut seen, &mut ended);
    }
    let mut back = vec![Vec::new(); count];
    let mut cyclic = vec![false; count];
    for (node, nexts) in edges.iter().enumerate() {
        for &next in nexts {
            back[next].push(node);
            if next == node {
                cyclic[node] = true;
            }
        }
    }
    let mut grouped = vec![false; count];
    for &start in ended.iter().rev() {
        let mut group = Vec::new();
        walk_from(&back, start, &mut grouped, &mut group);
        if group.len() > 1 {
            for member in group {
                cyclic[member] = true;
            }
        }
    }
    cyclic
}

/// Adds to `ended` the nodes reached from `start` and not `seen`, each
/// after the nodes its walk reached.
fn walk_from(edges: &[Vec<usize>], start: usize, seen: &mut [bool], ended: &mut Vec<usize>) {
    if seen[start] {
        return;
    }
    seen[start] = true;
    let mut path = vec![(start, 0usize)];
    while let Some(&mut (node, ref mut edge)) = path.last_mut() {
        if let Some(&next) = edges[node].get(*edge) {
            *edge += 1;
            if !seen[next] {
                seen[next] = true;
                path.push((next, 0));
            }
        } else {
            path.pop();
            ended.push(node);
        }
    }
}

pub(super) fn box_fates(module: &Module, function: &Function, recursive: bool) -> Vec<BoxFate> {
    let boxes: HashMap<u32, IrType> = function
        .locals
        .iter()
        .enumerate()
        .filter_map(|(index, local)| match &local.ty {
            IrType::Box(value) => Some((index as u32, (**value).clone())),
            _ => None,
        })
        .collect();
    if boxes.is_empty() {
        return Vec::new();
    }
    let mut uses = Uses {
        boxes: &boxes,
        parent: HashMap::new(),
        leaves: HashMap::new(),
        made: Vec::new(),
    };
    for local in boxes.keys() {
        if *local < function.params {
            uses.leave(*local, "it comes from a parameter");
        }
    }
    for (block_index, block) in function.blocks.iter().enumerate() {
        for (statement_index, statement) in block.statements.iter().enumerate() {
            uses.statement(&statement.kind, block_index, statement_index);
        }
        uses.terminator(&block.terminator.kind);
    }
    let on_cycle = blocks_on_cycles(function);
    let mut made_per_web: HashMap<u32, usize> = HashMap::new();
    for (_, _, local) in uses.made.clone() {
        *made_per_web.entry(uses.find(local)).or_default() += 1;
    }
    let mut webs: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut locals: Vec<u32> = boxes.keys().copied().collect();
    locals.sort_unstable();
    for local in locals {
        let root = uses.find(local);
        webs.entry(root).or_default().push(local);
    }
    let mut frame = 0u64;
    let made = uses.made.clone();
    made.into_iter()
        .map(|(block, statement, local)| {
            let root = uses.find(local);
            let web = webs[&root].clone();
            let value = boxes[&local].clone();
            let leaves = web
                .iter()
                .find_map(|member| uses.leaves.get(member).cloned());
            let kept = if let Some(why) = leaves {
                Some(why)
            } else if made_per_web[&root] > 1 {
                Some("its locals hold more than one box".to_owned())
            } else if web.iter().any(|member| boxes[member] != value) {
                Some("its locals hold boxes of different types".to_owned())
            } else if on_cycle[block] {
                Some("it is made in a loop".to_owned())
            } else if matches!(value, IrType::Dyn(_) | IrType::Str | IrType::Slice(_)) {
                Some("its value is unsized".to_owned())
            } else if recursive {
                Some("the function may call itself".to_owned())
            } else {
                match crate::ir::layout::layout(module, &value) {
                    Err(error) => Some(format!("its value has no layout: {error}")),
                    Ok(layout) if frame + layout.size > FRAME_LIMIT => Some(format!(
                        "the frame would take in more than {FRAME_LIMIT} bytes of boxed values"
                    )),
                    Ok(layout) => {
                        frame += layout.size;
                        None
                    }
                }
            };
            BoxFate {
                block,
                statement,
                web,
                value,
                kept,
            }
        })
        .collect()
}

/// The remarks of `fates` in `function`.
pub(super) fn remarks(
    module: &Module,
    function: &Function,
    fates: &[BoxFate],
    remarks: &mut Vec<Remark>,
) {
    for fate in fates {
        let loc = function.blocks[fate.block].statements[fate.statement].loc;
        let value = crate::ir::type_text(module, &fate.value);
        remarks.push(Remark {
            pass: "elide",
            applied: fate.kept.is_none(),
            function: function.symbol.clone(),
            message: match &fate.kept {
                None => format!("a box of `{value}` became a local: it never leaves the function"),
                Some(why) => format!("a box of `{value}` stays an allocation: {why}"),
            },
            loc,
            proven_checks: Vec::new(),
        });
    }
}

/// Which blocks are on a cycle of the control-flow graph.
fn blocks_on_cycles(function: &Function) -> Vec<bool> {
    let count = function.blocks.len();
    (0..count)
        .map(|start| {
            let mut seen = vec![false; count];
            let mut stack = successors(&function.blocks[start].terminator.kind);
            while let Some(next) = stack.pop() {
                if next as usize == start {
                    return true;
                }
                if !std::mem::replace(&mut seen[next as usize], true) {
                    stack.extend(successors(&function.blocks[next as usize].terminator.kind));
                }
            }
            false
        })
        .collect()
}

/// How a function uses its box locals.
struct Uses<'a> {
    boxes: &'a HashMap<u32, IrType>,
    /// Union-find over box locals linked by moves.
    parent: HashMap<u32, u32>,
    /// Why a local leaves the function, the first reason seen.
    leaves: HashMap<u32, String>,
    /// Each `box` statement: block, statement, the local it assigns.
    made: Vec<(usize, usize, u32)>,
}

impl Uses<'_> {
    fn find(&mut self, local: u32) -> u32 {
        let parent = *self.parent.get(&local).unwrap_or(&local);
        if parent == local {
            return local;
        }
        let root = self.find(parent);
        self.parent.insert(local, root);
        root
    }

    fn link(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent.insert(a, b);
        }
    }

    fn leave(&mut self, local: u32, why: &str) {
        self.leaves.entry(local).or_insert_with(|| why.to_owned());
    }

    /// The box local a place is, whole: `_1`, not `_1.*`.
    fn whole(&self, place: &Place) -> Option<u32> {
        match (&place.root, place.projections.is_empty()) {
            (Root::Local(local), true) if self.boxes.contains_key(local) => Some(*local),
            _ => None,
        }
    }

    /// A place used for its value or address: a box may appear only under
    /// `.*`.
    fn place(&mut self, place: &Place, why: &str) {
        if let Root::Local(local) = place.root {
            if self.boxes.contains_key(&local)
                && place.projections.first() != Some(&Projection::Deref)
            {
                self.leave(local, why);
            }
        }
    }

    fn operand(&mut self, operand: &Operand, why: &str) {
        if let Operand::Copy(place) | Operand::Move(place) = operand {
            self.place(place, why);
        }
    }

    fn statement(&mut self, kind: &StatementKind, block: usize, statement: usize) {
        match kind {
            StatementKind::Assign(destination, rvalue) => {
                if let Some(local) = self.whole(destination) {
                    match rvalue {
                        Rvalue::Aggregate(crate::ir::AggregateKind::Box, operands)
                            if operands.len() == 1 =>
                        {
                            self.made.push((block, statement, local));
                            self.operand(&operands[0], "it is put into another value");
                            return;
                        }
                        Rvalue::Use(Operand::Move(source) | Operand::Copy(source)) => {
                            if let Some(source) = self.whole(source) {
                                self.link(local, source);
                                return;
                            }
                        }
                        _ => {}
                    }
                    self.leave(local, "it is made elsewhere");
                } else {
                    self.place(destination, "it is stored elsewhere");
                }
                self.rvalue(rvalue);
            }
            StatementKind::Drop(place) | StatementKind::Free(place) => {
                if self.whole(place).is_none() {
                    self.place(place, "it is stored elsewhere");
                }
            }
            StatementKind::Resize {
                buffer,
                old,
                new,
                ok,
            } => {
                self.place(buffer, "it is stored elsewhere");
                self.operand(old, "it is stored elsewhere");
                self.operand(new, "it is stored elsewhere");
                if let Some(ok) = ok {
                    self.place(ok, "it is stored elsewhere");
                }
            }
            StatementKind::AtomicStore(place, value) => {
                self.place(place, "it is stored elsewhere");
                self.operand(value, "it is stored elsewhere");
            }
            StatementKind::MoveSlots { from, to, count } => {
                self.place(from, "it is stored elsewhere");
                self.place(to, "it is stored elsewhere");
                self.operand(count, "it is stored elsewhere");
            }
            StatementKind::TableResize {
                columns,
                count,
                old,
                new,
                ok,
                ..
            } => {
                self.place(columns, "it is stored elsewhere");
                self.operand(count, "it is stored elsewhere");
                self.operand(old, "it is stored elsewhere");
                self.operand(new, "it is stored elsewhere");
                if let Some(ok) = ok {
                    self.place(ok, "it is stored elsewhere");
                }
            }
        }
    }

    fn rvalue(&mut self, rvalue: &Rvalue) {
        let why = match rvalue {
            Rvalue::Aggregate(..) => "it is put into another value",
            Rvalue::MakeDyn { .. } => "it is made a `dyn` value",
            Rvalue::Ref { .. } => "the box itself is borrowed",
            _ => "it is stored elsewhere",
        };
        match rvalue {
            Rvalue::Ref { place, .. }
            | Rvalue::Discriminant(place)
            | Rvalue::AtomicLoad(place)
            | Rvalue::AtomicRmw(_, place, _)
            | Rvalue::CompareExchange { place, .. } => self.place(place, why),
            Rvalue::MakeSlice { start, length, .. } => {
                self.place(start, why);
                self.operand(length, why);
            }
            _ => {}
        }
        let mut operands = Vec::new();
        let mut rvalue = rvalue.clone();
        super::rvalue_operands(&mut rvalue, &mut |operand| operands.push(operand.clone()));
        for operand in &operands {
            self.operand(operand, why);
        }
    }

    fn terminator(&mut self, kind: &TerminatorKind) {
        match kind {
            TerminatorKind::Call {
                callee,
                args,
                destination,
                ..
            } => {
                if let Callee::Indirect(pointer) = callee {
                    self.operand(pointer, "it is passed to a call");
                }
                for arg in args {
                    self.operand(arg, "it is passed to a call");
                }
                if let Some(destination) = destination {
                    match self.whole(destination) {
                        Some(local) => self.leave(local, "it is made elsewhere"),
                        None => self.place(destination, "it is stored elsewhere"),
                    }
                }
            }
            TerminatorKind::Return(value) => self.operand(value, "it is returned"),
            other => {
                let mut other = other.clone();
                let mut operands = Vec::new();
                super::terminator_operands(&mut other, &mut |operand| {
                    operands.push(operand.clone())
                });
                for operand in &operands {
                    self.operand(operand, "it is stored elsewhere");
                }
            }
        }
    }
}

/// Runs `elide` over the module: each box that stays becomes a local.
pub(super) fn elide(module: &mut Module, found: &mut Vec<Remark>) {
    let recursive = may_recurse(module);
    for index in 0..module.functions.len() {
        let function = &module.functions[index];
        let fates = box_fates(module, function, recursive.contains(&function.symbol));
        remarks(module, function, &fates, found);
        let function = &mut module.functions[index];
        let mut gone = HashSet::new();
        for fate in fates.iter().filter(|fate| fate.kept.is_none()) {
            to_local(function, fate, &mut gone);
        }
        for (block_index, block) in function.blocks.iter_mut().enumerate() {
            let mut statement_index = 0;
            block.statements.retain(|_| {
                let keep = !gone.contains(&(block_index, statement_index));
                statement_index += 1;
                keep
            });
        }
    }
}

/// Replaces the web of `fate` by one new local of the value's type:
/// `box(v)` becomes `v`, `.*` the local, `drop` drops it; moves within the
/// web and `free` go (their places are added to `gone`).
fn to_local(function: &mut Function, fate: &BoxFate, gone: &mut HashSet<(usize, usize)>) {
    let web: HashSet<u32> = fate.web.iter().copied().collect();
    let local = function.locals.len() as u32;
    let name = fate
        .web
        .iter()
        .find_map(|member| function.locals[*member as usize].name.clone());
    function.locals.push(crate::ir::Local {
        ty: fate.value.clone(),
        name,
    });
    let in_web = |place: &Place| match (&place.root, place.projections.is_empty()) {
        (Root::Local(member), true) => web.contains(member),
        _ => false,
    };
    for (block_index, block) in function.blocks.iter_mut().enumerate() {
        for (statement_index, statement) in block.statements.iter_mut().enumerate() {
            let here = (block_index, statement_index);
            match &mut statement.kind {
                StatementKind::Assign(destination, rvalue) if in_web(destination) => {
                    if here == (fate.block, fate.statement) {
                        let Rvalue::Aggregate(_, operands) = rvalue else {
                            continue;
                        };
                        let value = operands.remove(0);
                        statement.kind =
                            StatementKind::Assign(Place::local(local), Rvalue::Use(value));
                    } else {
                        gone.insert(here);
                    }
                }
                StatementKind::Free(place) if in_web(place) => {
                    gone.insert(here);
                }
                StatementKind::Drop(place) if in_web(place) => *place = Place::local(local),
                _ => {}
            }
        }
    }
    super::each_place(function, &mut |place| {
        if let Root::Local(member) = place.root {
            if web.contains(&member) && place.projections.first() == Some(&Projection::Deref) {
                place.root = Root::Local(local);
                place.projections.remove(0);
            }
        }
    });
}
