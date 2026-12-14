//! Drop elaboration (04 §11.02): lowering drops
//! every value its owner owned when the owner's statement, scope or
//! function ends; this pass decides, for each drop, what is still there.
//!
//! A move path is a local followed by field and variant projections, and
//! dereferences of boxes, whose type has a destructor somewhere. A forward
//! dataflow finds, before each
//! drop, which paths may be initialized and which may not be. A drop of a
//! path that is surely there stays; one of a path that surely isn't goes;
//! one of a path that is there on some paths only is guarded by a flag
//! the function keeps up to date. When part of a value was moved out, its
//! drop opens up: its remaining fields are dropped one by one, last
//! declared first, and a union's are dropped for the variant it holds; a
//! box whose value was moved out of in part drops the rest and is freed.

use std::collections::{BTreeMap, BTreeSet};

use crate::safety::DropState;

use crate::ir::{
    Block, Constant, Function, IntKind, IrType, Loc, Local, Module, Operand, Place, Projection,
    Root, Rvalue, Statement, StatementKind, Terminator, TerminatorKind, TypeDefKind,
};

/// One projection of a move path.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Field(u32),
    Variant(u32),
    /// The value a box owns (`.*` of a `box T`).
    Unbox,
}

/// A path's key: its local, then its projections.
type Key = (u32, Vec<Step>);

/// Rewrites `function`'s drops as the module's types need.
///
/// Returns each drop of a whole local in reachable code, with what the
/// dataflow found there, for the comparison with the ownership pass.
pub(super) fn elaborate(
    module: &Module,
    function: &mut Function,
) -> Result<Vec<(u32, DropState)>, String> {
    let mut found = Vec::new();
    let paths = Paths::collect(module, function);
    if paths.list.is_empty() {
        return Ok(found);
    }
    let entry = paths.dataflow(function);
    // First the flags the drops need, then the rewrite that keeps them.
    let mut flags = BTreeSet::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let mut state = entry[index].clone().unwrap_or_else(|| paths.unreachable());
        for statement in &block.statements {
            if let StatementKind::Drop(place) = &statement.kind {
                if let Some(path) = paths.find(place) {
                    paths.plan(path, &state, &mut flags)?;
                    if entry[index].is_some() && paths.list[path].1.is_empty() {
                        found.push((paths.list[path].0, paths.drop_state(path, &state)));
                    }
                }
            }
            paths.statement(&mut state, &statement.kind);
        }
    }
    let mut rewrite = Rewrite {
        paths: &paths,
        flags: BTreeMap::new(),
        locals: std::mem::take(&mut function.locals),
        blocks: Vec::new(),
        current: 0,
        statements: Vec::new(),
    };
    for path in &flags {
        rewrite.locals.push(Local {
            ty: IrType::Bool,
            name: None,
        });
        rewrite.flags.insert(*path, rewrite.locals.len() as u32 - 1);
    }
    let old = std::mem::take(&mut function.blocks);
    rewrite.blocks = old
        .iter()
        .map(|_| Block {
            statements: Vec::new(),
            terminator: Terminator {
                kind: TerminatorKind::Abort(crate::ir::AbortKind::Unreachable),
                loc: None,
            },
            inlined_at: None,
        })
        .collect();
    // A call's result is there from the start of the block it returns to.
    let mut prefix: BTreeMap<u32, Vec<Statement>> = BTreeMap::new();
    for block in &old {
        if let TerminatorKind::Call {
            destination: Some(destination),
            next: Some(next),
            ..
        } = &block.terminator.kind
        {
            let sets = rewrite.set_flags(destination, true, block.terminator.loc);
            prefix.entry(*next).or_default().extend(sets);
        }
    }
    for (index, block) in old.into_iter().enumerate() {
        rewrite.current = index;
        let start = entry[index].clone();
        let reachable = start.is_some();
        let mut state = start.unwrap_or_else(|| paths.unreachable());
        if index == 0 {
            let loc = function.loc;
            for (path, flag) in &rewrite.flags {
                rewrite.statements.push(Statement {
                    kind: StatementKind::Assign(
                        Place::local(*flag),
                        Rvalue::Use(Operand::Const(Constant::Bool(state.init[*path]))),
                    ),
                    loc,
                });
            }
        }
        rewrite
            .statements
            .extend(prefix.remove(&(index as u32)).unwrap_or_default());
        for statement in block.statements {
            match &statement.kind {
                StatementKind::Drop(place) => match paths.find(place) {
                    Some(path) => {
                        if reachable {
                            let plan = paths.plan(path, &state, &mut BTreeSet::new())?;
                            rewrite.emit(&plan, statement.loc);
                        }
                        let clears = rewrite.set_flags(place, false, statement.loc);
                        rewrite.statements.extend(clears);
                    }
                    None => rewrite.statements.push(statement.clone()),
                },
                // Buffer operations touch no move path.
                StatementKind::Resize { .. }
                | StatementKind::MoveSlots { .. }
                | StatementKind::TableResize { .. }
                | StatementKind::AtomicStore(..) => rewrite.statements.push(statement.clone()),
                // A box whose value was moved out: only its memory is left.
                StatementKind::Free(place) => {
                    rewrite.statements.push(statement.clone());
                    let clears = rewrite.set_flags(place, false, statement.loc);
                    rewrite.statements.extend(clears);
                }
                StatementKind::Assign(place, rvalue) => {
                    for moved in moves(rvalue) {
                        let clears = rewrite.set_flags(moved, false, statement.loc);
                        rewrite.statements.extend(clears);
                    }
                    let sets = rewrite.set_flags(place, true, statement.loc);
                    rewrite.statements.push(statement.clone());
                    rewrite.statements.extend(sets);
                }
            }
            paths.statement(&mut state, &statement.kind);
        }
        if let TerminatorKind::Call { args, .. } = &block.terminator.kind {
            for argument in args {
                if let Operand::Move(moved) = argument {
                    let clears = rewrite.set_flags(moved, false, block.terminator.loc);
                    rewrite.statements.extend(clears);
                }
            }
        }
        rewrite.finish(block.terminator);
    }
    function.blocks = rewrite.blocks;
    function.locals = rewrite.locals;
    Ok(found)
}

/// The places an rvalue moves out of.
fn moves(rvalue: &Rvalue) -> Vec<&Place> {
    let operands: Vec<&Operand> = match rvalue {
        Rvalue::Use(operand)
        | Rvalue::Unary(_, operand)
        | Rvalue::Cast(_, operand, _)
        | Rvalue::Length(operand)
        | Rvalue::Repeat(operand, _)
        | Rvalue::MakeDyn {
            pointer: operand, ..
        }
        | Rvalue::AtomicRmw(_, _, operand) => vec![operand],
        Rvalue::CompareExchange { expected, new, .. } => vec![expected, new],
        Rvalue::Binary(_, left, right)
        | Rvalue::Checked(_, left, right)
        | Rvalue::Compare(_, left, right) => vec![left, right],
        Rvalue::Aggregate(_, operands) => operands.iter().collect(),
        Rvalue::Ref { .. }
        | Rvalue::AtomicLoad(_)
        | Rvalue::Discriminant(_)
        | Rvalue::EmptyBuffer(..)
        | Rvalue::Reserve(..)
        | Rvalue::MakeSlice { .. }
        | Rvalue::Column { .. } => Vec::new(),
    };
    operands
        .into_iter()
        .filter_map(|operand| match operand {
            Operand::Move(place) => Some(place),
            _ => None,
        })
        .collect()
}

/// What may and may not be initialized, per path.
#[derive(Clone, PartialEq)]
struct State {
    init: Vec<bool>,
    uninit: Vec<bool>,
}

/// How to drop a path.
enum Plan {
    Nothing,
    Drop(Place),
    /// Frees a box whose value is already gone.
    Free(Place),
    /// Only when the path's flag is set.
    Guard(usize, Box<Plan>),
    Each(Vec<Plan>),
    /// A union's open drop: by the variant it holds, each variant with a
    /// plan its own; any other variant is dropped whole.
    Switch {
        place: Place,
        arms: Vec<(u32, Plan)>,
    },
}

struct Paths<'m> {
    module: &'m Module,
    params: u32,
    list: Vec<Key>,
    /// Each path's type, and the variant it views a union as.
    types: Vec<(IrType, Option<u32>)>,
    index: BTreeMap<Key, usize>,
    /// Each path's descendants, itself first.
    below: Vec<Vec<usize>>,
    children: Vec<Vec<usize>>,
}

impl<'m> Paths<'m> {
    fn collect(module: &'m Module, function: &Function) -> Self {
        let mut paths = Paths {
            module,
            params: function.params,
            list: Vec::new(),
            types: Vec::new(),
            index: BTreeMap::new(),
            below: Vec::new(),
            children: Vec::new(),
        };
        for (local, declared) in function.locals.iter().enumerate() {
            if module.needs_drop(&declared.ty) {
                paths.add((local as u32, Vec::new()), (declared.ty.clone(), None));
            }
        }
        let mut places: Vec<&Place> = Vec::new();
        for block in &function.blocks {
            for statement in &block.statements {
                match &statement.kind {
                    StatementKind::Assign(place, rvalue) => {
                        places.push(place);
                        places.extend(moves(rvalue));
                    }
                    StatementKind::Drop(place) | StatementKind::Free(place) => places.push(place),
                    StatementKind::Resize { .. }
                    | StatementKind::MoveSlots { .. }
                    | StatementKind::TableResize { .. }
                    | StatementKind::AtomicStore(..) => {}
                }
            }
            if let TerminatorKind::Call {
                args, destination, ..
            } = &block.terminator.kind
            {
                places.extend(destination);
                places.extend(args.iter().filter_map(|argument| match argument {
                    Operand::Move(place) => Some(place),
                    _ => None,
                }));
            }
        }
        for place in places {
            let Some((local, projections)) = key(place) else {
                continue;
            };
            if !paths.index.contains_key(&(local, Vec::new())) {
                continue;
            }
            let mut ty = (function.locals[local as usize].ty.clone(), None);
            for length in 1..=projections.len() {
                let Some(next) = step(module, &ty, projections[length - 1]) else {
                    break;
                };
                ty = next;
                if !needs(module, &ty) {
                    break;
                }
                paths.add((local, projections[..length].to_vec()), ty.clone());
            }
        }
        for (index, (local, projections)) in paths.list.iter().enumerate() {
            for (other, (other_local, other_projections)) in paths.list.iter().enumerate() {
                if other_local == local && other_projections.starts_with(projections) {
                    if other != index && other_projections.len() == projections.len() + 1 {
                        paths.children[index].push(other);
                    }
                    if other != index {
                        paths.below[index].push(other);
                    }
                }
            }
        }
        paths
    }

    fn add(&mut self, key: Key, ty: (IrType, Option<u32>)) {
        if self.index.contains_key(&key) {
            return;
        }
        self.index.insert(key.clone(), self.list.len());
        self.below.push(vec![self.list.len()]);
        self.children.push(Vec::new());
        self.list.push(key);
        self.types.push(ty);
    }

    fn find(&self, place: &Place) -> Option<usize> {
        self.index.get(&key(place)?).copied()
    }

    fn place(&self, path: usize) -> Place {
        let (local, projections) = &self.list[path];
        Place {
            root: Root::Local(*local),
            projections: projections
                .iter()
                .map(|step| match step {
                    Step::Field(index) => Projection::Field(*index),
                    Step::Variant(index) => Projection::Variant(*index),
                    Step::Unbox => Projection::Deref,
                })
                .collect(),
        }
    }

    /// The state at a block no path reaches: nothing is there.
    fn unreachable(&self) -> State {
        State {
            init: vec![false; self.list.len()],
            uninit: vec![true; self.list.len()],
        }
    }

    fn set(&self, state: &mut State, place: &Place, init: bool) {
        if let Some(path) = self.find(place) {
            for below in &self.below[path] {
                state.init[*below] = init;
                state.uninit[*below] = !init;
            }
        }
    }

    fn statement(&self, state: &mut State, kind: &StatementKind) {
        match kind {
            StatementKind::Assign(place, rvalue) => {
                for moved in moves(rvalue) {
                    self.set(state, moved, false);
                }
                self.set(state, place, true);
            }
            StatementKind::Drop(place) | StatementKind::Free(place) => {
                self.set(state, place, false)
            }
            StatementKind::Resize { .. }
            | StatementKind::MoveSlots { .. }
            | StatementKind::TableResize { .. }
            | StatementKind::AtomicStore(..) => {}
        }
    }

    fn terminator(&self, state: &mut State, kind: &TerminatorKind) {
        if let TerminatorKind::Call {
            args, destination, ..
        } = kind
        {
            for argument in args {
                if let Operand::Move(moved) = argument {
                    self.set(state, moved, false);
                }
            }
            if let Some(destination) = destination {
                self.set(state, destination, true);
            }
        }
    }

    /// The state at the start of each block a path reaches.
    fn dataflow(&self, function: &Function) -> Vec<Option<State>> {
        let mut entry: Vec<Option<State>> = vec![None; function.blocks.len()];
        let mut start = self.unreachable();
        for (path, (local, _)) in self.list.iter().enumerate() {
            if *local < self.params {
                start.init[path] = true;
                start.uninit[path] = false;
            }
        }
        entry[0] = Some(start);
        let mut work = vec![0usize];
        while let Some(index) = work.pop() {
            let mut state = entry[index].clone().expect("queued blocks have a state");
            let block = &function.blocks[index];
            for statement in &block.statements {
                self.statement(&mut state, &statement.kind);
            }
            self.terminator(&mut state, &block.terminator.kind);
            for next in successors(&block.terminator.kind) {
                let next = next as usize;
                let merged = match &entry[next] {
                    None => state.clone(),
                    Some(old) => State {
                        init: old
                            .init
                            .iter()
                            .zip(&state.init)
                            .map(|(a, b)| *a || *b)
                            .collect(),
                        uninit: old
                            .uninit
                            .iter()
                            .zip(&state.uninit)
                            .map(|(a, b)| *a || *b)
                            .collect(),
                    },
                };
                if entry[next].as_ref() != Some(&merged) {
                    entry[next] = Some(merged);
                    work.push(next);
                }
            }
        }
        entry
    }

    /// What `state` says of `path`, in the ownership pass's terms.
    fn drop_state(&self, path: usize, state: &State) -> DropState {
        if !state.init[path] || state.uninit[path] {
            DropState::Moved
        } else if self.below[path][1..]
            .iter()
            .any(|below| state.uninit[*below])
        {
            DropState::Partial
        } else {
            DropState::Whole
        }
    }

    /// How to drop `path` in `state`; the paths whose flags it reads go
    /// into `flags`.
    fn plan(
        &self,
        path: usize,
        state: &State,
        flags: &mut BTreeSet<usize>,
    ) -> Result<Plan, String> {
        if !state.init[path] {
            return Ok(Plan::Nothing);
        }
        let partial = self.below[path][1..]
            .iter()
            .any(|below| state.uninit[*below]);
        let inner = if partial || self.types[path].1.is_some() {
            self.open(path, state, flags)?
        } else {
            Plan::Drop(self.place(path))
        };
        if state.uninit[path] {
            flags.insert(path);
            return Ok(Plan::Guard(path, Box::new(inner)));
        }
        Ok(inner)
    }

    /// Drops what is left of `path`, part by part.
    fn open(
        &self,
        path: usize,
        state: &State,
        flags: &mut BTreeSet<usize>,
    ) -> Result<Plan, String> {
        let (ty, variant) = &self.types[path];
        if let IrType::Box(target) | IrType::ArenaBox(target) = ty {
            let mut place = self.place(path);
            place.projections.push(Projection::Deref);
            let value = match self.find(&place) {
                Some(child) => self.plan(child, state, flags)?,
                None if self.module.needs_drop(target) => Plan::Drop(place),
                None => Plan::Nothing,
            };
            // A box in an arena leaves its memory to the arena.
            if let IrType::ArenaBox(_) = ty {
                return Ok(value);
            }
            return Ok(Plan::Each(vec![value, Plan::Free(self.place(path))]));
        }
        if let (IrType::Named(index), None) = (ty, variant) {
            let def = &self.module.types[*index as usize];
            if def.drop.is_some() {
                return Err(format!(
                    "a value of `{}`, which has a destructor, that is partly moved",
                    def.name
                ));
            }
            if let TypeDefKind::Union(_) = def.kind {
                let mut arms = Vec::new();
                for child in &self.children[path] {
                    if let (_, Some(variant)) = &self.types[*child] {
                        arms.push((*variant, self.plan(*child, state, flags)?));
                    }
                }
                return Ok(Plan::Switch {
                    place: self.place(path),
                    arms,
                });
            }
        }
        let mut parts = Vec::new();
        for (field, field_ty) in fields(self.module, ty, *variant).iter().enumerate().rev() {
            let mut place = self.place(path);
            place.projections.push(Projection::Field(field as u32));
            match self.find(&place) {
                Some(child) => parts.push(self.plan(child, state, flags)?),
                None if self.module.needs_drop(field_ty) => parts.push(Plan::Drop(place)),
                None => {}
            }
        }
        Ok(Plan::Each(parts))
    }
}

/// A place's key, if it is a local seen through fields, variants and
/// dereferences (only a box's becomes a path: `step` checks the type).
fn key(place: &Place) -> Option<Key> {
    let Root::Local(local) = place.root else {
        return None;
    };
    let mut projections = Vec::new();
    for projection in &place.projections {
        projections.push(match projection {
            Projection::Field(index) => Step::Field(*index),
            Projection::Variant(index) => Step::Variant(*index),
            Projection::Deref => Step::Unbox,
            Projection::Index(_) => return None,
        });
    }
    Some((local, projections))
}

/// The fields of a record or tuple, or of a union's variant.
fn fields(module: &Module, ty: &IrType, variant: Option<u32>) -> Vec<IrType> {
    match (ty, variant) {
        (IrType::Tuple(elements), None) => elements.clone(),
        (IrType::Named(index), variant) => match (&module.types[*index as usize].kind, variant) {
            (TypeDefKind::Record(fields), None) => fields.iter().map(|f| f.ty.clone()).collect(),
            (TypeDefKind::Union(variants), Some(variant)) => variants[variant as usize]
                .fields
                .iter()
                .map(|f| f.ty.clone())
                .collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// A path's type one projection further.
fn step(
    module: &Module,
    (ty, variant): &(IrType, Option<u32>),
    step: Step,
) -> Option<(IrType, Option<u32>)> {
    let index = match step {
        Step::Unbox => {
            return match (ty, variant) {
                (IrType::Box(target) | IrType::ArenaBox(target), None) => {
                    Some(((**target).clone(), None))
                }
                _ => None,
            };
        }
        Step::Field(index) => index,
        Step::Variant(index) => index,
    };
    if let Step::Variant(_) = step {
        return match (ty, variant) {
            (IrType::Named(named), None)
                if matches!(module.types[*named as usize].kind, TypeDefKind::Union(_)) =>
            {
                Some((ty.clone(), Some(index)))
            }
            _ => None,
        };
    }
    fields(module, ty, *variant)
        .get(index as usize)
        .map(|field| (field.clone(), None))
}

fn needs(module: &Module, (ty, variant): &(IrType, Option<u32>)) -> bool {
    match variant {
        None => module.needs_drop(ty),
        Some(_) => fields(module, ty, *variant)
            .iter()
            .any(|field| module.needs_drop(field)),
    }
}

fn successors(kind: &TerminatorKind) -> Vec<u32> {
    match kind {
        TerminatorKind::Goto(target) => vec![*target],
        TerminatorKind::Branch {
            then, otherwise, ..
        } => vec![*then, *otherwise],
        TerminatorKind::Switch { cases, default, .. } => cases
            .iter()
            .map(|(_, target)| *target)
            .chain([*default])
            .collect(),
        TerminatorKind::Call { next, .. } => next.iter().copied().collect(),
        TerminatorKind::Return(_) | TerminatorKind::Abort(_) => Vec::new(),
    }
}

/// The function's blocks as they are rebuilt.
struct Rewrite<'p, 'm> {
    paths: &'p Paths<'m>,
    /// Each flagged path's flag local.
    flags: BTreeMap<usize, u32>,
    locals: Vec<Local>,
    blocks: Vec<Block>,
    current: usize,
    statements: Vec<Statement>,
}

impl Rewrite<'_, '_> {
    /// Sets the flags of `place` and of the paths below it.
    fn set_flags(&self, place: &Place, value: bool, loc: Option<Loc>) -> Vec<Statement> {
        let Some(path) = self.paths.find(place) else {
            return Vec::new();
        };
        self.paths.below[path]
            .iter()
            .filter_map(|below| self.flags.get(below))
            .map(|flag| Statement {
                kind: StatementKind::Assign(
                    Place::local(*flag),
                    Rvalue::Use(Operand::Const(Constant::Bool(value))),
                ),
                loc,
            })
            .collect()
    }

    fn new_block(&mut self) -> u32 {
        self.blocks.push(Block {
            statements: Vec::new(),
            terminator: Terminator {
                kind: TerminatorKind::Abort(crate::ir::AbortKind::Unreachable),
                loc: None,
            },
            inlined_at: None,
        });
        self.blocks.len() as u32 - 1
    }

    /// Ends the current block with `terminator`.
    fn finish(&mut self, terminator: Terminator) {
        self.blocks[self.current] = Block {
            statements: std::mem::take(&mut self.statements),
            terminator,
            inlined_at: None,
        };
    }

    fn end(&mut self, kind: TerminatorKind, loc: Option<Loc>, next: u32) {
        self.finish(Terminator { kind, loc });
        self.current = next as usize;
    }

    fn emit(&mut self, plan: &Plan, loc: Option<Loc>) {
        match plan {
            Plan::Nothing => {}
            Plan::Drop(place) => self.statements.push(Statement {
                kind: StatementKind::Drop(place.clone()),
                loc,
            }),
            Plan::Free(place) => self.statements.push(Statement {
                kind: StatementKind::Free(place.clone()),
                loc,
            }),
            Plan::Each(parts) => {
                for part in parts {
                    self.emit(part, loc);
                }
            }
            Plan::Guard(path, inner) => {
                let then = self.new_block();
                let next = self.new_block();
                let flag = self.flags[path];
                self.end(
                    TerminatorKind::Branch {
                        condition: Operand::Copy(Place::local(flag)),
                        then,
                        otherwise: next,
                    },
                    loc,
                    then,
                );
                self.emit(inner, loc);
                self.end(TerminatorKind::Goto(next), loc, next);
            }
            Plan::Switch { place, arms } => {
                self.locals.push(Local {
                    ty: IrType::Int(IntKind::U32),
                    name: None,
                });
                let held = self.locals.len() as u32 - 1;
                self.statements.push(Statement {
                    kind: StatementKind::Assign(
                        Place::local(held),
                        Rvalue::Discriminant(place.clone()),
                    ),
                    loc,
                });
                let join = self.new_block();
                let rest = self.new_block();
                let mut cases = Vec::new();
                let mut blocks = Vec::new();
                for (variant, _) in arms {
                    let block = self.new_block();
                    cases.push((*variant as i128, block));
                    blocks.push(block);
                }
                self.end(
                    TerminatorKind::Switch {
                        value: Operand::Copy(Place::local(held)),
                        cases,
                        default: rest,
                    },
                    loc,
                    rest,
                );
                self.statements.push(Statement {
                    kind: StatementKind::Drop(place.clone()),
                    loc,
                });
                self.end(TerminatorKind::Goto(join), loc, join);
                for ((_, arm), block) in arms.iter().zip(blocks) {
                    self.current = block as usize;
                    self.emit(arm, loc);
                    self.end(TerminatorKind::Goto(join), loc, join);
                }
                self.current = join as usize;
            }
        }
    }
}
