//! The dynamic index-disjointness prototype (07 §16.03).
//! The borrow checker never compares indexes: two
//! index projections of one collection always overlap, so writing `v[i]` with
//! a view of `v[i + 1]` live is O0004 (02 §06.01). This prototype looks at each such
//! conflict and tries to prove the two indexes distinct for a listed set of
//! patterns. Its result is a fact, `proven` or `unknown`, served by
//! `symbol.inspect`; it never removes the O0004, and an unknown proof is
//! never treated as disjoint.
//!
//! A proof holds only when every variable it uses has one value wherever
//! either borrow may be live: an immutable `let` or a parameter declared
//! outside every loop, lambda and nested function of its function. A
//! variable declared inside a loop has a new value each iteration, and a
//! borrow from an earlier iteration may still be live, so it is unknown.
//!
//! Nothing else depends on this module: removing it and the
//! `index_disjointness` field of `symbol.inspect` leaves every other test
//! passing.

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ast::{
    BinaryOperator, Block, DeclarationKind, Expression, ExpressionKind, Function, Literal,
    Statement, UnaryOperator, Visitor,
};
use crate::driver::CheckedProject;
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule};
use crate::source::SourceRange;
use crate::typecheck::Type;

/// What the prototype concluded about one O0004 conflict between two index
/// projections.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DisjointnessFact {
    /// The borrow the checker reported (the O0004's primary range).
    pub range: SourceRange,
    /// The live borrow it conflicts with.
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

/// A fact for each O0004 inside `within` whose two borrows are index
/// projections, in the order the checker reported them.
pub fn index_disjointness(checked: &CheckedProject, within: &SourceRange) -> Vec<DisjointnessFact> {
    let conflicts: Vec<(&SourceRange, &SourceRange)> = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "O0004" && contains(within, &diagnostic.primary))
        .filter_map(|diagnostic| {
            let other = diagnostic.related.first()?;
            Some((&diagnostic.primary, &other.range))
        })
        .collect();
    let mut facts = Vec::new();
    for (range, other) in conflicts {
        let Some(module) = checked
            .resolved
            .modules
            .iter()
            .find(|module| module.source_path == range.path)
        else {
            continue;
        };
        let mut scan = Scan::new(module, [range.clone(), other.clone()]);
        scan.module();
        let (Some(first), Some(second)) = (
            scan.found.remove(&bytes(range)),
            scan.found.remove(&bytes(other)),
        ) else {
            continue;
        };
        let prover = Prover {
            checked,
            module,
            stable: &scan.stable,
        };
        let Some((proof, pattern, evidence)) = prover.prove(&first, &second) else {
            continue;
        };
        facts.push(DisjointnessFact {
            range: range.clone(),
            other: other.clone(),
            proof,
            pattern,
            evidence,
        });
    }
    facts
}

fn bytes(range: &SourceRange) -> (u32, u32) {
    (range.start_byte, range.end_byte)
}

fn contains(within: &SourceRange, range: &SourceRange) -> bool {
    within.path == range.path
        && within.start_byte <= range.start_byte
        && range.end_byte <= within.end_byte
}

/// A borrow expression the scan found, and the guards it is under.
struct Found<'a> {
    expression: &'a Expression,
    /// Each enclosing `if` condition, and whether the expression is in its
    /// `then` branch (`true`) or its `else` branch.
    guards: Vec<(&'a Expression, bool)>,
}

/// Walks a module once: finds the two borrows and records which local
/// declarations have one value for the whole function.
struct Scan<'a> {
    module: &'a ResolvedModule,
    wanted: [SourceRange; 2],
    /// The borrows found, by their byte range in the module.
    found: BTreeMap<(u32, u32), Found<'a>>,
    /// Each declaration with one value per call of its function.
    stable: BTreeMap<NodeKey, String>,
    /// Loops, lambdas and nested functions around the current node.
    repeats: usize,
    guards: Vec<(&'a Expression, bool)>,
}

impl<'a> Scan<'a> {
    fn new(module: &'a ResolvedModule, wanted: [SourceRange; 2]) -> Self {
        Scan {
            module,
            wanted,
            found: BTreeMap::new(),
            stable: BTreeMap::new(),
            repeats: 0,
            guards: Vec::new(),
        }
    }

    fn module(&mut self) {
        let module = self.module;
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) => self.top_function(function),
                DeclarationKind::Impl(implementation) => {
                    for method in &implementation.methods {
                        self.top_function(method);
                    }
                }
                _ => {}
            }
        }
    }

    /// A module-level function or method: its parameters have one value.
    fn top_function(&mut self, function: &'a Function) {
        for parameter in &function.parameters {
            self.stable
                .insert(self.module.key(parameter.id), parameter.name.clone());
        }
        crate::ast::walk_function(self, function);
    }

    fn repeated(&mut self, walk: impl FnOnce(&mut Self)) {
        self.repeats += 1;
        walk(self);
        self.repeats -= 1;
    }

    fn guarded(&mut self, condition: &'a Expression, holds: bool, walk: impl FnOnce(&mut Self)) {
        self.guards.push((condition, holds));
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
        self.guarded(condition, true, |scan| scan.visit_block(then_block));
        if let Some(else_block) = else_block {
            self.guarded(condition, false, |scan| scan.visit_block(else_block));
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
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => self.branches(condition, then_block, else_block.as_deref()),
            Statement::While { .. }
            | Statement::ForEach { .. }
            | Statement::ForC(_)
            | Statement::Function(_) => {
                self.repeated(|scan| crate::ast::walk_statement(scan, statement));
            }
            _ => crate::ast::walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        let range = self.module.source.range(expression.span);
        if self.wanted.contains(&range) && !self.found.contains_key(&bytes(&range)) {
            self.found.insert(
                bytes(&range),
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
                self.guarded(condition, true, |scan| scan.visit_expression(then_value));
                self.guarded(condition, false, |scan| scan.visit_expression(else_value));
            }
            ExpressionKind::Lambda { .. } => {
                self.repeated(|scan| crate::ast::walk_expression(scan, expression));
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
    checked: &'a CheckedProject,
    module: &'a ResolvedModule,
    stable: &'a BTreeMap<NodeKey, String>,
}

type Outcome = (Proof, Option<Pattern>, String);

impl<'a> Prover<'a> {
    /// The proof for two borrows, or `None` when either isn't an index
    /// projection (no fact then).
    fn prove(&self, first: &Found<'a>, second: &Found<'a>) -> Option<Outcome> {
        let (first_root, first_steps) = self.place(borrowed(first.expression))?;
        let (second_root, second_steps) = self.place(borrowed(second.expression))?;
        let unknown = |why: String| Some((Proof::Unknown, None, why));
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
                    match self.level(a, b, &first.guards, &second.guards) {
                        Ok(Some((pattern, evidence))) => {
                            return Some((Proof::Proven, Some(pattern), evidence));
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
        let key = self.module.key(expression.id);
        self.checked
            .resolved
            .references
            .iter()
            .find(|reference| reference.node == key)
            .map(|reference| &reference.target)
    }

    /// Whether `collection` is a `Vec`, `Array` or `Slice` (a table column
    /// is a `Slice`), through any references.
    fn is_builtin_collection(&self, collection: &Expression) -> bool {
        let key = self.module.key(collection.id);
        let Some(mut ty) = self
            .checked
            .analysis
            .types
            .expressions
            .iter()
            .find(|typed| typed.node == key)
            .map(|typed| &typed.ty)
        else {
            return false;
        };
        while let Type::Reference { target, .. } = ty {
            ty = target;
        }
        matches!(ty, Type::Named(key, _)
            if ["Vec", "Array", "Slice"].iter().any(|name| crate::typecheck::is_prelude_type(key, name)))
    }

    /// The proof at one index level: `Ok(None)` when no pattern applies,
    /// `Err` when a variable may change.
    fn level(
        &self,
        a: &'a Expression,
        b: &'a Expression,
        first_guards: &[(&'a Expression, bool)],
        second_guards: &[(&'a Expression, bool)],
    ) -> Result<Option<(Pattern, String)>, String> {
        let (low_a, high_a, range_a) = self.interval(a)?;
        let (low_b, high_b, range_b) = self.interval(b)?;
        let text = |e: &Expression| self.text(e);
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
            )));
        }
        if range_a || range_b {
            return Ok(None);
        }
        // A guard both borrows are under that says the two indexes differ.
        for guard in first_guards {
            if !second_guards
                .iter()
                .any(|other| std::ptr::eq(other.0, guard.0) && other.1 == guard.1)
            {
                continue;
            }
            for (left, right) in inequalities(guard.0, guard.1) {
                let (Ok(left), Ok(right)) = (self.linear(left), self.linear(right)) else {
                    continue;
                };
                if (left == low_a && right == low_b) || (left == low_b && right == low_a) {
                    return Ok(Some((
                        Pattern::GuardedInequality,
                        format!(
                            "`{}` and `{}` are under `{}`",
                            text(a),
                            text(b),
                            text(guard.0)
                        ),
                    )));
                }
            }
        }
        Ok(None)
    }

    /// The elements `[low, high)` an index covers, and whether it is a
    /// range.
    fn interval(&self, index: &Expression) -> Result<(Linear, Linear, bool), String> {
        if let ExpressionKind::Range { start, end } = &index.kind {
            return Ok((self.linear(start)?, self.linear(end)?, true));
        }
        let at = self.linear(index)?;
        let after = Linear {
            offset: at.offset + 1,
            ..at
        };
        Ok((at, after, false))
    }

    /// `expression` as `var + offset`. `Err` names a variable that may
    /// change, or says the expression has no such form.
    fn linear(&self, expression: &Expression) -> Result<Linear, String> {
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
                Some(ReferenceTarget::Local { node, .. }) if self.stable.contains_key(node) => {
                    Ok(Linear {
                        var: Some(*node),
                        offset: 0,
                    })
                }
                _ => Err(format!(
                    "`{name}` may change between the borrows: it is mutable, or declared in a loop, a lambda or a nested function"
                )),
            },
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                let (left, right) = (self.linear(left)?, self.linear(right)?);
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
