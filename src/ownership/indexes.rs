//! Index disjointness (07 §16.03): before the borrow checker reports two
//! index projections of one collection in conflict, it asks whether a
//! listed pattern proves the indexes distinct. A proven pair doesn't
//! overlap; an unknown one is O0004 like any overlapping places
//! (02 §06.01.04 rule 3). Each comparison is kept as a fact for
//! `symbol.inspect`.
//!
//! A proof compares the indexes as one variable plus a constant, so each
//! variable it uses must be steady for the pair (07 §16.03 "Steady
//! variables"): either it has one value for the whole call (an immutable
//! `let` or a read parameter outside every loop, lambda and nested
//! function), or nothing changes it between the two borrows and neither
//! borrow is live at the next iteration of a loop around them. This module
//! checks the first and the text between the borrows; the dataflow pass
//! checks the loops ([`Comparison::per_iteration`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::lookups::Lookups;
use crate::ast::{
    BinaryOperator, Block, Expression, ExpressionKind, Function, Literal, ParameterMode, Statement,
    UnaryOperator, Visitor,
};
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule};
use crate::source::SourceRange;
use crate::typecheck::Type;

/// What the checker concluded about two index projections of one
/// collection that would otherwise conflict.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DisjointnessFact {
    /// The later borrow or access: where an O0004 is reported.
    pub range: SourceRange,
    /// The live borrow it is compared with.
    pub other: SourceRange,
    pub proof: Proof,
    /// The listed pattern that proves it; absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
    /// Why: the indexes compared, or what stopped the proof.
    pub evidence: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Proof {
    Proven,
    Unknown,
}

/// The listed patterns (07 §16.03).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    /// `v[0]` and `v[1]`.
    DistinctConstants,
    /// `v[i]` and `v[i + 1]`: one variable, different offsets.
    ConstantOffset,
    /// `v[a..k]` and `v[k..b]`, or `v[i]` and `v[i + 1..n]`.
    SplitRanges,
    /// `v[i]` and `v[j]` inside `if (i != j)`, or the `else` of `i == j`.
    GuardedInequality,
}

/// The prover's answer for one pair.
#[derive(Clone, Debug)]
pub(crate) struct Comparison {
    pub(crate) proof: Proof,
    pub(crate) pattern: Option<Pattern>,
    pub(crate) evidence: String,
    /// A proof that holds only if neither borrow is live where a loop
    /// around them starts its next iteration: a variable it uses has a
    /// value per iteration, not per call.
    pub(crate) per_iteration: bool,
}

/// Compares index projections inside one function.
pub(crate) struct IndexProver<'a> {
    pub(crate) lookups: &'a Lookups<'a>,
    pub(crate) module: &'a ResolvedModule,
    pub(crate) function: &'a Function,
}

impl<'a> IndexProver<'a> {
    /// The comparison of the live borrow at `first` with the later borrow
    /// or access at `second`, or `None` when either isn't an index
    /// projection (no fact then).
    pub(crate) fn compare(&self, first: &SourceRange, second: &SourceRange) -> Option<Comparison> {
        if first.path != self.module.source_path || second.path != self.module.source_path {
            return None;
        }
        let mut scan = Scan::new(self.module, [bytes(first), bytes(second)]);
        scan.function(self.function);
        let first = scan.found.remove(&bytes(first))?;
        let second = scan.found.remove(&bytes(second))?;
        let prover = Prover {
            lookups: self.lookups,
            module: self.module,
            stable: &scan.stable,
            changes: &scan.changes,
        };
        prover.prove(&first, &second)
    }
}

impl IndexProver<'_> {
    /// Whether `range` is a borrow of an index projection: `v[i]`, `v[a..b]`
    /// or a place inside one.
    pub(crate) fn is_index_place(&self, range: &SourceRange) -> bool {
        if range.path != self.module.source_path {
            return false;
        }
        let mut scan = Scan::new(self.module, [bytes(range), bytes(range)]);
        scan.function(self.function);
        let Some(found) = scan.found.remove(&bytes(range)) else {
            return false;
        };
        let prover = Prover {
            lookups: self.lookups,
            module: self.module,
            stable: &scan.stable,
            changes: &scan.changes,
        };
        prover.place(borrowed(found.expression)).is_some()
    }
}

fn bytes(range: &SourceRange) -> (u32, u32) {
    (range.start_byte, range.end_byte)
}

/// An enclosing `if` condition: whether the expression is in its `then`
/// branch (`true`) or its `else` branch, and where that branch ends.
#[derive(Clone, Copy)]
struct Guard<'a> {
    condition: &'a Expression,
    holds: bool,
    end: u32,
}

/// A borrow expression the scan found, and the guards it is under.
struct Found<'a> {
    expression: &'a Expression,
    guards: Vec<Guard<'a>>,
}

/// Walks a function once: finds the two borrows, records which local
/// declarations have one value for the whole call, and where each local
/// is assigned or lent `mut`.
struct Scan<'a> {
    module: &'a ResolvedModule,
    wanted: [(u32, u32); 2],
    found: BTreeMap<(u32, u32), Found<'a>>,
    /// Each declaration with one value per call of its function.
    stable: BTreeMap<NodeKey, String>,
    /// Each local that is changed, by the node of the name changed, with
    /// the text of each change: all of the function for a change inside a
    /// lambda, which may run at any call of it.
    changes: BTreeMap<NodeKey, Vec<(u32, u32)>>,
    /// Loops, lambdas and nested functions around the current node.
    repeats: usize,
    /// Lambdas around the current node.
    lambdas: usize,
    guards: Vec<Guard<'a>>,
}

impl<'a> Scan<'a> {
    fn new(module: &'a ResolvedModule, wanted: [(u32, u32); 2]) -> Self {
        Scan {
            module,
            wanted,
            found: BTreeMap::new(),
            stable: BTreeMap::new(),
            changes: BTreeMap::new(),
            repeats: 0,
            lambdas: 0,
            guards: Vec::new(),
        }
    }

    /// The checked function: a parameter it reads has one value. A `mut`
    /// parameter is a place the body may write, and a `move mut` one a
    /// value it may change.
    fn function(&mut self, function: &'a Function) {
        for parameter in &function.parameters {
            if parameter.mode != ParameterMode::Mut && !parameter.mutable {
                self.stable
                    .insert(self.module.key(parameter.id), parameter.name.clone());
            }
        }
        crate::ast::walk_function(self, function);
    }

    /// Records a change of the local `target` is rooted at.
    fn changed(&mut self, target: &Expression) {
        let mut root = target;
        loop {
            match &root.kind {
                ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                    root = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => root = operand,
                _ => break,
            }
        }
        if let ExpressionKind::Name(_) = root.kind {
            // The declaration is resolved when the prover asks; keyed by
            // the name's node here.
            let at = if self.lambdas > 0 {
                (0, u32::MAX)
            } else {
                (target.span.start, target.span.end)
            };
            self.changes
                .entry(self.module.key(root.id))
                .or_default()
                .push(at);
        }
    }

    fn repeated(&mut self, walk: impl FnOnce(&mut Self)) {
        self.repeats += 1;
        walk(self);
        self.repeats -= 1;
    }

    fn guarded(&mut self, guard: Guard<'a>, walk: impl FnOnce(&mut Self)) {
        self.guards.push(guard);
        walk(self);
        self.guards.pop();
    }

    fn branches(
        &mut self,
        condition: &'a Expression,
        then_block: &'a Block,
        else_block: Option<&'a Block>,
    ) {
        self.visit_expression(condition);
        let then_guard = Guard {
            condition,
            holds: true,
            end: then_block.span.end,
        };
        self.guarded(then_guard, |scan| scan.visit_block(then_block));
        if let Some(else_block) = else_block {
            let else_guard = Guard {
                condition,
                holds: false,
                end: else_block.span.end,
            };
            self.guarded(else_guard, |scan| scan.visit_block(else_block));
        }
    }
}

impl<'a> Visitor<'a> for Scan<'a> {
    fn visit_statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Binding(binding) => {
                if !binding.mutable && self.repeats == 0 {
                    self.stable
                        .insert(self.module.key(binding.id), binding.name.clone());
                }
                crate::ast::walk_statement(self, statement);
            }
            Statement::Assignment { target, .. } | Statement::CompoundAssignment { target, .. } => {
                self.changed(target);
                crate::ast::walk_statement(self, statement);
            }
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => self.branches(condition, then_block, else_block.as_deref()),
            Statement::ForC(for_c) => {
                self.changed(&for_c.update_target);
                self.repeated(|scan| crate::ast::walk_statement(scan, statement));
            }
            Statement::While { .. } | Statement::ForEach { .. } | Statement::Function(_) => {
                self.repeated(|scan| crate::ast::walk_statement(scan, statement));
            }
            _ => crate::ast::walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        let at = (expression.span.start, expression.span.end);
        if self.wanted.contains(&at) && !self.found.contains_key(&at) {
            self.found.insert(
                at,
                Found {
                    expression,
                    guards: self.guards.clone(),
                },
            );
        }
        match &expression.kind {
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => self.branches(condition, then_block, Some(else_block)),
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => {
                self.visit_expression(condition);
                let then_guard = Guard {
                    condition,
                    holds: true,
                    end: then_value.span.end,
                };
                self.guarded(then_guard, |scan| scan.visit_expression(then_value));
                let else_guard = Guard {
                    condition,
                    holds: false,
                    end: else_value.span.end,
                };
                self.guarded(else_guard, |scan| scan.visit_expression(else_value));
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowMutable,
                operand,
            } => {
                self.changed(operand);
                crate::ast::walk_expression(self, expression);
            }
            // A method may take its receiver `mut`, with no `mut` written.
            ExpressionKind::Call { callee, .. } => {
                if let ExpressionKind::Field { value, .. } = &callee.kind {
                    self.changed(value);
                }
                crate::ast::walk_expression(self, expression);
            }
            ExpressionKind::Lambda { .. } => {
                self.lambdas += 1;
                self.repeated(|scan| crate::ast::walk_expression(scan, expression));
                self.lambdas -= 1;
            }
            _ => crate::ast::walk_expression(self, expression),
        }
    }
}

/// `var + offset`, or a constant when `var` is `None`. Indexes are `usize`
/// and their arithmetic aborts on overflow, so the forms are exact for
/// every index that is evaluated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Linear {
    var: Option<NodeKey>,
    offset: i128,
}

/// One step of a place, outermost last: `v[k][i]` is `[Index k, Index i]`.
enum Step<'a> {
    Field(&'a str),
    Deref,
    /// The collection and the index into it.
    Index(&'a Expression, &'a Expression),
}

struct Prover<'a> {
    lookups: &'a Lookups<'a>,
    module: &'a ResolvedModule,
    stable: &'a BTreeMap<NodeKey, String>,
    changes: &'a BTreeMap<NodeKey, Vec<(u32, u32)>>,
}

/// The variables a proof uses that are not stable for the whole call, by
/// declaration, with their names.
type Unsteady = BTreeMap<NodeKey, String>;

impl<'a> Prover<'a> {
    fn prove(&self, first: &Found<'a>, second: &Found<'a>) -> Option<Comparison> {
        let (first_root, first_steps) = self.place(borrowed(first.expression))?;
        let (second_root, second_steps) = self.place(borrowed(second.expression))?;
        let unknown = |why: String| {
            Some(Comparison {
                proof: Proof::Unknown,
                pattern: None,
                evidence: why,
                per_iteration: false,
            })
        };
        if first_root != second_root || first_steps.len() != second_steps.len() {
            return unknown("the borrows are of different places".to_owned());
        }
        let mut why = "no listed pattern proves the indexes distinct".to_owned();
        for (left, right) in first_steps.iter().zip(&second_steps) {
            match (left, right) {
                (Step::Field(a), Step::Field(b)) if a == b => {}
                (Step::Deref, Step::Deref) => {}
                (Step::Index(collection, a), Step::Index(_, b)) => {
                    if !self.is_builtin_collection(collection) {
                        why = "only an index of a `Vec`, `Array` or `Slice` has a proof: a user `Index` impl may give one element for two indexes".to_owned();
                        continue;
                    }
                    let mut unsteady = Unsteady::new();
                    match self.level(a, b, &first.guards, &second.guards, &mut unsteady) {
                        Ok(Some((pattern, evidence, start, end))) => {
                            let (one, two) = (first.expression.span, second.expression.span);
                            let span_start = start.min(one.start).min(two.start);
                            let span_end = end.max(one.end).max(two.end);
                            if let Some(name) = self.changed_within(&unsteady, span_start, span_end)
                            {
                                why = format!(
                                    "`{name}` may change between the borrows: it is assigned or lent `mut` between them"
                                );
                                continue;
                            }
                            return Some(Comparison {
                                proof: Proof::Proven,
                                pattern: Some(pattern),
                                evidence,
                                per_iteration: !unsteady.is_empty(),
                            });
                        }
                        Ok(None) => {}
                        Err(reason) => why = reason,
                    }
                }
                _ => return unknown("the borrows are of different places".to_owned()),
            }
        }
        unknown(why)
    }

    /// The first unsteady variable changed in `[start, end)`.
    fn changed_within(&self, unsteady: &Unsteady, start: u32, end: u32) -> Option<String> {
        self.changes.iter().find_map(|(name_node, at)| {
            let declaration = match self.lookups.references.get(name_node)? {
                ReferenceTarget::Local { node, .. } => node,
                _ => return None,
            };
            let name = unsteady.get(declaration)?;
            at.iter()
                .any(|(from, to)| *from < end && start < *to)
                .then(|| name.clone())
        })
    }

    /// The root local and the steps of a place expression, or `None` when
    /// it has no index.
    fn place(&self, mut expression: &'a Expression) -> Option<(NodeKey, Vec<Step<'a>>)> {
        let mut steps = Vec::new();
        loop {
            match &expression.kind {
                ExpressionKind::Field { value, name } => {
                    steps.push(Step::Field(name));
                    expression = value;
                }
                ExpressionKind::Index { value, index } => {
                    steps.push(Step::Index(value, index));
                    expression = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => {
                    steps.push(Step::Deref);
                    expression = operand;
                }
                ExpressionKind::Name(_) => {
                    let root = match self.reference(expression)? {
                        ReferenceTarget::Local { node, .. } => *node,
                        _ => return None,
                    };
                    if !steps.iter().any(|step| matches!(step, Step::Index(..))) {
                        return None;
                    }
                    steps.reverse();
                    return Some((root, steps));
                }
                _ => return None,
            }
        }
    }

    fn reference(&self, expression: &Expression) -> Option<&'a ReferenceTarget> {
        self.lookups.references.get(&self.module.key(expression.id))
    }

    /// Whether `collection` is a `Vec`, `Array` or `Slice` (a table column
    /// is a `Slice`), through any references.
    fn is_builtin_collection(&self, collection: &Expression) -> bool {
        let Some(mut ty) = self.lookups.expression_type(self.module.id, collection) else {
            return false;
        };
        while let Type::Reference { target, .. } = ty {
            ty = target;
        }
        matches!(ty, Type::Named(key, _)
            if ["Vec", "Array", "Slice"].iter().any(|name| crate::typecheck::is_prelude_type(key, name)))
    }

    /// The proof at one index level, with the text it needs steady
    /// variables over (`[start, end)` around the borrows): `Ok(None)` when
    /// no pattern applies, `Err` when an index has no linear form.
    fn level(
        &self,
        a: &'a Expression,
        b: &'a Expression,
        first_guards: &[Guard<'a>],
        second_guards: &[Guard<'a>],
        unsteady: &mut Unsteady,
    ) -> Result<Option<(Pattern, String, u32, u32)>, String> {
        let (low_a, high_a, range_a) = self.interval(a, unsteady)?;
        let (low_b, high_b, range_b) = self.interval(b, unsteady)?;
        let text = |e: &Expression| self.text(e);
        let around = (a.span.start.min(b.span.start), a.span.end.max(b.span.end));
        if at_most(high_a, low_b) || at_most(high_b, low_a) {
            let pattern = if range_a || range_b {
                Pattern::SplitRanges
            } else if low_a.var.is_none() && low_b.var.is_none() {
                Pattern::DistinctConstants
            } else {
                Pattern::ConstantOffset
            };
            return Ok(Some((
                pattern,
                format!("`{}` and `{}` cover no common element", text(a), text(b)),
                around.0,
                around.1,
            )));
        }
        if range_a || range_b {
            return Ok(None);
        }
        // A guard both borrows are under that says the two indexes differ.
        // Its variables must stay steady from the guard to the end of the
        // guarded branch, which covers any loop inside it.
        for guard in first_guards {
            if !second_guards.iter().any(|other| {
                std::ptr::eq(other.condition, guard.condition) && other.holds == guard.holds
            }) {
                continue;
            }
            for (left, right) in inequalities(guard.condition, guard.holds) {
                let mut guard_unsteady = Unsteady::new();
                let (Ok(left), Ok(right)) = (
                    self.linear(left, &mut guard_unsteady),
                    self.linear(right, &mut guard_unsteady),
                ) else {
                    continue;
                };
                if (left == low_a && right == low_b) || (left == low_b && right == low_a) {
                    unsteady.append(&mut guard_unsteady);
                    return Ok(Some((
                        Pattern::GuardedInequality,
                        format!(
                            "`{}` and `{}` are under `{}`",
                            text(a),
                            text(b),
                            text(guard.condition)
                        ),
                        guard.condition.span.start,
                        guard.end,
                    )));
                }
            }
        }
        Ok(None)
    }

    /// The elements `[low, high)` an index covers, and whether it is a
    /// range.
    fn interval(
        &self,
        index: &Expression,
        unsteady: &mut Unsteady,
    ) -> Result<(Linear, Linear, bool), String> {
        if let ExpressionKind::Range { start, end } = &index.kind {
            return Ok((
                self.linear(start, unsteady)?,
                self.linear(end, unsteady)?,
                true,
            ));
        }
        let at = self.linear(index, unsteady)?;
        let after = Linear {
            offset: at.offset + 1,
            ..at
        };
        Ok((at, after, false))
    }

    /// `expression` as `var + offset`, adding each variable without one
    /// value per call to `unsteady`. `Err` says the expression has no such
    /// form.
    fn linear(&self, expression: &Expression, unsteady: &mut Unsteady) -> Result<Linear, String> {
        let none = || {
            Err(format!(
                "`{}` is not a variable plus a constant",
                self.text(expression)
            ))
        };
        match &expression.kind {
            ExpressionKind::Literal(Literal::Integer(text)) => {
                match crate::typecheck::codes::literal_code(text) {
                    Some(offset) => Ok(Linear { var: None, offset }),
                    None => none(),
                }
            }
            ExpressionKind::Name(name) => match self.reference(expression) {
                Some(ReferenceTarget::Local { node, .. }) => {
                    if !self.stable.contains_key(node) {
                        unsteady.insert(*node, name.clone());
                    }
                    Ok(Linear {
                        var: Some(*node),
                        offset: 0,
                    })
                }
                _ => none(),
            },
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                let (left, right) = (self.linear(left, unsteady)?, self.linear(right, unsteady)?);
                match (operator, left.var, right.var) {
                    (BinaryOperator::Add, _, None) => Ok(Linear {
                        offset: left.offset + right.offset,
                        ..left
                    }),
                    (BinaryOperator::Add, None, Some(_)) => Ok(Linear {
                        offset: left.offset + right.offset,
                        ..right
                    }),
                    (BinaryOperator::Subtract, _, None) => Ok(Linear {
                        offset: left.offset - right.offset,
                        ..left
                    }),
                    _ => none(),
                }
            }
            _ => none(),
        }
    }

    fn text(&self, expression: &Expression) -> String {
        self.module
            .source
            .slice(expression.span)
            .unwrap_or("…")
            .to_owned()
    }
}

/// `a <= b` for every value of their variable: same variable (or none).
fn at_most(a: Linear, b: Linear) -> bool {
    a.var == b.var && a.offset <= b.offset
}

/// The expression a borrow takes: `v[i]` in `bump(mut v[i])`.
fn borrowed(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Unary {
            operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
            operand,
        } => operand,
        _ => expression,
    }
}

/// The pairs a condition says differ where it holds (`holds`) or fails:
/// each `a != b` of a conjunction in its `then` branch, each `a == b` of a
/// disjunction in its `else` branch.
fn inequalities(condition: &Expression, holds: bool) -> Vec<(&Expression, &Expression)> {
    let (join, compare) = if holds {
        (BinaryOperator::And, BinaryOperator::NotEqual)
    } else {
        (BinaryOperator::Or, BinaryOperator::Equal)
    };
    let mut pairs = Vec::new();
    let mut pending = vec![condition];
    while let Some(next) = pending.pop() {
        if let ExpressionKind::Binary {
            operator,
            left,
            right,
        } = &next.kind
        {
            if *operator == join {
                pending.push(left);
                pending.push(right);
            } else if *operator == compare {
                pairs.push((&**left, &**right));
            }
        }
    }
    pairs
}
