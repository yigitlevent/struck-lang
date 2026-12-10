//! The effects of destruction: which drops a body, a type or an
//! instantiation runs, and the check of a destructor's own effects.

use super::{
    drop_method, effect_set, effects_file, listed, method_owner_name, referent, without, Analysis,
    DropSet, Member, Source, DESTRUCTOR_FORBIDDEN,
};
use crate::ast::{ExpressionKind, Function};
use crate::diagnostic::Diagnostic;
use crate::effect::{Effect, EffectSet};
use crate::ownership::Dropped;
use crate::project::PRELUDE_MODULE;
use crate::resolver::{ModuleId, NodeKey, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind};
use crate::source::{SourceRange, Span};
use crate::typecheck::Type;
use std::collections::{BTreeMap, BTreeSet};

impl<'a> Analysis<'_, 'a> {
    /// The compiler-known operations that destroy elements of a
    /// collection they take (03 §09.03, §09.04): each drops a `T` of the
    /// `Vec<T>` or `Sequence<T>` it is passed, so a call runs what the type
    /// passed for `T` runs when dropped. Their prelude bodies only forward,
    /// so it is stated here.
    pub(super) fn seed_element_drops(
        &mut self,
        generic_bodies: &[(SymbolKey, ModuleId, &Function)],
    ) {
        for (key, module_id, function) in generic_bodies {
            if key.module != [PRELUDE_MODULE]
                || !crate::project::known_qualified(&key.name)
                    .is_some_and(|known| known.drops_elements)
            {
                continue;
            }
            for parameter in &function.parameters {
                let ty = self
                    .context
                    .types
                    .local_types
                    .get(&self.context.key(*module_id, parameter.id));
                let ty = referent(ty);
                if let Some(Type::Named(owner, arguments)) = ty {
                    let collection = ["Vec", "Sequence"]
                        .iter()
                        .any(|name| crate::typecheck::is_prelude_type(owner, name));
                    if let (true, Some(Type::Parameter { node, .. })) =
                        (collection, arguments.first())
                    {
                        self.parameter_drops
                            .entry(key.clone())
                            .or_default()
                            .insert(*node);
                    }
                }
            }
        }
    }

    /// What dropping a value at `range` runs: one source per destructor
    /// with effects, and one for the type parameters it drops.
    pub(super) fn drop_sources(&self, dropped: &Dropped, range: &SourceRange) -> Vec<Source> {
        let mut set = DropSet::default();
        match dropped {
            Dropped::Value(ty) => self.type_drops(ty, &mut set, &mut Vec::new()),
            Dropped::Destructor(key) => {
                set.destructors.insert(key.clone());
            }
        }
        let span = Span {
            start: range.start_byte,
            end: range.end_byte,
        };
        let mut found: Vec<Source> = set
            .destructors
            .into_iter()
            .filter_map(|ty| {
                let drop = drop_method(&ty);
                let effects = self.function_effects(&drop);
                (!effects.is_empty()).then(|| Source {
                    span,
                    what: format!("drops a `{}`, which runs `{}`", ty.name, drop.name),
                    name: drop.name.clone(),
                    callee: Some(drop),
                    closure: None,
                    effects,
                    parameters: BTreeSet::new(),
                    projections: BTreeSet::new(),
                    called: BTreeSet::new(),
                })
            })
            .collect();
        if !set.effects.is_empty() {
            found.push(Source {
                span,
                what: "drops a `dyn` value, which may run any destructor its type allows"
                    .to_owned(),
                name: "drop".to_owned(),
                callee: None,
                closure: None,
                effects: set.effects,
                parameters: BTreeSet::new(),
                projections: BTreeSet::new(),
                called: BTreeSet::new(),
            });
        }
        if !set.parameters.is_empty() || !set.projections.is_empty() {
            found.push(Source {
                span,
                what: "drops a value of a type parameter".to_owned(),
                name: "drop".to_owned(),
                callee: None,
                closure: None,
                effects: EffectSet::new(),
                parameters: set.parameters,
                projections: set.projections,
                called: BTreeSet::new(),
            });
        }
        found
    }

    /// Adds what dropping a `ty` runs to `set`: its own destructor, its
    /// fields' and variants', its type arguments' (a type owns what it is
    /// instantiated with, so `Box<File>` drops a `File`), and a closure's
    /// moved captures'.
    pub(super) fn type_drops(&self, ty: &Type, set: &mut DropSet, visiting: &mut Vec<SymbolKey>) {
        match ty {
            Type::Named(key, arguments) => {
                if visiting.contains(key) {
                    return;
                }
                if self.context.destructors.contains_key(key) {
                    set.destructors.insert(key.clone());
                }
                visiting.push(key.clone());
                if let Some((parameters, fields)) = self.contents.get(key) {
                    let map: std::collections::HashMap<NodeKey, Type> = parameters
                        .iter()
                        .copied()
                        .zip(arguments.iter().cloned())
                        .collect();
                    for field in fields {
                        let field = self.context.types.instantiate(field, &map);
                        self.type_drops(&field, set, visiting);
                    }
                }
                for argument in arguments {
                    self.type_drops(argument, set, visiting);
                }
                visiting.pop();
            }
            // A `Copy` type has no `drop` (01 §05.04), so dropping a `T: Copy`
            // runs nothing. A trait can't take the prelude's name (R0017).
            // An associated type bounded `Copy` has no `drop` either.
            Type::Projection {
                trait_key,
                associated,
                ..
            } => {
                let copy = self
                    .context
                    .types
                    .copy_types
                    .associated
                    .contains(&(trait_key.clone(), associated.clone()));
                if !copy {
                    set.projections.insert(ty.clone());
                }
            }
            Type::Parameter { node, .. } => {
                let copy = self
                    .context
                    .project
                    .type_parameters
                    .get(node)
                    .is_some_and(|info| info.bounds.iter().any(|bound| bound == "Copy"));
                if !copy {
                    set.parameters.insert(*node);
                }
            }
            // A `dyn` hides whose destructor runs: it has the drop
            // effects it states (O0019 checks what becomes it).
            Type::DynamicTrait { effects, .. } | Type::DynamicFunction { effects, .. } => {
                set.effects.extend(effects);
            }
            // A closure owns what it moved in.
            Type::Closure { lambda, .. } => {
                let types = self.context.types;
                for capture in types.captures.get(lambda).into_iter().flatten() {
                    if capture.kind != crate::resolver::CaptureKind::Move {
                        continue;
                    }
                    if let Some(ty) = types.local_types.get(&capture.declaration) {
                        self.type_drops(ty, set, visiting);
                    }
                }
            }
            _ => {}
        }
    }

    /// The effects and type parameters a call to the generic `key` adds
    /// by dropping values of the types passed for its parameters.
    pub(super) fn instantiation_drops(
        &self,
        key: &SymbolKey,
        arguments: &[(NodeKey, Type)],
    ) -> (EffectSet, BTreeSet<NodeKey>, BTreeSet<Type>) {
        let mut set = DropSet::default();
        if let Some(dropped) = self.parameter_drops.get(key) {
            for (parameter, ty) in arguments {
                if dropped.contains(parameter) {
                    self.type_drops(ty, &mut set, &mut Vec::new());
                }
            }
        }
        // `S.Item` with `S` a `Files` is the `Item` its impl binds.
        if let Some(dropped) = self.projection_drops.get(key) {
            let map = arguments.iter().cloned().collect();
            for projection in dropped {
                let ty = self.context.types.instantiate(projection, &map);
                self.type_drops(&ty, &mut set, &mut Vec::new());
            }
        }
        let mut effects: EffectSet = set
            .destructors
            .iter()
            .flat_map(|ty| self.function_effects(&drop_method(ty)))
            .collect();
        effects.extend(set.effects);
        (effects, set.parameters, set.projections)
    }

    /// Whether calling a value of `ty`, passed for the type parameter
    /// `parameter`, through its bound may panic: a closure's body, a `dyn`
    /// always, and the methods of its bounds' traits for a named type.
    /// A type parameter of the caller goes into `called` instead.
    pub(super) fn type_panics(
        &self,
        parameter: &NodeKey,
        ty: &Type,
        panics: &mut bool,
        called: &mut BTreeSet<NodeKey>,
    ) {
        let Some(ty) = referent(Some(ty)) else {
            return;
        };
        match ty {
            Type::Parameter { node, .. } => {
                called.insert(*node);
            }
            Type::Closure { lambda, .. } => {
                *panics |= self
                    .closures
                    .get(lambda)
                    .is_some_and(|effects| effects.contains(Effect::Panic));
                called.extend(
                    self.closure_parameter_calls
                        .get(lambda)
                        .into_iter()
                        .flatten(),
                );
            }
            // An associated type hides its impl, as a `dyn` does.
            Type::DynamicFunction { .. } | Type::DynamicTrait { .. } | Type::Projection { .. } => {
                *panics = true
            }
            // A named function's effects count where it is taken.
            Type::Function(..) => {}
            _ => {
                let Some(owner) = method_owner_name(ty) else {
                    return;
                };
                let names = self
                    .trait_bounds
                    .get(parameter)
                    .into_iter()
                    .flatten()
                    .filter_map(|trait_key| self.trait_methods.get(trait_key))
                    .flat_map(|methods| methods.keys());
                for name in names {
                    let method = SymbolKey::member_name(&owner, name);
                    let mut found = false;
                    for key in self.bodies.keys() {
                        if key.kind == SymbolKind::Method && key.name == method {
                            found = true;
                            *panics |= self.function_effects(key).contains(Effect::Panic);
                        }
                    }
                    // A named type's method with no body of its own comes
                    // from an impl it can't name, such as a blanket impl:
                    // it may panic. A scalar's is builtin and never does.
                    if !found && matches!(ty, Type::Named(..)) {
                        *panics = true;
                    }
                }
            }
        }
    }

    /// What dropping a `ty` runs that a type passed for a parameter
    /// doesn't decide: its destructors' effects and its `dyn`s' stated
    /// ones, and the type parameters and their associated types in it.
    pub(super) fn known_drop_effects(
        &self,
        ty: &Type,
    ) -> (EffectSet, BTreeSet<NodeKey>, BTreeSet<Type>) {
        let mut set = DropSet::default();
        self.type_drops(ty, &mut set, &mut Vec::new());
        let mut effects: EffectSet = set
            .destructors
            .iter()
            .flat_map(|ty| self.function_effects(&drop_method(ty)))
            .collect();
        effects.extend(set.effects);
        (effects, set.parameters, set.projections)
    }

    /// Files each drop under the innermost lambda whose body holds it, or
    /// under its function when no lambda does. One pass over the drops,
    /// each against the lambdas of its own file.
    pub(super) fn index_drops(&mut self) {
        // Per file, in `lambdas` order, so two lambdas of one size tie as
        // they always did.
        let mut by_path: BTreeMap<&str, Vec<(Span, NodeKey)>> = BTreeMap::new();
        for (node, (module_id, expression)) in &self.lambdas {
            if matches!(expression.kind, ExpressionKind::Lambda { .. }) {
                by_path
                    .entry(self.context.path(*module_id))
                    .or_default()
                    .push((expression.span, *node));
            }
        }
        for (owner, drops) in self.drops {
            for drop in drops {
                let range = &drop.1;
                let innermost = by_path
                    .get(range.path.as_str())
                    .into_iter()
                    .flatten()
                    .filter(|(span, _)| {
                        span.start <= range.start_byte && range.end_byte <= span.end
                    })
                    .min_by_key(|(span, _)| span.end - span.start)
                    .map(|(_, node)| *node);
                match innermost {
                    Some(lambda) => self.lambda_drops.entry(lambda).or_default().push(drop),
                    None => self.outside_drops.entry(*owner).or_default().push(drop),
                }
            }
        }
    }

    /// O0008: a destructor may not allocate or block (02 §06.05), neither
    /// by declaring it nor through what it calls. Each report names the
    /// chain of calls that has the effect.
    pub(super) fn check_destructor(
        &self,
        project: &ResolvedProject,
        module: &ResolvedModule,
        member: &Member,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let module_id = module.id;
        if let Some(effects) = &member.function.effects {
            let declared: EffectSet = effect_set(Some(effects))
                .into_iter()
                .filter(|effect| DESTRUCTOR_FORBIDDEN.contains(effect))
                .collect();
            if !declared.is_empty() {
                let file = effects_file(project, module, member.function);
                diagnostics.push(Diagnostic::error(
                    "O0008",
                    format!("a destructor cannot declare {}", listed(&declared)),
                    file.source.range(effects.span),
                ));
            }
        }
        for source in self.body_sources(module_id, member.function) {
            let chains: Vec<String> = DESTRUCTOR_FORBIDDEN
                .into_iter()
                .filter(|effect| source.effects.contains(*effect))
                .map(|effect| {
                    let mut links = vec![member.key.name.clone(), source.name.clone()];
                    let mut visited: BTreeSet<SymbolKey> = [member.key.clone()].into();
                    let mut seen: BTreeSet<NodeKey> = BTreeSet::new();
                    let mut next = (source.callee.clone(), source.closure);
                    loop {
                        let inner = match next {
                            (Some(key), _) => {
                                visited.insert(key.clone());
                                let Some((module_id, function)) = self.bodies.get(&key) else {
                                    break;
                                };
                                self.body_sources(*module_id, function)
                            }
                            (None, Some(node)) if seen.insert(node) => {
                                let Some((module_id, expression)) = self.lambdas.get(&node) else {
                                    break;
                                };
                                self.closure_sources(*module_id, expression)
                            }
                            _ => break,
                        };
                        // A recursive call adds no new link.
                        let Some(inner) = inner.into_iter().find(|inner| {
                            inner.effects.contains(effect)
                                && inner.callee.as_ref().is_none_or(|k| !visited.contains(k))
                                && inner.closure.is_none_or(|node| !seen.contains(&node))
                        }) else {
                            break;
                        };
                        links.push(inner.name);
                        next = (inner.callee, inner.closure);
                    }
                    format!("{} ({effect})", links.join(" → "))
                })
                .collect();
            if chains.is_empty() {
                continue;
            }
            diagnostics.push(Diagnostic::error(
                "O0008",
                format!(
                    "a destructor cannot allocate or block: {}",
                    chains.join("; ")
                ),
                module.source.range(source.span),
            ));
        }
    }

    /// O0019: a value owned through a `dyn` is dropped by whoever drops
    /// the `dyn`, so its destructors may have only the effects the `dyn`
    /// states. A type parameter's destructor isn't known here;
    /// [`Self::check_dyn_instantiations`] checks it at each call.
    pub(super) fn check_drop_coercions(&self, diagnostics: &mut Vec<Diagnostic>) {
        // The checker keeps one coercion per range.
        for coercion in &self.context.types.dynamic_coercions {
            let module_id = coercion.node.module;
            if !coercion.owned || self.context.skips(module_id, coercion.range.start_byte) {
                continue;
            }
            let mut set = DropSet::default();
            self.type_drops(&coercion.source, &mut set, &mut Vec::new());
            let mut effects: EffectSet = set
                .destructors
                .iter()
                .flat_map(|ty| self.function_effects(&drop_method(ty)))
                .collect();
            effects.extend(set.effects);
            let extra = without(&effects, &coercion.effects);
            if extra.is_empty() {
                continue;
            }
            diagnostics.push(Diagnostic::error(
                "O0019",
                format!(
                    "dropping this value has effects its `dyn` type does not state: {}; add them, as in `@effects({})`",
                    listed(&extra),
                    extra.listed()
                ),
                coercion.range.clone(),
            ));
        }
    }
}
