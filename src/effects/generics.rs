//! Generic code: bounds, the instantiations a body makes, and the effects
//! of the values passed for `Fn` bounds and `dyn` parameters.

use super::calls::{classify_callee, collect_block_calls, CallSite, Callee};
use super::{
    effect_set, listed, referent, type_parameters_in, without, Analysis, GenericValues,
    Instantiation,
};
use crate::ast::{
    Block, DeclarationKind, Expression, ExpressionKind, TypeParameter, Visitor, WherePredicate,
};
use crate::diagnostic::Diagnostic;
use crate::effect::EffectSet;
use crate::ownership::{span_range, without_turbofish};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::typecheck::Type;
use std::collections::{BTreeMap, BTreeSet};

impl<'a> Analysis<'_, 'a> {
    /// Records the `Fn` and trait bounds of the type parameters declared in
    /// `module`, and the effects of its traits' methods.
    pub(super) fn collect_bounds(&mut self, module: &ResolvedModule) {
        let mut parameters: Vec<&TypeParameter> = Vec::new();
        let mut predicates: Vec<&WherePredicate> = Vec::new();
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) => {
                    parameters.extend(&function.type_parameters);
                    predicates.extend(&function.where_clause);
                }
                DeclarationKind::Impl(implementation) => {
                    parameters.extend(&implementation.type_parameters);
                    for method in &implementation.methods {
                        parameters.extend(&method.type_parameters);
                        predicates.extend(&method.where_clause);
                    }
                }
                DeclarationKind::Trait(declaration) => {
                    let key = SymbolKey {
                        module: module.module_path.clone(),
                        name: declaration.name.clone(),
                        kind: SymbolKind::Trait,
                    };
                    // `Self` in a default body is bound by the trait.
                    self.trait_bounds
                        .entry(module.key(declaration.id))
                        .or_default()
                        .push(key.clone());
                    let methods = self.trait_methods.entry(key).or_default();
                    for method in &declaration.methods {
                        methods
                            .entry(method.name.clone())
                            .or_default()
                            .extend(effect_set(method.effects.as_ref()));
                        parameters.extend(&method.type_parameters);
                        predicates.extend(&method.where_clause);
                    }
                    parameters.extend(&declaration.type_parameters);
                }
                _ => {}
            }
        }
        for parameter in parameters {
            self.add_bounds(module, module.key(parameter.id), &parameter.bounds);
        }
        for predicate in predicates {
            if predicate.ty.path.len() != 1 || !predicate.ty.references.is_empty() {
                continue;
            }
            if let Some(ReferenceTarget::Local { node, .. }) =
                self.context.references.get(&module.key(predicate.ty.id))
            {
                self.add_bounds(module, *node, &predicate.bounds);
            }
        }
    }

    pub(super) fn add_bounds(
        &mut self,
        module: &ResolvedModule,
        parameter: NodeKey,
        bounds: &[crate::ast::TypeExpression],
    ) {
        for bound in bounds {
            if let Some(callable) = &bound.callable {
                self.fn_bounds.insert(
                    parameter,
                    callable.effects_stated.then_some(callable.effects),
                );
            } else if let Some(ReferenceTarget::Global(key)) =
                self.context.references.get(&module.key(bound.id))
            {
                if key.kind == SymbolKind::Trait {
                    self.trait_bounds
                        .entry(parameter)
                        .or_default()
                        .push(key.clone());
                }
            }
        }
    }

    /// The type arguments the checker found for the generic named `name`.
    pub(super) fn written_arguments(
        &self,
        module_id: ModuleId,
        name: &Expression,
    ) -> Vec<(NodeKey, Type)> {
        self.context
            .types
            .type_arguments
            .get(&self.context.key(module_id, name.id))
            .cloned()
            .unwrap_or_default()
    }

    /// The type arguments of the generic impl method `key` an operator on
    /// `operand` calls: `a + b` on a `Wrap<File>` is `Wrap.add` with the
    /// impl's `T` a `File`. They are read off the body's `this`, whose type
    /// names the body's own type parameters.
    pub(super) fn operator_arguments(
        &self,
        module_id: ModuleId,
        key: &SymbolKey,
        operand: &Expression,
    ) -> Vec<(NodeKey, Type)> {
        let (Some(operand), Some((body_module, function))) = (
            self.context.expression_type(module_id, operand),
            self.bodies.get(key),
        ) else {
            return Vec::new();
        };
        let this = function.parameters.first().and_then(|this| {
            let key = self.context.key(*body_module, this.id);
            self.context.types.local_types.get(&key)
        });
        let Some(this) = this else {
            return Vec::new();
        };
        let unwrap = |mut ty: &Type| {
            while let Type::Reference { target, .. } = ty {
                ty = target;
            }
            ty.clone()
        };
        let (pattern, operand) = (unwrap(this), unwrap(operand));
        let mut parameters = BTreeSet::new();
        type_parameters_in(&pattern, &mut parameters);
        let parameters: Vec<NodeKey> = parameters.into_iter().collect();
        let mut bindings = std::collections::HashMap::new();
        if !crate::typecheck::generic_impls::match_pattern(
            &pattern,
            &operand,
            &parameters,
            &mut bindings,
        ) {
            return Vec::new();
        }
        bindings.into_iter().collect()
    }

    /// Whether a call of the generic `key` may panic through the types it
    /// passes for the parameters `key` calls through a bound, and the
    /// caller's own type parameters passed for them, on which that depends.
    pub(super) fn instantiation_calls(
        &self,
        key: &SymbolKey,
        arguments: &[(NodeKey, Type)],
    ) -> (EffectSet, BTreeSet<NodeKey>) {
        let mut effects = EffectSet::new();
        let mut called = BTreeSet::new();
        let through = self.parameter_calls.get(key);
        for (parameter, ty) in arguments {
            // A function given for an `Fn` bound adds its effects at the
            // call, whether or not the body calls it: a lazy step stores
            // it (03 §09.03.03, 03 §09.04.04).
            if self.fn_bounds.contains_key(parameter)
                || through.is_some_and(|through| through.contains(parameter))
            {
                self.passed_effects(parameter, ty, &mut effects, &mut called);
            }
        }
        (effects, called)
    }

    /// The closures a call passes for `Fn` bounds, in argument order.
    pub(super) fn passed_closures(&self, arguments: &[(NodeKey, Type)]) -> Vec<NodeKey> {
        arguments
            .iter()
            .filter(|(parameter, _)| self.fn_bounds.contains_key(parameter))
            .filter_map(|(_, ty)| match referent(Some(ty)) {
                Some(Type::Closure { lambda, .. }) => Some(*lambda),
                _ => None,
            })
            .collect()
    }

    /// The type arguments a call of the generic `key` passes.
    pub(super) fn call_arguments(
        &self,
        module_id: ModuleId,
        key: &SymbolKey,
        call: &CallSite,
    ) -> Vec<(NodeKey, Type)> {
        match *call {
            CallSite::Call(Expression {
                kind: ExpressionKind::Call { callee, .. },
                ..
            }) => self.written_arguments(module_id, without_turbofish(callee)),
            CallSite::Stage { callee, .. } => {
                self.written_arguments(module_id, without_turbofish(callee))
            }
            CallSite::Operator { operand, .. } => self.operator_arguments(module_id, key, operand),
            CallSite::Call(_) => Vec::new(),
        }
    }

    /// Every place a body, lambdas included, instantiates a generic
    /// function: its calls, and a generic named as a value (`let f =
    /// boxed;`), which takes its type arguments there. Each comes with its
    /// module_id, span, the function's name and the type arguments.
    pub(super) fn instantiations(&self) -> Vec<Instantiation> {
        let mut found = Vec::new();
        for (module_id, function) in self.bodies.values() {
            let Some(body) = &function.body else {
                continue;
            };
            let mut calls = Vec::new();
            collect_block_calls(body, &mut calls);
            let mut callees = BTreeSet::new();
            for call in &calls {
                let callee = match call {
                    CallSite::Call(Expression {
                        kind: ExpressionKind::Call { callee, .. },
                        ..
                    }) => Some(&**callee),
                    CallSite::Stage { callee, .. } => Some(*callee),
                    _ => None,
                };
                if let Some(callee) = callee {
                    callees.insert(without_turbofish(callee).id);
                }
                if let Callee::Known(key) =
                    classify_callee(self.context, *module_id, call, &self.nested)
                {
                    let arguments = self.call_arguments(*module_id, &key, call);
                    if !arguments.is_empty() {
                        found.push((*module_id, call.span(), key.name, arguments));
                    }
                }
            }
            let mut values = GenericValues {
                analysis: self,
                module_id: *module_id,
                callees: &callees,
                found: &mut found,
            };
            values.visit_block(body);
        }
        found
    }

    /// Fills `parameter_dyn_effects` and `projection_dyn_effects`: a `T`
    /// or `S.Item` value made an owned `dyn` limits it to the `dyn`'s
    /// stated effects, and a generic passing its own `U` (or `U.Item`) for
    /// that `T`, or as the `S.Item` of the type it passes for `S`, limits
    /// it the same way.
    pub(super) fn solve_parameter_dyn_effects(&mut self) {
        let mut limits = DynLimits::default();
        for coercion in &self.context.types.dynamic_coercions {
            if !coercion.owned {
                continue;
            }
            let (_, parameters, projections) = self.known_drop_effects(&coercion.source);
            limits.limit_all(parameters, projections, &coercion.effects);
        }
        let calls = self.instantiations();
        loop {
            let mut changed = false;
            for (_, _, _, arguments) in &calls {
                for (allowed, ty) in self.limited_arguments(&limits, arguments) {
                    let (_, parameters, projections) = self.known_drop_effects(&ty);
                    changed |= limits.limit_all(parameters, projections, &allowed);
                }
            }
            if !changed {
                break;
            }
        }
        self.parameter_dyn_effects = limits.parameters;
        self.projection_dyn_effects = limits.projections;
    }

    /// The types a call passes that the limits reach, each with what its
    /// drop may do: the type passed for a limited `T`, and a limited
    /// `S.Item` with the call's types in place of `S`.
    fn limited_arguments(
        &self,
        limits: &DynLimits,
        arguments: &[(NodeKey, Type)],
    ) -> Vec<(EffectSet, Type)> {
        let mut found: Vec<(EffectSet, Type)> = arguments
            .iter()
            .filter_map(|(parameter, ty)| Some((*limits.parameters.get(parameter)?, ty.clone())))
            .collect();
        if limits.projections.is_empty() {
            return found;
        }
        let passed: std::collections::HashMap<NodeKey, Type> = arguments.iter().cloned().collect();
        for (projection, allowed) in &limits.projections {
            let mut named = BTreeSet::new();
            projection_parameters(projection, &mut named);
            if named.is_empty() || !named.iter().all(|node| passed.contains_key(node)) {
                continue;
            }
            found.push((
                *allowed,
                self.context.types.instantiate(projection, &passed),
            ));
        }
        found
    }

    /// O0019 at a call passing, for a type parameter whose values become
    /// a `dyn`, a type whose drop has effects that `dyn` doesn't state.
    pub(super) fn check_dyn_instantiations(&self, diagnostics: &mut Vec<Diagnostic>) {
        let limits = DynLimits {
            parameters: self.parameter_dyn_effects.clone(),
            projections: self.projection_dyn_effects.clone(),
        };
        let mut reported = BTreeSet::new();
        for (module_id, span, name, arguments) in self.instantiations() {
            if self.context.skips(module_id, span.start) {
                continue;
            }
            for (allowed, ty) in self.limited_arguments(&limits, &arguments) {
                let (effects, _, _) = self.known_drop_effects(&ty);
                let extra = without(&effects, &allowed);
                if extra.is_empty() || !reported.insert((module_id, span.start, span.end)) {
                    continue;
                }
                diagnostics.push(Diagnostic::error(
                    "O0019",
                    format!(
                        "`{}` makes a `dyn` of the `{}` passed to it, and dropping it has effects that `dyn` does not state: {}; add them, as in `@effects({})`",
                        name,
                        crate::typecheck::display_type(&ty),
                        listed(&extra),
                        extra.listed()
                    ),
                    span_range(self.context.path(module_id), span),
                ));
            }
        }
    }

    /// The type parameter each argument of `call` is declared with, when
    /// its parameter's type is a bare type parameter (`f: F` or `f: &F`).
    pub(super) fn declared_parameter_types(
        &self,
        module_id: ModuleId,
        call: CallSite,
        callee: &Expression,
    ) -> Vec<Option<NodeKey>> {
        let Callee::Known(key) = classify_callee(self.context, module_id, &call, &self.nested)
        else {
            return Vec::new();
        };
        let Some((module, function)) = self.signature(&key) else {
            return Vec::new();
        };
        // `x.f(a)` passes `x` as `this`; `Type.f(a)` passes no receiver.
        let receiver = match &without_turbofish(callee).kind {
            ExpressionKind::Field { value, .. } => !matches!(
                self.context.references.get(&self.context.key(module_id, value.id)),
                Some(ReferenceTarget::Global(target)) if target.kind == SymbolKind::Type
            ),
            _ => false,
        };
        let skip = usize::from(
            receiver
                && function
                    .parameters
                    .first()
                    .is_some_and(|parameter| parameter.name == "this"),
        );
        function
            .parameters
            .iter()
            .skip(skip)
            .map(|parameter| {
                let ty = parameter.ty.as_ref()?;
                if ty.path.len() != 1 {
                    return None;
                }
                match self.context.references.get(&module.key(ty.id)) {
                    Some(ReferenceTarget::Local { node, .. }) => Some(*node),
                    _ => None,
                }
            })
            .collect()
    }

    /// O0016: a callable passed for an `Fn`-bounded type parameter may
    /// have only the effects the bound states.
    pub(super) fn check_fn_bound_arguments(
        &self,
        module: &ResolvedModule,
        body: &Block,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let module_id = module.id;
        let mut calls = Vec::new();
        collect_block_calls(body, &mut calls);
        for call in calls {
            let CallSite::Call(Expression {
                kind: ExpressionKind::Call { callee, arguments },
                ..
            }) = call
            else {
                continue;
            };
            let type_arguments = [callee.id, without_turbofish(callee).id]
                .into_iter()
                .find_map(|id| self.context.types.type_arguments.get(&module.key(id)));
            let Some(type_arguments) = type_arguments else {
                continue;
            };
            let bounded: Vec<&(NodeKey, Type)> = type_arguments
                .iter()
                .filter(|(parameter, _)| self.fn_bounds.contains_key(parameter))
                .collect();
            let declared = self.declared_parameter_types(module_id, call, callee);
            for (index, argument) in arguments.iter().enumerate() {
                if !self
                    .context
                    .types
                    .fn_bound_arguments
                    .contains(&module.key(argument.id))
                {
                    continue;
                }
                // The type parameter the callee declares at this position;
                // failing that, the one whose argument has this type.
                let argument_type = referent(self.context.expression_type(module_id, argument));
                let parameter = declared
                    .get(index)
                    .copied()
                    .flatten()
                    .filter(|parameter| self.fn_bounds.contains_key(parameter))
                    .or_else(|| {
                        bounded
                            .iter()
                            .find(|(_, ty)| referent(Some(ty)) == argument_type)
                            .or_else(|| (bounded.len() == 1).then(|| &bounded[0]))
                            .map(|(parameter, _)| *parameter)
                    });
                let Some(parameter) = parameter else {
                    continue;
                };
                // A bound that states no effects takes any function.
                let Some(allowed) = &self.fn_bounds[&parameter] else {
                    continue;
                };
                let effects = self
                    .value_effects(module_id, argument)
                    .unwrap_or(EffectSet::ALL);
                let extra = without(&effects, allowed);
                if extra.is_empty() {
                    continue;
                }
                let name = self
                    .context
                    .project
                    .type_parameters
                    .get(&parameter)
                    .map(|info| info.name.clone())
                    .unwrap_or_default();
                let mut diagnostic = Diagnostic::error(
                    "O0016",
                    format!(
                        "this callable has effects the `Fn` bound of `{name}` does not state: {}",
                        listed(&extra)
                    ),
                    module.source.range(argument.span),
                );
                diagnostic.related = self.value_chains(module_id, argument, &extra);
                diagnostics.push(diagnostic);
            }
        }
    }
}

/// What the types a generic makes owned `dyn`s of may do when dropped:
/// its type parameters' and their associated types'.
#[derive(Default)]
struct DynLimits {
    parameters: BTreeMap<NodeKey, EffectSet>,
    projections: BTreeMap<Type, EffectSet>,
}

impl DynLimits {
    /// Narrows each to `allowed`; whether any changed.
    fn limit_all(
        &mut self,
        parameters: BTreeSet<NodeKey>,
        projections: BTreeSet<Type>,
        allowed: &EffectSet,
    ) -> bool {
        let mut changed = false;
        for parameter in parameters {
            changed |= narrow(self.parameters.entry(parameter), allowed);
        }
        for projection in projections {
            changed |= narrow(self.projections.entry(projection), allowed);
        }
        changed
    }
}

/// Narrows an entry to `allowed`, adding it when absent; whether it
/// changed.
fn narrow<K: Ord>(
    entry: std::collections::btree_map::Entry<'_, K, EffectSet>,
    allowed: &EffectSet,
) -> bool {
    match entry {
        std::collections::btree_map::Entry::Occupied(mut existing) => {
            let narrowed = existing.get().intersection(*allowed);
            let changed = narrowed.len() != existing.get().len();
            *existing.get_mut() = narrowed;
            changed
        }
        std::collections::btree_map::Entry::Vacant(vacant) => {
            vacant.insert(*allowed);
            true
        }
    }
}

/// The type parameters a projection's base names.
fn projection_parameters(ty: &Type, found: &mut BTreeSet<NodeKey>) {
    match ty {
        Type::Parameter { node, .. } => {
            found.insert(*node);
        }
        Type::Projection {
            base, arguments, ..
        } => {
            projection_parameters(base, found);
            for argument in arguments {
                projection_parameters(argument, found);
            }
        }
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            for argument in arguments {
                projection_parameters(argument, found);
            }
        }
        Type::Reference { target, .. } => projection_parameters(target, found),
        _ => {}
    }
}
