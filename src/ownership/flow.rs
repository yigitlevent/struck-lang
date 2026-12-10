//! The dataflow pass over a function's control-flow graph.
//!
//! Liveness runs first, backward, over the locals: a loan is live at a point
//! while a reference that holds it is used later. Then one forward pass
//! runs to a fixpoint over the moved places and the issued loans, joining
//! states where control flow meets. A last pass visits each reachable block
//! once from its fixpoint state and reports diagnostics and safety facts.

use super::cfg::{BodyId, Graph, LoanId, Op};
use super::*;
use std::collections::{BTreeSet, VecDeque};

/// The dataflow state at one program point.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct State {
    /// Places that may be moved, each with the first move found.
    moved: BTreeMap<Place, SourceRange>,
    /// Issued loans that may still be in effect, each with whether it is
    /// active (a two-phase loan is inactive until its call).
    loans: BTreeMap<LoanId, bool>,
    /// Loans refused for a conflict. An access through a reference that
    /// holds one is not reported again.
    refused: BTreeSet<LoanId>,
}

impl State {
    /// Joins `other` into `self`; returns whether `self` changed.
    fn join(&mut self, other: &State) -> bool {
        let before = self.clone();
        for (place, range) in &other.moved {
            self.moved
                .entry(place.clone())
                .or_insert_with(|| range.clone());
        }
        for (loan, active) in &other.loans {
            let entry = self.loans.entry(*loan).or_insert(*active);
            *entry = *entry && *active;
        }
        self.refused.extend(other.refused.iter().copied());
        *self != before
    }
}

/// The locals live before and after one op.
#[derive(Clone, Default)]
struct Live {
    before: BTreeSet<NodeKey>,
    after: BTreeSet<NodeKey>,
}

/// The locals live around each op: `[block][op]`.
fn liveness(graph: &Graph, body: BodyId) -> Vec<Vec<Live>> {
    let blocks = &graph.bodies[body].blocks;
    let mut live_in = vec![BTreeSet::new(); blocks.len()];
    let mut points_of = vec![Vec::new(); blocks.len()];
    loop {
        let mut changed = false;
        for (index, block) in blocks.iter().enumerate().rev() {
            let mut live = BTreeSet::new();
            for successor in block.next.successors() {
                live.extend(live_in[*successor].iter().copied());
            }
            let mut points = vec![Live::default(); block.ops.len()];
            for (point, op) in block.ops.iter().enumerate().rev() {
                points[point].after = live.clone();
                if let Some(local) = op.defines() {
                    live.remove(&local);
                }
                op.uses(&graph.loans, &mut live);
                points[point].before = live.clone();
            }
            if live != live_in[index] {
                live_in[index] = live;
                changed = true;
            }
            points_of[index] = points;
        }
        if !changed {
            return points_of;
        }
    }
}

pub(crate) struct Analyzer<'c, 'a> {
    context: &'c Context<'a>,
    graph: &'c Graph,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) facts: Vec<SafetyFact>,
    /// The values this function drops, where: the effect analysis adds
    /// the destructors they run (03 §09.03).
    pub(crate) dropped: Vec<(Dropped, SourceRange)>,
    /// Each named local where a scope end or an assignment drops it,
    /// with what the moved set says of it there. Only the comparison
    /// with drop elaboration reads it.
    pub(crate) local_drops: Vec<LocalDrop>,
    /// Loans whose reference has a last use, which ends them there.
    last_used: BTreeSet<LoanId>,
    /// `end_borrow` facts at the end of a scope, for loans held by a
    /// reference: kept only for a loan with no last use.
    scope_ends: Vec<(LoanId, SafetyFact)>,
}

/// A named local at one of its drops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalDrop {
    pub(crate) name: String,
    /// Where the local is declared: `(path, start_byte)`.
    pub(crate) declared_at: (String, u32),
    pub(crate) state: crate::safety::DropState,
}

/// A value dropped whole, or, for a partially moved record, only its own
/// destructor: its fields that are still there are listed on their own.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dropped {
    Value(Type),
    Destructor(SymbolKey),
}

/// Where an op runs: the locals live there (before the op) and after it,
/// the loans a lambda inherited (live throughout its body), and whether to
/// report.
struct Point<'p> {
    live: &'p BTreeSet<NodeKey>,
    after: &'p BTreeSet<NodeKey>,
    pinned: &'p BTreeSet<LoanId>,
    report: bool,
}

impl<'c, 'a> Analyzer<'c, 'a> {
    pub(crate) fn new(context: &'c Context<'a>, graph: &'c Graph) -> Self {
        Self {
            context,
            graph,
            diagnostics: Vec::new(),
            facts: Vec::new(),
            dropped: Vec::new(),
            local_drops: Vec::new(),
            last_used: BTreeSet::new(),
            scope_ends: Vec::new(),
        }
    }

    pub(crate) fn run_function(&mut self) {
        self.run(0, State::default(), &BTreeSet::new());
        for (loan, fact) in std::mem::take(&mut self.scope_ends) {
            if !self.last_used.contains(&loan) {
                self.facts.push(fact);
            }
        }
    }

    fn run(&mut self, body: BodyId, entry: State, pinned: &BTreeSet<LoanId>) {
        let graph = self.graph;
        let blocks = &graph.bodies[body].blocks;
        let live = liveness(graph, body);
        // A lambda's body ends none of the loans it starts with: they are
        // the enclosing function's, ended there.
        let outer: BTreeSet<LoanId> = entry.loans.keys().copied().collect();
        let mut states: Vec<Option<State>> = vec![None; blocks.len()];
        states[0] = Some(entry);
        let mut queue = VecDeque::from([0]);
        while let Some(index) = queue.pop_front() {
            let mut state = states[index].clone().unwrap_or_default();
            for (op, live) in blocks[index].ops.iter().zip(&live[index]) {
                let point = Point {
                    live: &live.before,
                    after: &live.after,
                    pinned,
                    report: false,
                };
                self.step(op, &mut state, &point);
            }
            for successor in blocks[index].next.successors() {
                let changed = match &mut states[*successor] {
                    Some(existing) => existing.join(&state),
                    slot @ None => {
                        *slot = Some(state.clone());
                        true
                    }
                };
                if changed && !queue.contains(successor) {
                    queue.push_back(*successor);
                }
            }
        }
        // Report once per reachable block, from its fixpoint state.
        for (index, block) in blocks.iter().enumerate() {
            let Some(mut state) = states[index].clone() else {
                continue;
            };
            for (op, live) in block.ops.iter().zip(&live[index]) {
                let point = Point {
                    live: &live.before,
                    after: &live.after,
                    pinned,
                    report: true,
                };
                self.step(op, &mut state, &point);
                self.end_at_last_use(op, &state, &point, &outer);
            }
        }
    }

    /// An `end_borrow` fact for each loan whose references `op` uses for
    /// the last time: none of them is live after it, on any path. A loan
    /// held through a loop that outlives the loop has no such use, and a
    /// lambda's body ends none of its enclosing function's loans.
    fn end_at_last_use(&mut self, op: &Op, state: &State, point: &Point, outer: &BTreeSet<LoanId>) {
        let Some(range) = op.use_range(&self.graph.loans) else {
            return;
        };
        for loan in state.loans.keys() {
            let data = &self.graph.loans[*loan];
            let held_in = |live: &BTreeSet<NodeKey>| data.holders.iter().any(|h| live.contains(h));
            if data.holders.is_empty()
                || outer.contains(loan)
                || !held_in(point.live)
                || held_in(point.after)
            {
                continue;
            }
            self.last_used.insert(*loan);
            self.facts.push(fact(
                range.clone(),
                Some(&data.place),
                SafetyOperation::EndBorrow,
                if data.mutable {
                    OwnershipState::BorrowedMutable
                } else {
                    OwnershipState::BorrowedShared
                },
                Some(LifetimeRegion::LastUse {
                    range: range.clone(),
                }),
                vec![data.range.clone()],
            ));
        }
    }

    fn step(&mut self, op: &Op, state: &mut State, point: &Point) {
        match op {
            Op::Use {
                place,
                range,
                moving,
            } => self.use_place(state, point, place, range, *moving),
            Op::Inspect { place, range } => {
                let moved = |outer: &Place, inner: &Place| {
                    outer.declaration == inner.declaration
                        && is_projection_prefix(&outer.projections, &inner.projections)
                };
                // Only a move of the place itself or of what contains it
                // takes its case away.
                if state.moved.keys().any(|outer| moved(outer, place)) {
                    self.use_place(state, point, place, range, false);
                } else if point.report {
                    let partly = state.moved.keys().any(|inner| moved(place, inner));
                    self.facts.push(fact(
                        range.clone(),
                        Some(place),
                        SafetyOperation::Read,
                        if partly {
                            OwnershipState::PartiallyMoved
                        } else {
                            OwnershipState::Initialized
                        },
                        None,
                        Vec::new(),
                    ));
                }
            }
            Op::Access {
                place,
                range,
                access,
                through,
            } => {
                self.check_access(state, point, place, *access, *access, *through, range);
            }
            Op::Borrow(loan) => self.borrow(state, point, *loan),
            Op::Activate(group) => {
                for (index, loan) in group.iter().enumerate() {
                    if state.loans.contains_key(loan) {
                        if point.report {
                            // A later loan of the same call reports the
                            // conflict when it is activated.
                            let later = &group[index + 1..];
                            self.report_activation_conflict(state, point, *loan, later);
                        }
                        state.loans.insert(*loan, true);
                    }
                }
            }
            Op::EndLoans {
                loans,
                range,
                scope,
            } => {
                for loan in loans {
                    if state.loans.remove(loan).is_none() || !point.report {
                        continue;
                    }
                    let data = &self.graph.loans[*loan];
                    let region = if *scope {
                        LifetimeRegion::LexicalScope {
                            range: range.clone(),
                        }
                    } else {
                        LifetimeRegion::Call {
                            range: range.clone(),
                        }
                    };
                    let end = fact(
                        range.clone(),
                        Some(&data.place),
                        SafetyOperation::EndBorrow,
                        if data.mutable {
                            OwnershipState::BorrowedMutable
                        } else {
                            OwnershipState::BorrowedShared
                        },
                        Some(region),
                        vec![data.range.clone()],
                    );
                    // A reference's last use ends its loan earlier, if it
                    // has one: decided once every block is reported.
                    if *scope && !data.holders.is_empty() {
                        self.scope_ends.push((*loan, end));
                    } else {
                        self.facts.push(end);
                    }
                }
            }
            Op::Reinit { place, range } => self.reinitialize(state, point, place, range),
            Op::Drop { place, range, ty } => {
                if point.report {
                    self.dropped_while_borrowed(state, point, place, range);
                    self.local_drop(state, place);
                }
                if point.report && !state.moved.contains_key(place) {
                    self.teardown(place, range, ty.clone(), state, &mut Vec::new(), false);
                }
            }
            Op::DropOld { place, range, ty } => {
                if point.report {
                    self.local_drop(state, place);
                }
                if point.report && !state.moved.contains_key(place) {
                    self.dropped
                        .push((Dropped::Value(ty.clone()), range.clone()));
                }
            }
            Op::DropTemporary { range, ty } => {
                if point.report {
                    self.dropped
                        .push((Dropped::Value(ty.clone()), range.clone()));
                }
            }
            Op::Fact(safety_fact) => {
                if point.report {
                    self.facts.push(safety_fact.clone());
                }
            }
            // A declaration starts a fresh value: a loop body's local moved
            // on one iteration is new on the next.
            Op::Bind(local) => state.moved.retain(|place, _| place.declaration != *local),
            Op::Rebind { local, keep } => {
                let loans = &self.graph.loans;
                state.loans.retain(|loan, _| {
                    let holders = &loans[*loan].holders;
                    !holders.contains(local)
                        || keep.contains(loan)
                        || point.pinned.contains(loan)
                        || holders
                            .iter()
                            .any(|holder| holder != local && point.after.contains(holder))
                });
            }
            Op::Touch { .. } => {}
            Op::Closure(body) => {
                if point.report {
                    let inherited = state
                        .loans
                        .keys()
                        .copied()
                        .filter(|loan| self.is_live(*loan, point))
                        .collect();
                    self.run(*body, state.clone(), &inherited);
                }
            }
        }
    }

    /// Records what `state` says of the local `place` where it is dropped.
    fn local_drop(&mut self, state: &State, place: &Place) {
        if !place.projections.is_empty() {
            return;
        }
        let mut found = crate::safety::DropState::Whole;
        for moved in state.moved.keys() {
            if moved.declaration == place.declaration && moved.name == place.name {
                found = found.max(if moved.projections.is_empty() {
                    crate::safety::DropState::Moved
                } else {
                    crate::safety::DropState::Partial
                });
            }
        }
        self.local_drops.push(LocalDrop {
            name: place.name.clone(),
            declared_at: place.declared_at.clone(),
            state: found,
        });
    }

    fn is_live(&self, loan: LoanId, point: &Point) -> bool {
        let holders = &self.graph.loans[loan].holders;
        point.pinned.contains(&loan)
            || holders.is_empty()
            || holders.iter().any(|holder| point.live.contains(holder))
    }

    fn use_place(
        &mut self,
        state: &mut State,
        point: &Point,
        place: &Place,
        range: &SourceRange,
        moving: bool,
    ) {
        let operation = if moving {
            SafetyOperation::Move
        } else {
            SafetyOperation::Read
        };
        if let Some((moved_place, moved_at)) = state
            .moved
            .iter()
            .find(|(moved, _)| places_overlap(moved, place))
        {
            if point.report {
                self.facts.push(fact(
                    range.clone(),
                    Some(place),
                    operation,
                    OwnershipState::Moved,
                    None,
                    vec![moved_at.clone()],
                ));
                let mut diagnostic = Diagnostic::error(
                    "O0001",
                    format!("use of moved value `{}`", place.name),
                    range.clone(),
                );
                diagnostic.related.push(RelatedLocation {
                    message: format!(
                        "the value was moved here{}",
                        if moved_place.projections.is_empty() {
                            String::new()
                        } else {
                            format!(" (at `{}`)", place_path(moved_place))
                        }
                    ),
                    range: moved_at.clone(),
                });
                self.diagnostics.push(diagnostic);
            }
            return;
        }
        if moving {
            state.moved.insert(place.clone(), range.clone());
        }
        if point.report {
            self.facts.push(fact(
                range.clone(),
                Some(place),
                operation,
                if moving {
                    OwnershipState::Moved
                } else {
                    OwnershipState::Initialized
                },
                None,
                Vec::new(),
            ));
        }
    }

    /// Checks an access to `place` against the live loans.
    /// `conflicts_as` decides what conflicts; `reported_as` names the access
    /// in the diagnostic and fact. Returns whether it conflicts.
    #[allow(clippy::too_many_arguments)]
    fn check_access(
        &mut self,
        state: &State,
        point: &Point,
        place: &Place,
        conflicts_as: BorrowAccess,
        reported_as: BorrowAccess,
        through: Option<NodeKey>,
        range: &SourceRange,
    ) -> bool {
        let refused_through = through.is_some_and(|holder| {
            state
                .refused
                .iter()
                .any(|loan| self.graph.loans[*loan].holders.contains(&holder))
        });
        let conflict = state.loans.iter().find_map(|(loan, active)| {
            let data = &self.graph.loans[*loan];
            let blocks = self.is_live(*loan, point)
                && places_overlap(&data.place, place)
                && !through.is_some_and(|holder| data.holders.contains(&holder))
                && !self.graph.disjoint_parts(through, data.through)
                && match conflicts_as {
                    BorrowAccess::Read | BorrowAccess::SharedBorrow => data.mutable && *active,
                    BorrowAccess::Write | BorrowAccess::Move | BorrowAccess::MutableBorrow => true,
                };
            blocks.then_some(data)
        });
        if !point.report || (conflict.is_some() && refused_through) {
            return conflict.is_some();
        }
        let operation = reported_as.operation();
        if let Some(loan) = conflict {
            let diagnostic = borrow_diagnostic(
                "O0004",
                format!(
                    "cannot {} `{}` while it is borrowed",
                    reported_as.verb(),
                    place.name
                ),
                range.clone(),
                Some(RelatedLocation {
                    message: format!(
                        "{} borrow begins here",
                        if loan.mutable { "mutable" } else { "shared" }
                    ),
                    range: loan.range.clone(),
                }),
            );
            // A borrow re-issued for the local that holds a call's result
            // (`let q = pass(&mut b)`) conflicts again at the same range,
            // and `read(&p)` reads `p` before borrowing it: one conflict
            // with one loan is reported once, at the outer range.
            self.push_conflict(diagnostic);
            self.facts.push(fact(
                range.clone(),
                Some(place),
                operation,
                OwnershipState::Conflicted,
                None,
                vec![loan.range.clone()],
            ));
            true
        } else {
            let fact_state = match reported_as {
                BorrowAccess::Move => OwnershipState::Moved,
                BorrowAccess::SharedBorrow => OwnershipState::BorrowedShared,
                BorrowAccess::MutableBorrow => OwnershipState::BorrowedMutable,
                BorrowAccess::Read | BorrowAccess::Write => OwnershipState::Initialized,
            };
            self.facts.push(fact(
                range.clone(),
                Some(place),
                operation,
                fact_state,
                None,
                Vec::new(),
            ));
            false
        }
    }

    /// Adds an O0004 unless one for the same loan already covers its
    /// range; one it covers is replaced.
    fn push_conflict(&mut self, diagnostic: Diagnostic) {
        let same_loan = |other: &Diagnostic| {
            other.code == diagnostic.code && other.related == diagnostic.related
        };
        let within = |inner: &SourceRange, outer: &SourceRange| {
            inner.path == outer.path
                && outer.start_byte <= inner.start_byte
                && inner.end_byte <= outer.end_byte
        };
        if self
            .diagnostics
            .iter()
            .any(|other| same_loan(other) && within(&diagnostic.primary, &other.primary))
        {
            return;
        }
        self.diagnostics
            .retain(|other| !(same_loan(other) && within(&other.primary, &diagnostic.primary)));
        self.diagnostics.push(diagnostic);
    }

    /// A local whose scope ends while a live reference or container
    /// declared outside the scope still borrows it (`r = &q;` in a block,
    /// `r` used after it) would leave that holder dangling: O0004.
    fn dropped_while_borrowed(
        &mut self,
        state: &State,
        point: &Point,
        place: &Place,
        range: &SourceRange,
    ) {
        let held = state.loans.keys().find_map(|loan| {
            let data = &self.graph.loans[*loan];
            (!data.holders.is_empty()
                && data.place.declaration == place.declaration
                && self.is_live(*loan, point))
            .then(|| data.range.clone())
        });
        let Some(borrowed) = held else {
            return;
        };
        self.push_conflict(borrow_diagnostic(
            "O0004",
            format!(
                "`{}` is destroyed here, at the end of its block, while it is still borrowed",
                place.name
            ),
            range.clone(),
            Some(RelatedLocation {
                message: "borrow begins here".to_owned(),
                range: borrowed,
            }),
        ));
    }

    fn report_activation_conflict(
        &mut self,
        state: &State,
        point: &Point,
        loan: LoanId,
        later: &[LoanId],
    ) {
        let data = &self.graph.loans[loan];
        let conflict = state.loans.iter().find_map(|(other, _)| {
            let other_data = &self.graph.loans[*other];
            (*other != loan
                && !later.contains(other)
                && !data
                    .through
                    .is_some_and(|holder| other_data.holders.contains(&holder))
                && !self.graph.disjoint_parts(data.through, other_data.through)
                && self.is_live(*other, point)
                && places_overlap(&other_data.place, &data.place))
            .then_some(other_data)
        });
        let Some(other) = conflict else {
            return;
        };
        self.diagnostics.push(borrow_diagnostic(
            "O0004",
            format!(
                "cannot {} `{}` while it is borrowed",
                BorrowAccess::MutableBorrow.verb(),
                data.place.name
            ),
            data.range.clone(),
            Some(RelatedLocation {
                message: format!(
                    "{} borrow begins here",
                    if other.mutable { "mutable" } else { "shared" }
                ),
                range: other.range.clone(),
            }),
        ));
        self.facts.push(fact(
            data.range.clone(),
            Some(&data.place),
            SafetyOperation::BorrowMutable,
            OwnershipState::Conflicted,
            None,
            vec![other.range.clone()],
        ));
    }

    /// Issues `loan` unless its place is moved or the borrow conflicts.
    fn borrow(&mut self, state: &mut State, point: &Point, loan: LoanId) {
        let data = &self.graph.loans[loan];
        let access = if data.mutable {
            BorrowAccess::MutableBorrow
        } else {
            BorrowAccess::SharedBorrow
        };
        // A reborrow's target may be rooted at a reference that was moved
        // (`let q = p;`): the ownership side checks the reference instead.
        if let Some((_, moved_at)) = state
            .moved
            .iter()
            .filter(|_| data.through.is_none())
            .find(|(moved, _)| places_overlap(moved, &data.place))
        {
            if point.report {
                self.facts.push(fact(
                    data.range.clone(),
                    Some(&data.place),
                    access.operation(),
                    OwnershipState::Conflicted,
                    None,
                    vec![moved_at.clone()],
                ));
                self.diagnostics.push(borrow_diagnostic(
                    "O0004",
                    "cannot borrow a moved value",
                    data.range.clone(),
                    Some(RelatedLocation {
                        message: "the value was moved here".to_owned(),
                        range: moved_at.clone(),
                    }),
                ));
            }
            return;
        }
        // A two-phase loan is only reserved here: it conflicts like a shared
        // borrow until its call activates it.
        let conflicts_as = if data.two_phase {
            BorrowAccess::SharedBorrow
        } else {
            access
        };
        if self.check_access(
            state,
            point,
            &data.place,
            conflicts_as,
            access,
            data.through,
            &data.range,
        ) {
            state.refused.insert(loan);
            return;
        }
        state.loans.insert(loan, !data.two_phase);
    }

    fn reinitialize(
        &mut self,
        state: &mut State,
        point: &Point,
        place: &Place,
        range: &SourceRange,
    ) {
        if let Some((_, moved_at)) = state.moved.iter().find(|(moved, _)| {
            moved.declaration == place.declaration
                && moved.projections.len() < place.projections.len()
                && is_projection_prefix(&moved.projections, &place.projections)
        }) {
            if point.report {
                self.facts.push(fact(
                    range.clone(),
                    Some(place),
                    SafetyOperation::Reinitialize,
                    OwnershipState::PartiallyMoved,
                    None,
                    vec![moved_at.clone()],
                ));
                let mut diagnostic = Diagnostic::error(
                    "O0002",
                    format!(
                        "cannot reinitialize `{}` field-by-field after moving the whole value",
                        place.name
                    ),
                    range.clone(),
                );
                diagnostic.related.push(RelatedLocation {
                    message: "the containing value was moved here".to_owned(),
                    range: moved_at.clone(),
                });
                self.diagnostics.push(diagnostic);
            }
            return;
        }
        state.moved.retain(|moved, _| {
            moved.declaration != place.declaration
                || !is_projection_prefix(&place.projections, &moved.projections)
        });
        if point.report {
            self.facts.push(fact(
                range.clone(),
                Some(place),
                SafetyOperation::Reinitialize,
                OwnershipState::Initialized,
                None,
                Vec::new(),
            ));
        }
    }

    /// Emits deterministic destruction facts for an owned value at scope
    /// exit: the destructor body first (if declared, linked as a related
    /// range), then the fields in reverse initialization order, recursively.
    /// Moved fields are skipped because their destruction obligation
    /// transferred to their new owner.
    ///
    /// `visiting` holds the record types of the fields being torn down
    /// around this one. A type met again is infinitely sized (already
    /// `T0030` on its declaration) and is not expanded further.
    ///
    /// Each value is also listed in `dropped`, whole unless it is partially
    /// moved; `counted` says an enclosing value was listed whole.
    fn teardown(
        &mut self,
        place: &Place,
        range: &SourceRange,
        ty: Option<Type>,
        state: &State,
        visiting: &mut Vec<SymbolKey>,
        counted: bool,
    ) {
        let record = match &ty {
            Some(Type::Named(key, _))
                if key.kind == SymbolKind::Type && !visiting.contains(key) =>
            {
                self.context.record_fields.get(key)
            }
            _ => None,
        };
        let (Some(record), Some(Type::Named(key, arguments))) = (record, ty.clone()) else {
            if let (false, Some(ty)) = (counted, ty) {
                self.dropped.push((Dropped::Value(ty), range.clone()));
            }
            return;
        };
        let whole = Type::Named(key.clone(), arguments.clone());
        // The fields of `Holder<Bin>` are torn down as `Bin`, not `T`.
        let arguments: std::collections::HashMap<_, _> =
            record.parameters.iter().copied().zip(arguments).collect();
        let partially_moved = state.moved.keys().any(|moved| {
            moved.declaration == place.declaration
                && is_projection_prefix(&place.projections, &moved.projections)
                && moved.projections.len() > place.projections.len()
        });
        let drop_range = self
            .context
            .destructors
            .get(&key)
            .cloned()
            .into_iter()
            .collect::<Vec<_>>();
        if !counted {
            let dropped = if partially_moved {
                (!drop_range.is_empty()).then(|| Dropped::Destructor(key.clone()))
            } else {
                Some(Dropped::Value(whole.clone()))
            };
            self.dropped
                .extend(dropped.map(|dropped| (dropped, range.clone())));
        }
        let counted = counted || !partially_moved;
        self.facts.push(fact(
            range.clone(),
            Some(place),
            SafetyOperation::Destroy,
            if partially_moved {
                OwnershipState::PartiallyMoved
            } else {
                OwnershipState::Initialized
            },
            None,
            drop_range,
        ));
        for (field_name, field_type, _is_pub) in record.fields.iter().rev() {
            let mut field_place = place.clone();
            field_place
                .projections
                .push(Projection::Field(field_name.clone()));
            if state.moved.contains_key(&field_place) {
                continue;
            }
            let field_type = field_type
                .as_ref()
                .map(|ty| self.context.types.instantiate(ty, &arguments));
            if matches!(&field_type, Some(Type::Named(field_key, _))
                if self.context.record_fields.contains_key(field_key))
            {
                visiting.push(key.clone());
                self.teardown(&field_place, range, field_type, state, visiting, counted);
                visiting.pop();
            } else {
                if let (false, Some(ty)) = (counted, field_type) {
                    self.dropped.push((Dropped::Value(ty), range.clone()));
                }
                // A scalar or unresolvable field is a single destroy
                // obligation of its own.
                self.facts.push(fact(
                    range.clone(),
                    Some(&field_place),
                    SafetyOperation::Destroy,
                    OwnershipState::Initialized,
                    None,
                    Vec::new(),
                ));
            }
        }
    }
}
