//! Function values: the effects of a callable, dynamic calls, coercions
//! to `dyn`, and trait methods.

use super::calls::{classify_callee, CallSite, Callee};
use super::{is_partial_application, listed, referent, without, Analysis, Member, Source};
use crate::ast::{Expression, ExpressionKind, Function, UnaryOperator};
use crate::diagnostic::Diagnostic;
use crate::effect::{Effect, EffectSet};
use crate::project::PRELUDE_MODULE;
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::source::SourceRange;
use crate::typecheck::Type;
use std::collections::{BTreeMap, BTreeSet};

impl<'a> Analysis<'_, 'a> {
    /// A call that names no function: through a trait bound or `dyn Trait`
    /// (the trait method's effects), a closure (its body's), a `dyn Fn`
    /// (its stated set) or an `Fn` bound (the bound's). A function value's
    /// effects count where it is taken, so calling one adds nothing. A
    /// stated set never holds `panic`, which is never required: a call
    /// through a `dyn`, or an impl it can't name, may panic, and a call
    /// through a bound returns the type parameter, so the call of the
    /// generic adds `panic` when the type passed for it may panic.
    pub(super) fn dynamic_call(
        &self,
        module: ModuleId,
        callee: &Expression,
    ) -> Option<(String, EffectSet, BTreeSet<NodeKey>)> {
        if let ExpressionKind::Field { value, name } = &callee.kind {
            let receiver = referent(self.context.expression_type(module, value));
            let (traits, through): (Vec<&SymbolKey>, Option<NodeKey>) = match receiver {
                Some(Type::Parameter { node, .. }) => (
                    self.trait_bounds.get(node).into_iter().flatten().collect(),
                    Some(*node),
                ),
                Some(Type::DynamicTrait { trait_key, .. }) => (vec![trait_key], None),
                _ => (Vec::new(), None),
            };
            for trait_key in traits {
                if let Some(effects) = self
                    .trait_methods
                    .get(trait_key)
                    .and_then(|methods| methods.get(name))
                {
                    let mut effects = *effects;
                    if through.is_none() {
                        effects.insert(Effect::Panic);
                    }
                    return Some((
                        format!("calls `{}.{name}`", trait_key.name),
                        effects,
                        through.into_iter().collect(),
                    ));
                }
            }
            // A method that resolves to no declared type's impl, such as a
            // blanket impl's or one for a builtin type, has the effects of
            // every trait method with its name; O0018 keeps each impl to
            // its trait's.
            let mut found = false;
            let mut effects = EffectSet::new();
            for methods in self.trait_methods.values() {
                if let Some(method) = methods.get(name) {
                    found = true;
                    effects.extend(method);
                }
            }
            if found {
                effects.insert(Effect::Panic);
                return Some((format!("calls `{name}`"), effects, BTreeSet::new()));
            }
        }
        let label = match &callee.kind {
            ExpressionKind::Name(name) => format!("calls `{name}`"),
            _ => "calls a function value".to_owned(),
        };
        // A function value's effects counted where it was taken, and a
        // builtin method has none.
        let ty = referent(self.context.expression_type(module, callee))?;
        let mut effects = self.callable_type_effects(ty)?;
        let mut called = BTreeSet::new();
        match ty {
            Type::DynamicFunction { .. } => {
                effects.insert(Effect::Panic);
            }
            Type::Parameter { node, .. } => {
                called.insert(*node);
            }
            _ => {}
        }
        Some((label, effects, called))
    }

    /// The effects of calling a value of type `ty`, when its type says.
    pub(super) fn callable_type_effects(&self, ty: &Type) -> Option<EffectSet> {
        match ty {
            Type::Closure { lambda, .. } => {
                Some(self.closures.get(lambda).cloned().unwrap_or_default())
            }
            Type::DynamicFunction { effects, .. } => Some(*effects),
            // A bound that states no effects adds none here: the call of
            // the generic adds those of the function it was given.
            Type::Parameter { node, .. } => self
                .fn_bounds
                .get(node)
                .map(|stated| stated.unwrap_or_default()),
            _ => None,
        }
    }

    /// The effects a callable value has when called, or `None` when nothing
    /// says which function it is.
    pub(super) fn value_effects(
        &self,
        module: ModuleId,
        expression: &Expression,
    ) -> Option<EffectSet> {
        match &expression.kind {
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } => return self.value_effects(module, operand),
            ExpressionKind::Lambda { .. } => {
                return Some(
                    self.closures
                        .get(&self.context.key(module, expression.id))
                        .cloned()
                        .unwrap_or_default(),
                )
            }
            ExpressionKind::Call { arguments, .. } => {
                if is_partial_application(arguments) {
                    return Some(
                        self.closures
                            .get(&self.context.key(module, expression.id))
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
                // `Box.new(f)` boxes the callable it is given.
                if let (Callee::Known(key), [argument]) = (
                    classify_callee(
                        self.context,
                        module,
                        &CallSite::Call(expression),
                        &self.nested,
                    ),
                    &arguments[..],
                ) {
                    if key.module == [PRELUDE_MODULE] && key.name == "Box.new" {
                        return self.value_effects(module, argument);
                    }
                }
            }
            ExpressionKind::Name(_) => match self
                .context
                .references
                .get(&self.context.key(module, expression.id))
            {
                Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Function => {
                    return Some(self.function_effects(key));
                }
                // `let h = log;` holds what its initializer is.
                Some(ReferenceTarget::Local { node, .. }) => {
                    if let Some((module, value)) = self.bindings.get(node) {
                        if let Some(effects) = self.value_effects(*module, value) {
                            return Some(effects);
                        }
                    }
                }
                _ => {}
            },
            ExpressionKind::Turbofish { value, .. } => return self.value_effects(module, value),
            // `Square.area` named as a value (03 §09.01): the method's
            // effects; `S.area` through a bound has its trait's.
            ExpressionKind::Field { value, name } => {
                match self
                    .context
                    .references
                    .get(&self.context.key(module, value.id))
                {
                    Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type => {
                        return Some(self.function_effects(&key.member(name, SymbolKind::Method)));
                    }
                    Some(ReferenceTarget::Local { node, .. }) => {
                        if let Some(effects) = self
                            .trait_bounds
                            .get(node)
                            .into_iter()
                            .flatten()
                            .find_map(|trait_key| self.trait_methods.get(trait_key)?.get(name))
                        {
                            return Some(*effects);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        self.callable_type_effects(referent(self.context.expression_type(module, expression))?)
    }

    /// The declaration of function or method `key` that writes its
    /// parameter types: a method's `.srd` signature.
    pub(super) fn signature(&self, key: &SymbolKey) -> Option<(&ResolvedModule, &Function)> {
        let (module, function, _) = self.signatures.get(key)?;
        Some((&self.context.project.modules[module.0 as usize], function))
    }

    /// O0017: a closure or function value that becomes a `dyn Fn` may have
    /// only the effects the `dyn Fn` states.
    pub(super) fn check_dynamic_coercions(&self, diagnostics: &mut Vec<Diagnostic>) {
        // `&(y) => {...}` is checked as a reference and as a closure: one
        // report per callable, at the widest range.
        let mut reported: BTreeMap<NodeKey, usize> = BTreeMap::new();
        let mut found: Vec<Diagnostic> = Vec::new();
        for coercion in &self.context.types.dynamic_coercions {
            let module = coercion.node.module;
            if !coercion.callable || self.context.skips(module, coercion.range.start_byte) {
                continue;
            }
            let expression = self.expression_with(coercion.node);
            let (identity, effects) = match &coercion.source {
                Type::Closure { lambda, .. } => (
                    Some(*lambda),
                    Some(self.closures.get(lambda).cloned().unwrap_or_default()),
                ),
                _ => (
                    expression.and_then(|expression| self.callable_identity(module, expression)),
                    expression.and_then(|expression| self.value_effects(module, expression)),
                ),
            };
            let effects = effects.unwrap_or(EffectSet::ALL);
            let extra = without(&effects, &coercion.effects);
            if extra.is_empty() {
                continue;
            }
            let mut diagnostic = Diagnostic::error(
                "O0017",
                format!(
                    "this callable has effects its `dyn Fn` type does not state: {}",
                    listed(&extra)
                ),
                coercion.range.clone(),
            );
            if let Some(expression) = expression {
                diagnostic.related = self.value_chains(module, expression, &extra);
            }
            let width = |range: &SourceRange| range.end_byte - range.start_byte;
            match identity.and_then(|identity| reported.get(&identity).copied()) {
                Some(index) if width(&found[index].primary) >= width(&coercion.range) => {}
                Some(index) => found[index] = diagnostic,
                None => {
                    if let Some(identity) = identity {
                        reported.insert(identity, found.len());
                    }
                    found.push(diagnostic);
                }
            }
        }
        diagnostics.extend(found);
    }

    /// The lambda, partial application or function name a callable
    /// expression is, through `&`, `Box.new` and turbofish.
    pub(super) fn callable_identity(
        &self,
        module: ModuleId,
        expression: &Expression,
    ) -> Option<NodeKey> {
        match &expression.kind {
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } => self.callable_identity(module, operand),
            ExpressionKind::Turbofish { value, .. } => self.callable_identity(module, value),
            ExpressionKind::Lambda { .. } | ExpressionKind::Name(_) => {
                Some(self.context.key(module, expression.id))
            }
            ExpressionKind::Call { arguments, .. } if is_partial_application(arguments) => {
                Some(self.context.key(module, expression.id))
            }
            ExpressionKind::Call { arguments, .. } => match &arguments[..] {
                [argument] => self.callable_identity(module, argument),
                _ => None,
            },
            _ => None,
        }
    }

    /// O0018: an impl method may have only the effects its trait method
    /// declares.
    pub(super) fn check_trait_method(
        &self,
        module: &ResolvedModule,
        member: &Member,
    ) -> Option<Diagnostic> {
        let trait_key = member.trait_key.as_ref()?;
        let allowed = self
            .trait_methods
            .get(trait_key)?
            .get(&member.function.name)?;
        let own = self.computed.get(&member.key).cloned().unwrap_or_default();
        let extra = without(&own, allowed);
        if extra.is_empty() {
            return None;
        }
        // The place in the body where an extra effect enters.
        let sources: Vec<Source> = self
            .body_sources(module.id, member.function)
            .into_iter()
            .filter(|source| !without(&source.effects, allowed).is_empty())
            .collect();
        let range = match sources.first() {
            Some(source) => module.source.range(source.span),
            None => module.source.range(member.function.span),
        };
        let mut diagnostic = Diagnostic::error(
            "O0018",
            format!(
                "`{}` has effects trait method `{}.{}` does not declare: {}",
                member.key.name,
                trait_key.name,
                member.function.name,
                listed(&extra)
            ),
            range,
        );
        for source in &sources {
            for effect in without(&source.effects, allowed).iter() {
                diagnostic.related.extend(
                    self.chain(module.id, source, effect, Some(&member.key))
                        .into_iter()
                        .map(|link| link.related),
                );
            }
        }
        Some(diagnostic)
    }
}
