//! The chain of calls an error names: from the place that refuses an
//! effect down to the call or operation where it enters (03 §09.03.05).

use super::calls::{classify_callee, CallSite, Callee};
use super::{Analysis, Source};
use crate::ast::{Expression, ExpressionKind, UnaryOperator};
use crate::diagnostic::RelatedLocation;
use crate::effect::{Effect, EffectSet};
use crate::project::PRELUDE_MODULE;
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use std::collections::BTreeSet;

/// One link of a chain: its name for a message, and where it is.
pub(super) struct Link {
    pub(super) name: String,
    pub(super) related: RelatedLocation,
}

impl Analysis<'_, '_> {
    /// The links from `source`, a source of a body in `module`, down to
    /// where `effect` enters, `source` first. `start` is the function the
    /// chain starts in, so a recursive call back to it adds no link.
    pub(super) fn chain(
        &self,
        module: ModuleId,
        source: &Source,
        effect: Effect,
        start: Option<&SymbolKey>,
    ) -> Vec<Link> {
        let mut links = vec![self.link(module, source, effect)];
        let mut visited: BTreeSet<SymbolKey> = start.into_iter().cloned().collect();
        let mut seen: BTreeSet<NodeKey> = BTreeSet::new();
        let mut next = (source.callee.clone(), source.closure);
        let mut passed = source.passed.clone();
        loop {
            let (module, inner) = match next {
                (Some(key), _) => {
                    visited.insert(key.clone());
                    let Some((module, function)) = self.bodies.get(&key) else {
                        break;
                    };
                    (*module, self.body_sources(*module, function))
                }
                (None, Some(node)) if seen.insert(node) => {
                    let Some((module, expression)) = self.lambdas.get(&node) else {
                        break;
                    };
                    (*module, self.closure_sources(*module, expression))
                }
                _ => break,
            };
            // A recursive call adds no new link.
            let found = inner.into_iter().find(|inner| {
                inner.effects.contains(effect)
                    && inner.callee.as_ref().is_none_or(|k| !visited.contains(k))
                    && inner.closure.is_none_or(|node| !seen.contains(&node))
            });
            let Some(inner) = found else {
                // The callee only calls through its bound: the effect is
                // the callback's, passed where the callee was called.
                let callback = passed.iter().copied().find(|lambda| {
                    !seen.contains(lambda)
                        && self
                            .closures
                            .get(lambda)
                            .is_some_and(|set| set.contains(effect))
                });
                let Some(lambda) = callback else {
                    break;
                };
                let Some((module, expression)) = self.lambdas.get(&lambda) else {
                    break;
                };
                links.push(Link {
                    name: "a callback".to_owned(),
                    related: RelatedLocation {
                        message: format!("is given a callback ({effect})"),
                        range: self.context.project.modules[module.0 as usize]
                            .source
                            .range(expression.span),
                    },
                });
                next = (None, Some(lambda));
                passed.clear();
                continue;
            };
            links.push(self.link(module, &inner, effect));
            passed = inner.passed.clone();
            next = (inner.callee, inner.closure);
        }
        links
    }

    fn link(&self, module: ModuleId, source: &Source, effect: Effect) -> Link {
        Link {
            name: source.name.clone(),
            related: RelatedLocation {
                message: format!("{} ({effect})", source.what),
                range: self.context.project.modules[module.0 as usize]
                    .source
                    .range(source.span),
            },
        }
    }

    /// The related locations for each effect of `extra` a callable value
    /// has: the chain from the first place in its body where the effect
    /// enters. Empty when nothing says which function the value is.
    pub(super) fn value_chains(
        &self,
        module: ModuleId,
        expression: &Expression,
        extra: &EffectSet,
    ) -> Vec<RelatedLocation> {
        let Some((module, sources, start)) = self.value_sources(module, expression) else {
            return Vec::new();
        };
        extra
            .iter()
            .filter_map(|effect| {
                let source = sources
                    .iter()
                    .find(|source| source.effects.contains(effect))?;
                Some(self.chain(module, source, effect, start.as_ref()))
            })
            .flatten()
            .map(|link| link.related)
            .collect()
    }

    /// The sources of the body a callable value runs, through `&`,
    /// turbofish and `Box.new`: a lambda's or a named function's.
    fn value_sources(
        &self,
        module: ModuleId,
        expression: &Expression,
    ) -> Option<(ModuleId, Vec<Source>, Option<SymbolKey>)> {
        match &expression.kind {
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } => self.value_sources(module, operand),
            ExpressionKind::Turbofish { value, .. } => self.value_sources(module, value),
            ExpressionKind::Lambda { .. } => {
                Some((module, self.closure_sources(module, expression), None))
            }
            // `Box.new(f)` boxes the callable it is given.
            ExpressionKind::Call { arguments, .. } => match (
                classify_callee(
                    self.context,
                    module,
                    &CallSite::Call(expression),
                    &self.nested,
                ),
                &arguments[..],
            ) {
                (Callee::Known(key), [argument])
                    if key.module == [PRELUDE_MODULE] && key.name == "Box.new" =>
                {
                    self.value_sources(module, argument)
                }
                _ => None,
            },
            ExpressionKind::Name(_) => match self
                .context
                .references
                .get(&self.context.key(module, expression.id))
            {
                Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Function => {
                    let (module, function) = self.bodies.get(key)?;
                    Some((
                        *module,
                        self.body_sources(*module, function),
                        Some(key.clone()),
                    ))
                }
                Some(ReferenceTarget::Local { node, .. }) => {
                    let (module, value) = self.bindings.get(node)?;
                    self.value_sources(*module, value)
                }
                _ => None,
            },
            _ => None,
        }
    }
}
