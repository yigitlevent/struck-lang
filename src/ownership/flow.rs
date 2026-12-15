//! The dataflow pass over a function's control-flow graph.
//!
//! Liveness runs first, backward, over the locals: a loan is live at a point
//! while a reference that holds it is used later. Then one forward pass
//! runs to a fixpoint over the moved places and the issued loans, joining
//! states where control flow meets. A last pass visits each reachable block
//! once from its fixpoint state and reports diagnostics and safety facts.

use super::cfg::{BlockId, BodyId, Graph, LoanId, Op};
use super::indexes::{Comparison, DisjointnessFact, IndexProver, Proof};
use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The message of O0004 for a loan of a moved value.
const BORROW_OF_MOVED: &str = "cannot borrow a moved value";

/// Whether `outer` holds all of `inner`: an argument's mark and its place.
fn covers(outer: &SourceRange, inner: &SourceRange) -> bool {
    outer.path == inner.path
        && outer.start_byte <= inner.start_byte
        && inner.end_byte <= outer.end_byte
}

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

/// The locals live around each op (`[block][op]`), and at each block's
/// start.
fn liveness(graph: &Graph, body: BodyId) -> (Vec<Vec<Live>>, Vec<BTreeSet<NodeKey>>) {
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
            return (points_of, live_in);
        }
    }
}

/// A loop of a body: its blocks, and the loans still live where it starts
/// its next iteration.
struct Loop {
    blocks: BTreeSet<BlockId>,
    carried: BTreeSet<LoanId>,
}

/// The loops of a body, and the blocks that issue each loan.
#[derive(Default)]
struct Loops {
    loops: Vec<Loop>,
    issued: BTreeMap<LoanId, BTreeSet<BlockId>>,
}

/// The loops of `body` from its fixpoint: each edge back to a block on the
/// depth-first path is a loop's back edge, and the loop is its header with
/// every block that reaches the edge without passing the header. A loan is
/// carried when it is in effect at the back edge and a reference that
/// holds it is live at the header.
fn loops(
    graph: &Graph,
    body: BodyId,
    ends: &[Option<State>],
    live_in: &[BTreeSet<NodeKey>],
) -> Loops {
    let blocks = &graph.bodies[body].blocks;
    let mut found = Loops::default();
    for (index, block) in blocks.iter().enumerate() {
        for op in &block.ops {
            if let Op::Borrow(loan) = op {
                found.issued.entry(*loan).or_default().insert(index);
            }
        }
    }
    let mut predecessors = vec![Vec::new(); blocks.len()];
    for (index, block) in blocks.iter().enumerate() {
        for successor in block.next.successors() {
            predecessors[*successor].push(index);
        }
    }
    // Depth-first, without recursion: `on_path` marks the current path.
    let mut visited = vec![false; blocks.len()];
    let mut on_path = vec![false; blocks.len()];
    let mut back_edges = Vec::new();
    let mut stack = vec![(0, 0)];
    if !blocks.is_empty() {
        visited[0] = true;
        on_path[0] = true;
    }
    while let Some((block, next)) = stack.last_mut() {
        let block = *block;
        let successors = blocks[block].next.successors();
        if let Some(successor) = successors.get(*next).copied() {
            *next += 1;
            if on_path[successor] {
                back_edges.push((block, successor));
            } else if !visited[successor] {
                visited[successor] = true;
                on_path[successor] = true;
                stack.push((successor, 0));
            }
        } else {
            on_path[block] = false;
            stack.pop();
        }
    }
    for (latch, header) in back_edges {
        let mut members = BTreeSet::from([header]);
        let mut pending = vec![latch];
        while let Some(block) = pending.pop() {
            if members.insert(block) {
                pending.extend(predecessors[block].iter().copied());
            }
        }
        let carried = ends[latch]
            .as_ref()
            .map(|state| {
                state
                    .loans
                    .keys()
                    .copied()
                    .filter(|loan| {
                        let holders = &graph.loans[*loan].holders;
                        holders.is_empty() || holders.iter().any(|h| live_in[header].contains(h))
                    })
                    .collect()
            })
            .unwrap_or_default();
        found.loops.push(Loop {
            blocks: members,
            carried,
        });
    }
    found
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
    /// Each local and loan that already gave an O0004: a later use of the
    /// same local against the same loan is the same conflict.
    conflicted: BTreeMap<(NodeKey, LoanId), SourceRange>,
    /// `end_borrow` facts at the end of a scope, for loans held by a
    /// reference: kept only for a loan with no last use.
    scope_ends: Vec<(LoanId, SafetyFact)>,
    /// Compares two index projections of one collection (07 §16.03).
    prover: Option<IndexProver<'c>>,
    /// The prover's answer for each pair compared, by live borrow and
    /// later range.
    compared: BTreeMap<[u32; 4], Option<Comparison>>,
    /// Whether each range compared is an index projection.
    index_places: BTreeMap<[u32; 2], bool>,
    /// Each pair compared, as the `index_disjointness` fact.
    pub(crate) index_facts: Vec<DisjointnessFact>,
}

/// A named local at one of its drops.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LocalDrop {
    pub(crate) name: String,
    /// The node that declares it: two bindings of one name are two locals.
    pub(crate) declaration: crate::resolver::NodeKey,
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
/// report. `body` and `block` locate it; `loops` are its body's, known
/// once the fixpoint is (until then a per-iteration proof holds).
struct Point<'p> {
    live: &'p BTreeSet<NodeKey>,
    after: &'p BTreeSet<NodeKey>,
    pinned: &'p BTreeSet<LoanId>,
    report: bool,
    body: BodyId,
    block: BlockId,
    loops: Option<&'p Loops>,
}

impl<'c, 'a> Analyzer<'c, 'a> {
    pub(crate) fn new(
        context: &'c Context<'a>,
        graph: &'c Graph,
        prover: Option<IndexProver<'c>>,
    ) -> Self {
        Self {
            prover,
            compared: BTreeMap::new(),
            index_places: BTreeMap::new(),
            index_facts: Vec::new(),
            context,
            graph,
            diagnostics: Vec::new(),
            facts: Vec::new(),
            dropped: Vec::new(),
            local_drops: Vec::new(),
            last_used: BTreeSet::new(),
            conflicted: BTreeMap::new(),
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
        let (live, live_in) = liveness(graph, body);
        // A lambda's body ends none of the loans it starts with: they are
        // the enclosing function's, ended there.
        let outer: BTreeSet<LoanId> = entry.loans.keys().copied().collect();
        let mut states: Vec<Option<State>> = vec![None; blocks.len()];
        let mut ends: Vec<Option<State>> = vec![None; blocks.len()];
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
                    body,
                    block: index,
                    loops: None,
                };
                self.step(op, &mut state, &point);
            }
            ends[index] = Some(state.clone());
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
        let loops = loops(graph, body, &ends, &live_in);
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
                    body,
                    block: index,
                    loops: Some(&loops),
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

    /// Whether the live `loan` and the later borrow or access at `range`,
    /// reached `through` a reference or not, are index projections the
    /// prover shows distinct (07 §16.03). A borrow through a view compares
    /// the borrows the view holds: its element was fixed when it was made.
    /// A per-iteration proof also needs none of those loans carried to the
    /// next iteration of a loop around them, and holds only outside a
    /// lambda. Each pair of borrows compared is one fact.
    fn index_disjoint(
        &mut self,
        loan: LoanId,
        range: &SourceRange,
        through: Option<NodeKey>,
        point: &Point,
    ) -> bool {
        if self.prover.is_none() {
            return false;
        }
        let data = &self.graph.loans[loan];
        let left = self.origins(&data.range, data.through, Some(loan));
        let right = self.origins(range, through, None);
        if left.is_empty() || right.is_empty() {
            return false;
        }
        let mut proven = true;
        for (other, other_loan) in &left {
            for (later, later_loan) in &right {
                let Some(comparison) = self.compare(other, later) else {
                    return false;
                };
                let loans = [*other_loan, *later_loan];
                let fact = self.decide(comparison, later, other, &loans, point);
                proven &= fact.proof == Proof::Proven;
                let known = self.index_facts.iter().any(|known| {
                    (known.range == fact.range && known.other == fact.other)
                        || (known.range == fact.other && known.other == fact.range)
                });
                if point.report && !known {
                    self.index_facts.push(fact);
                }
            }
        }
        proven
    }

    /// The borrows to compare for a borrow or access at `range`: itself
    /// when it is an index projection, else, reached through a reference,
    /// the borrows the reference holds, each with its loan.
    fn origins(
        &mut self,
        range: &SourceRange,
        through: Option<NodeKey>,
        own: Option<LoanId>,
    ) -> Vec<(SourceRange, Option<LoanId>)> {
        let mut found = Vec::new();
        let mut pending = vec![(range.clone(), through, own)];
        let mut seen = BTreeSet::new();
        while let Some((range, through, own)) = pending.pop() {
            if !seen.insert((range.start_byte, range.end_byte)) || seen.len() > 16 {
                continue;
            }
            if self.is_index_place(&range) {
                found.push((range, own));
            } else if let Some(holder) = through {
                for (id, held) in self.graph.loans.iter().enumerate() {
                    if held.holders.contains(&holder) {
                        pending.push((held.range.clone(), held.through, Some(id)));
                    }
                }
            } else {
                return Vec::new();
            }
        }
        found
    }

    fn is_index_place(&mut self, range: &SourceRange) -> bool {
        let Some(prover) = &self.prover else {
            return false;
        };
        *self
            .index_places
            .entry([range.start_byte, range.end_byte])
            .or_insert_with(|| prover.is_index_place(range))
    }

    fn compare(&mut self, other: &SourceRange, later: &SourceRange) -> Option<Comparison> {
        let prover = self.prover.as_ref()?;
        self.compared
            .entry([
                other.start_byte,
                other.end_byte,
                later.start_byte,
                later.end_byte,
            ])
            .or_insert_with(|| prover.compare(other, later))
            .clone()
    }

    /// The fact for one comparison at `point`: a per-iteration proof is
    /// unknown inside a lambda, or when one of `loans` is carried to the
    /// next iteration of a loop around it or around `point`.
    fn decide(
        &self,
        comparison: Comparison,
        later: &SourceRange,
        other: &SourceRange,
        loans: &[Option<LoanId>],
        point: &Point,
    ) -> DisjointnessFact {
        let carried = |loops: &Loops| {
            loans.iter().flatten().any(|loan| {
                let issued = loops.issued.get(loan);
                loops.loops.iter().any(|found| {
                    found.carried.contains(loan)
                        && (found.blocks.contains(&point.block)
                            || issued.is_some_and(|at| at.iter().any(|b| found.blocks.contains(b))))
                })
            })
        };
        let mut fact = DisjointnessFact {
            range: later.clone(),
            other: other.clone(),
            proof: comparison.proof,
            pattern: comparison.pattern,
            evidence: comparison.evidence,
        };
        if comparison.proof == Proof::Proven && comparison.per_iteration {
            let refused = if point.body != 0 {
                Some("a variable the indexes use may have another value at another call of the lambda")
            } else if point.loops.is_some_and(carried) {
                Some("a borrow is still live where a loop around it starts its next iteration, which may give the variable another value")
            } else {
                None
            };
            if let Some(reason) = refused {
                fact.proof = Proof::Unknown;
                fact.pattern = None;
                fact.evidence = reason.to_owned();
            }
        }
        fact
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
            declaration: place.declaration,
            declared_at: place.declared_at.clone(),
            state: found,
        });
    }

    /// The note of the `let` whose view is the loan at `borrowed`: an
    /// error that follows from the choice names it (02 §06.01.04 "A `let`
    /// from a place" rule 6).
    fn view_note(&self, borrowed: &SourceRange) -> Option<RelatedLocation> {
        self.context
            .types
            .let_choices
            .values()
            .find(|choice| choice.moves_because.is_none() && choice.value == *borrowed)
            .map(crate::typecheck::LetChoice::note)
    }

    /// The note of the `let` that made the move at `moved_at` (rule 6).
    fn move_note(&self, moved_at: &SourceRange) -> Option<RelatedLocation> {
        self.context
            .types
            .let_choices
            .values()
            .find(|choice| choice.moves_because.is_some() && choice.value == *moved_at)
            .map(crate::typecheck::LetChoice::note)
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
                diagnostic.related.extend(self.move_note(moved_at));
                // A loan of the same moved value at this argument (`mut x`)
                // is the same conflict, reported once (02 §06.01.03 rule 9).
                self.diagnostics.retain(|seen| {
                    !(seen.message == BORROW_OF_MOVED
                        && covers(&seen.primary, range)
                        && seen.related.iter().any(|note| note.range == *moved_at))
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
        let graph = self.graph;
        let blocking: Vec<LoanId> = state
            .loans
            .iter()
            .filter(|(loan, active)| {
                let data = &graph.loans[**loan];
                self.is_live(**loan, point)
                    && places_overlap(&data.place, place)
                    && !through.is_some_and(|holder| data.holders.contains(&holder))
                    && !graph.disjoint_parts(through, data.through)
                    && match conflicts_as {
                        BorrowAccess::Read | BorrowAccess::SharedBorrow => data.mutable && **active,
                        BorrowAccess::Write | BorrowAccess::Move | BorrowAccess::MutableBorrow => {
                            true
                        }
                    }
            })
            .map(|(loan, _)| *loan)
            .collect();
        let conflicting = blocking
            .into_iter()
            .find(|loan| !self.index_disjoint(*loan, range, through, point));
        let conflict = conflicting.map(|loan| &graph.loans[loan]);
        if !point.report || (conflict.is_some() && refused_through) {
            return conflict.is_some();
        }
        let operation = reported_as.operation();
        if let Some(id) = conflicting {
            // Nested ranges are one use, which `push_conflict` keeps at the
            // outer range.
            let nests = |a: &SourceRange, b: &SourceRange| {
                a.path == b.path
                    && ((a.start_byte <= b.start_byte && b.end_byte <= a.end_byte)
                        || (b.start_byte <= a.start_byte && a.end_byte <= b.end_byte))
            };
            match self.conflicted.get(&(place.declaration, id)) {
                Some(first) if !nests(first, range) => return true,
                Some(_) => {}
                None => {
                    self.conflicted
                        .insert((place.declaration, id), range.clone());
                }
            }
        }
        if let Some(loan) = conflict {
            let mut diagnostic = borrow_diagnostic(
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
            diagnostic.related.extend(self.view_note(&loan.range));
            // A borrow re-issued for the local that holds a call's result
            // (`let q = pass(mut b)`) conflicts again at the same range,
            // and `read(p)` reads `p` before borrowing it: one conflict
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
        let graph = self.graph;
        let data = &graph.loans[loan];
        let blocking: Vec<LoanId> = state
            .loans
            .keys()
            .copied()
            .filter(|other| {
                let other_data = &graph.loans[*other];
                *other != loan
                    && !later.contains(other)
                    && !data
                        .through
                        .is_some_and(|holder| other_data.holders.contains(&holder))
                    && !graph.disjoint_parts(data.through, other_data.through)
                    && self.is_live(*other, point)
                    && places_overlap(&other_data.place, &data.place)
            })
            .collect();
        let Some(other) = blocking
            .into_iter()
            .find(|other| !self.index_disjoint(*other, &data.range, data.through, point))
            .map(|other| &graph.loans[other])
        else {
            return;
        };
        let mut diagnostic = borrow_diagnostic(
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
        );
        diagnostic.related.extend(self.view_note(&other.range));
        self.diagnostics.push(diagnostic);
        self.facts.push(fact(
            data.range.clone(),
            Some(&data.place),
            SafetyOperation::BorrowMutable,
            OwnershipState::Conflicted,
            None,
            vec![other.range.clone()],
        ));
        self.annotate(loan);
    }

    /// Gives the O0004 at a field a method call lends its own message,
    /// which names the method and the field, and the method's use of the
    /// field as a related location (02 §06.01.08).
    fn annotate(&mut self, loan: LoanId) {
        let data = &self.graph.loans[loan];
        let Some((message, used)) = &data.note else {
            return;
        };
        if let Some(diagnostic) = self
            .diagnostics
            .iter_mut()
            .rev()
            .find(|diagnostic| diagnostic.code == "O0004" && diagnostic.primary == data.range)
        {
            diagnostic.message.clone_from(message);
            if !diagnostic.related.contains(used) {
                diagnostic.related.push(used.clone());
            }
        }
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
                // A use that already gave O0001 is one conflict, reported
                // once (02 §06.01.03 rule 9).
                let used = self
                    .diagnostics
                    .iter()
                    .any(|seen| seen.code == "O0001" && covers(&data.range, &seen.primary));
                if used {
                    return;
                }
                self.diagnostics.push(borrow_diagnostic(
                    "O0004",
                    BORROW_OF_MOVED,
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
            if point.report {
                self.annotate(loan);
            }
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
