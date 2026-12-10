//! The shape of an eager transformation chain (03 §09.04):
//! which calls are steps and consumers of `Slice` and `Vec`, and what each
//! takes its elements from. The type checker binds a `for` loop over a
//! step by value, the effects pass decides whether a chain fuses, and
//! the interpreter runs a fused chain one element at a time.

use crate::ast::{BinaryOperator, Expression, ExpressionKind};
use crate::project::{chain_role, Chain};

/// One call of a step or consumer, written `Slice.map(s, f)` or piped as
/// `s |> Slice.map(f)`.
#[derive(Clone, Debug)]
pub(crate) struct Stage<'e> {
    /// The whole stage: the call, or the pipeline that pipes into it.
    pub expression: &'e Expression,
    /// The call itself.
    pub call: &'e Expression,
    /// `Slice` or `Vec`.
    pub namespace: &'static str,
    pub operation: &'e str,
    /// What the elements come from: the first argument, or the piped value.
    pub source: &'e Expression,
    /// The other arguments, in order.
    pub arguments: Vec<&'e Expression>,
}

impl Stage<'_> {
    pub(crate) fn is_step(&self) -> bool {
        chain_role(self.namespace, self.operation) == Chain::Step
    }

    pub(crate) fn is_consumer(&self) -> bool {
        chain_role(self.namespace, self.operation) == Chain::Consumer
    }

    /// `Slice.map`.
    pub(crate) fn name(&self) -> String {
        format!("{}.{}", self.namespace, self.operation)
    }
}

/// `expression` as a step or consumer. A stage with a `$` placeholder is
/// not one: it is an ordinary call.
pub(crate) fn stage(expression: &Expression) -> Option<Stage<'_>> {
    let (call, piped) = match &expression.kind {
        ExpressionKind::Binary {
            operator: BinaryOperator::Pipeline,
            left,
            right,
        } => (&**right, Some(&**left)),
        _ => (expression, None),
    };
    let ExpressionKind::Call { callee, arguments } = &call.kind else {
        return None;
    };
    let callee = match &callee.kind {
        ExpressionKind::Turbofish { value, .. } => &**value,
        _ => &**callee,
    };
    let ExpressionKind::Field { value, name } = &callee.kind else {
        return None;
    };
    let namespace = match &value.kind {
        ExpressionKind::Name(name) if name == "Slice" => "Slice",
        ExpressionKind::Name(name) if name == "Vec" => "Vec",
        _ => return None,
    };
    if !matches!(chain_role(namespace, name), Chain::Step | Chain::Consumer) {
        return None;
    }
    if arguments
        .iter()
        .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
    {
        return None;
    }
    let mut arguments = arguments.iter();
    let source = match piped {
        Some(left) => left,
        None => arguments.next()?,
    };
    Some(Stage {
        expression,
        call,
        namespace,
        operation: name,
        source,
        arguments: arguments.collect(),
    })
}

/// The steps a consumer or `for` loop takes its elements through, from the
/// last to the first: empty when `source` is not a step.
pub(crate) fn steps_of(source: &Expression) -> Vec<Stage<'_>> {
    let mut steps = Vec::new();
    let mut next = source;
    while let Some(step) = stage(next).filter(Stage::is_step) {
        next = step.source;
        steps.push(step);
    }
    steps
}
