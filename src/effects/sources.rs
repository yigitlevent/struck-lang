//! The sources of a body's effects: its calls, closures and drops.

use super::calls::{classify_callee, collect_calls_outside_lambdas, CallSite, Callee};
use super::{is_partial_application, members, referent, Analysis, Source, Values};
use crate::ast::{walk_expression, Block, Expression, ExpressionKind, Function, NodeId, Visitor};
use crate::effect::{Effect, EffectSet};
use crate::ownership::without_turbofish;
use crate::resolver::{ModuleId, NodeKey, SymbolKey};
use crate::typecheck::Type;

impl<'a> Analysis<'_, 'a> {
    pub(super) fn body_sources(&self, module: ModuleId, function: &Function) -> Vec<Source> {
        let mut found = match &function.body {
            Some(body) => self.sources(module, body),
            None => Vec::new(),
        };
        let node = self.context.key(module, function.id);
        // A lambda's drops count where it is called.
        for (dropped, range) in self.outside_drops.get(&node).into_iter().flatten() {
            if range.path == self.context.path(module) {
                found.extend(self.drop_sources(dropped, range));
            }
        }
        found
    }

    /// What calling a closure does: a lambda's body and the drops in it,
    /// or a partial application's call.
    pub(super) fn closure_sources(&self, module: ModuleId, expression: &Expression) -> Vec<Source> {
        match &expression.kind {
            ExpressionKind::Lambda { body, .. } => {
                let mut found = self.sources(module, body);
                let node = self.context.key(module, expression.id);
                for (dropped, range) in self.lambda_drops.get(&node).into_iter().flatten() {
                    found.extend(self.drop_sources(dropped, range));
                }
                found
            }
            _ => self
                .call_source(module, &CallSite::Call(expression))
                .into_iter()
                .collect(),
        }
    }

    pub(super) fn sources(&self, module: ModuleId, body: &Block) -> Vec<Source> {
        let mut found = Vec::new();
        let mut calls = Vec::new();
        collect_calls_outside_lambdas(body, &mut calls);
        for call in &calls {
            if let CallSite::Call(
                expression @ Expression {
                    kind: ExpressionKind::Call { arguments, .. },
                    ..
                },
            ) = call
            {
                // A partial application makes a closure; it calls nothing
                // yet. A stage's `f(a, $)` is the call itself (03 §09.04):
                // the checker types it as the call's result.
                let key = self.context.key(module, expression.id);
                let makes_closure = matches!(
                    self.context.expression_type(module, expression),
                    Some(Type::Closure { lambda, .. }) if *lambda == key
                );
                if is_partial_application(arguments) && makes_closure {
                    continue;
                }
            }
            if let Some(source) = self.call_source(module, call) {
                found.push(source);
            }
        }
        let mut values = Values {
            analysis: self,
            module_id: module,
            found: Vec::new(),
        };
        values.visit_block(body);
        found.extend(values.found);
        found
    }

    /// The effects of one call, operator or pipeline stage.
    pub(super) fn call_source(&self, module: ModuleId, call: &CallSite) -> Option<Source> {
        let callee = match classify_callee(self.context, module, call, &self.nested) {
            Callee::Known(key) => {
                let arguments = self.call_arguments(module, &key, call);
                let (dropped, parameters, projections) = self.instantiation_drops(&key, &arguments);
                let (passed, called) = self.instantiation_calls(&key, &arguments);
                let mut effects = self.function_effects(&key);
                effects.extend(dropped);
                effects.extend(passed);
                let span = call.span();
                if self.fused_calls.contains(&(module, span.start, span.end)) {
                    effects.remove(Effect::Alloc);
                }
                return Some(Source {
                    span: call.span(),
                    what: format!("calls `{}`", key.name),
                    name: key.name.clone(),
                    effects,
                    callee: Some(key),
                    closure: None,
                    parameters,
                    projections,
                    called,
                    passed: self.passed_closures(&arguments),
                });
            }
            Callee::Nested | Callee::Builtin => return None,
            Callee::Unknown => match *call {
                CallSite::Call(Expression {
                    kind: ExpressionKind::Call { callee, .. },
                    ..
                }) => without_turbofish(callee),
                CallSite::Stage { callee, .. } => callee,
                _ => return None,
            },
        };
        let (what, effects, mut called) = self.dynamic_call(module, callee)?;
        let closure = match referent(self.context.expression_type(module, callee)) {
            Some(Type::Closure { lambda, .. }) => Some(*lambda),
            _ => None,
        };
        let parameters = closure
            .and_then(|lambda| self.closure_parameter_drops.get(&lambda))
            .cloned()
            .unwrap_or_default();
        let projections = closure
            .and_then(|lambda| self.closure_projection_drops.get(&lambda))
            .cloned()
            .unwrap_or_default();
        called.extend(
            closure
                .and_then(|lambda| self.closure_parameter_calls.get(&lambda))
                .into_iter()
                .flatten(),
        );
        Some(Source {
            span: call.span(),
            name: what.split('`').nth(1).unwrap_or(&what).to_owned(),
            what,
            callee: None,
            closure,
            effects,
            parameters,
            projections,
            called,
            passed: Vec::new(),
        })
    }

    /// A named function's effects: computed for a generic one, declared
    /// otherwise; `unsafe` for a foreign one and `alloc` for a box
    /// constructor or a growing collection operation.
    pub(super) fn function_effects(&self, key: &SymbolKey) -> EffectSet {
        let mut effects = self
            .computed
            .get(key)
            .or_else(|| self.declared.get(key))
            .cloned()
            .unwrap_or_default();
        if crate::typecheck::allocates(key) {
            effects.insert(Effect::Alloc);
        }
        if crate::typecheck::blocks(key) {
            effects.insert(Effect::Block);
        }
        if self.foreign.contains(key) || crate::typecheck::is_unsafe_operation(key) {
            effects.insert(Effect::Unsafe);
        }
        if self.panics.contains(key) {
            effects.insert(Effect::Panic);
        }
        effects
    }

    /// The expression `node` names, in a body of its module.
    pub(super) fn expression_with(&self, node: NodeKey) -> Option<&Expression> {
        struct With<'e> {
            node: NodeId,
            found: Option<&'e Expression>,
        }
        impl<'e> Visitor<'e> for With<'e> {
            fn visit_expression(&mut self, expression: &'e Expression) {
                if self.found.is_some() {
                    return;
                }
                if expression.id == self.node {
                    self.found = Some(expression);
                    return;
                }
                walk_expression(self, expression);
            }
        }
        let module = self.context.project.modules.get(node.module.0 as usize)?;
        let mut with = With {
            node: node.node,
            found: None,
        };
        for member in members(self.context, module) {
            if let Some(body) = &member.function.body {
                with.visit_block(body);
            }
        }
        with.found
    }
}
