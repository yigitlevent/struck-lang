//! Generic impls and generic methods (01 §05.04 and
//! §05.06). An impl may declare type parameters, `impl<T: Show> Show for
//! Pair<T>`, and may cover every type, `impl<T: Show> Loud for T`; a method
//! may declare its own, `let pick<U>(this, other: U): U`. A call
//! instantiates both: the impl's from the receiver, the method's from the
//! arguments or a turbofish. An inherent impl of a generic type covers the
//! whole type (T0054), and every impl parameter is fixed by the target or
//! the trait's arguments (T0055). Impls never specialize, so two impls of
//! one trait that a type could match both overlap (T0047).

use crate::ast::{ImplDeclaration, ReceiverMode, TypeExpression};
use crate::diagnostic::{Diagnostic, RelatedLocation};
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule};
use crate::source::SourceRange;
use std::collections::{BTreeSet, HashMap};

use super::bounds::{Bound, Candidate, PredicateBound};
use super::traits::compatible;
use super::*;

/// One method of an `impl` block, as a call finds it.
#[derive(Clone, Debug)]
pub(crate) struct ImplMethod {
    /// The method's declaration.
    pub(crate) node: NodeKey,
    /// How the method reads in messages: `first`.
    pub(crate) name: String,
    /// The trait as written, `Show`; empty for an inherent impl.
    pub(crate) origin: String,
    /// The impl's target, naming the impl's type parameters: `Pair<T>`, `T`.
    pub(crate) self_type: Type,
    pub(crate) impl_parameters: Vec<NodeKey>,
    /// The method's own type parameters and the module that declares them.
    pub(crate) own_parameters: (usize, Vec<TypeParameter>),
    /// The method's type without `this`.
    pub(crate) ty: Type,
    pub(crate) receiver: Option<ReceiverMode>,
    /// `impl<T> Trait for T`: it matches every type.
    pub(crate) blanket: bool,
    /// A method the impl inherits from its trait's default:
    /// the impl's type for each of the default body's parameters, in terms
    /// of the impl's own.
    pub(crate) inherited: Option<Vec<(NodeKey, Type)>>,
    /// The arguments the impl gives its trait, in the impl's own
    /// parameters; empty for an inherent impl.
    pub(crate) trait_arguments: Vec<Type>,
}

impl ImplMethod {
    /// An impl with a trait, or the type's own.
    pub(crate) fn via(&self) -> MethodVia {
        if self.origin.is_empty() {
            MethodVia::Inherent
        } else {
            MethodVia::Impl
        }
    }

    fn generic(&self) -> bool {
        !self.impl_parameters.is_empty()
            || !self.own_parameters.1.is_empty()
            || self.inherited.is_some()
    }
}

/// Whether the impl whose target is the node `target` answers a call:
/// its target pattern matches the receiver's type, when both are known,
/// and its trait arguments match the call's, when the call has
/// some. An impl with neither to compare doesn't answer, so the
/// caller keeps its first choice.
pub(crate) fn impl_fits(
    types: &TypeCheckOutput,
    target: NodeKey,
    receiver: Option<&Type>,
    wanted: Option<&[Type]>,
) -> bool {
    let pattern = types.impl_patterns.get(&target);
    let parameters = pattern.map_or(&[][..], |(_, parameters)| parameters.as_slice());
    let mut bindings = HashMap::new();
    let target_fits = match (pattern, receiver) {
        (Some((pattern, _)), Some(receiver)) => {
            Some(match_pattern(pattern, receiver, parameters, &mut bindings))
        }
        _ => None,
    };
    let trait_fits = wanted.filter(|wanted| !wanted.is_empty()).map(|wanted| {
        types
            .impl_trait_arguments
            .get(&target)
            .is_some_and(|arguments| {
                arguments.len() == wanted.len()
                    && arguments.iter().zip(wanted).all(|(argument, wanted)| {
                        match_pattern(argument, wanted, parameters, &mut bindings)
                    })
            })
    });
    !matches!(
        (target_fits, trait_fits),
        (Some(false), _) | (_, Some(false)) | (None, None)
    )
}

/// Whether `ty` is an instance of `pattern`, whose type parameters in
/// `parameters` stand for any type; binds each to what it matched. An
/// inference variable or an error in `ty` matches anything.
pub(crate) fn match_pattern(
    pattern: &Type,
    ty: &Type,
    parameters: &[NodeKey],
    bindings: &mut HashMap<NodeKey, Type>,
) -> bool {
    if let Type::Parameter { node, .. } = pattern {
        if parameters.contains(node) {
            if matches!(ty, Type::Variable(_) | Type::Error) {
                return true;
            }
            return match bindings.get(node) {
                Some(bound) => compatible(bound, ty),
                None => {
                    bindings.insert(*node, ty.clone());
                    true
                }
            };
        }
    }
    match (pattern, ty) {
        (_, Type::Variable(_) | Type::Error) | (Type::Error, _) => true,
        (Type::Named(pattern_key, patterns), Type::Named(key, types)) => {
            pattern_key == key && match_all(patterns, types, parameters, bindings)
        }
        (
            Type::Reference {
                mutable: pattern_mutable,
                target: pattern_target,
            },
            Type::Reference { mutable, target },
        ) => {
            pattern_mutable == mutable
                && match_pattern(pattern_target, target, parameters, bindings)
        }
        (Type::Function(patterns, pattern_result), Type::Function(types, result)) => {
            match_all(patterns, types, parameters, bindings)
                && match_pattern(pattern_result, result, parameters, bindings)
        }
        (Type::Tuple(patterns), Type::Tuple(types)) => {
            match_all(patterns, types, parameters, bindings)
        }
        (
            Type::DynamicTrait {
                trait_key: pattern_key,
                arguments: patterns,
                ..
            },
            Type::DynamicTrait {
                trait_key,
                arguments,
                ..
            },
        ) => pattern_key == trait_key && match_all(patterns, arguments, parameters, bindings),
        _ => compatible(pattern, ty),
    }
}

/// Binds each parameter of `pattern` that no match bound and that stands
/// where `ty` has an inference variable to that variable, after
/// [`match_pattern`] matched the two: an impl's types then follow the
/// variable rather than read as an error.
pub(crate) fn bind_open_parameters(
    pattern: &Type,
    ty: &Type,
    parameters: &[NodeKey],
    bindings: &mut HashMap<NodeKey, Type>,
) {
    match (pattern, ty) {
        (Type::Parameter { node, .. }, Type::Variable(_)) if parameters.contains(node) => {
            bindings.entry(*node).or_insert_with(|| ty.clone());
        }
        (Type::Named(_, patterns), Type::Named(_, types))
        | (Type::Tuple(patterns), Type::Tuple(types))
        | (
            Type::DynamicTrait {
                arguments: patterns,
                ..
            },
            Type::DynamicTrait {
                arguments: types, ..
            },
        ) => {
            for (pattern, ty) in patterns.iter().zip(types) {
                bind_open_parameters(pattern, ty, parameters, bindings);
            }
        }
        (
            Type::Reference {
                target: pattern, ..
            },
            Type::Reference { target: ty, .. },
        ) => bind_open_parameters(pattern, ty, parameters, bindings),
        (Type::Function(patterns, pattern_result), Type::Function(types, result)) => {
            for (pattern, ty) in patterns.iter().zip(types) {
                bind_open_parameters(pattern, ty, parameters, bindings);
            }
            bind_open_parameters(pattern_result, result, parameters, bindings);
        }
        _ => {}
    }
}

fn match_all(
    patterns: &[Type],
    types: &[Type],
    parameters: &[NodeKey],
    bindings: &mut HashMap<NodeKey, Type>,
) -> bool {
    patterns.len() == types.len()
        && patterns
            .iter()
            .zip(types)
            .all(|(pattern, ty)| match_pattern(pattern, ty, parameters, bindings))
}

/// Whether some type matches both `left` and `right`, whose type
/// parameters in `parameters` stand for any type: the two unify.
pub(crate) fn overlap(
    left: &Type,
    right: &Type,
    parameters: &BTreeSet<NodeKey>,
    bindings: &mut HashMap<NodeKey, Type>,
) -> bool {
    let left = walk(left, parameters, bindings);
    let right = walk(right, parameters, bindings);
    let variable = |ty: &Type| match ty {
        Type::Parameter { node, .. } if parameters.contains(node) => Some(*node),
        _ => None,
    };
    if let Some(node) = variable(&left) {
        if variable(&right) == Some(node) {
            return true;
        }
        // A type parameter is sized (02 §07.03): `View<T>` is never `str`.
        if occurs(node, &right, parameters, bindings)
            || super::names::unsized_name(&right).is_some()
        {
            return false;
        }
        bindings.insert(node, right);
        return true;
    }
    if variable(&right).is_some() {
        return overlap(&right, &left, parameters, bindings);
    }
    let all = |left: &[Type], right: &[Type], bindings: &mut HashMap<NodeKey, Type>| {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| overlap(left, right, parameters, bindings))
    };
    match (&left, &right) {
        (Type::Named(left_key, left_arguments), Type::Named(right_key, right_arguments)) => {
            left_key == right_key && all(left_arguments, right_arguments, bindings)
        }
        (
            Type::Reference {
                mutable: left_mutable,
                target: left_target,
            },
            Type::Reference {
                mutable: right_mutable,
                target: right_target,
            },
        ) => {
            left_mutable == right_mutable
                && overlap(left_target, right_target, parameters, bindings)
        }
        (
            Type::Function(left_parameters, left_result),
            Type::Function(right_parameters, right_result),
        ) => {
            all(left_parameters, right_parameters, bindings)
                && overlap(left_result, right_result, parameters, bindings)
        }
        (Type::Tuple(left), Type::Tuple(right)) => all(left, right, bindings),
        _ => left == right,
    }
}

/// `ty`, following the bindings of a parameter at its root.
fn walk(ty: &Type, parameters: &BTreeSet<NodeKey>, bindings: &HashMap<NodeKey, Type>) -> Type {
    let mut current = ty.clone();
    while let Type::Parameter { node, .. } = &current {
        if !parameters.contains(node) {
            break;
        }
        match bindings.get(node) {
            Some(next) => current = next.clone(),
            None => break,
        }
    }
    current
}

/// Whether the parameter `node` appears in `ty`, through the bindings.
fn occurs(
    node: NodeKey,
    ty: &Type,
    parameters: &BTreeSet<NodeKey>,
    bindings: &HashMap<NodeKey, Type>,
) -> bool {
    let ty = walk(ty, parameters, bindings);
    let inside = |types: &[Type]| {
        types
            .iter()
            .any(|ty| occurs(node, ty, parameters, bindings))
    };
    match &ty {
        Type::Parameter { node: other, .. } => *other == node,
        Type::Named(_, arguments) | Type::Tuple(arguments) => inside(arguments),
        Type::Reference { target, .. } => occurs(node, target, parameters, bindings),
        Type::Function(arguments, result) => {
            inside(arguments) || occurs(node, result, parameters, bindings)
        }
        _ => false,
    }
}

impl<'a> TypeChecker<'a> {
    /// T0054 for an inherent impl of a generic type that doesn't name the
    /// type's parameters, each once and in order (`impl<T> Pair<T>`); T0055
    /// for an impl parameter neither the target nor the trait's arguments
    /// mention. `false` when the impl breaks either rule.
    pub(crate) fn check_impl_parameters(
        &mut self,
        module_index: usize,
        implementation: &ImplDeclaration,
    ) -> bool {
        // A block that holds only `when` sections gives no methods of its
        // own; each section is checked as its own impl (01 §05.04.06).
        if implementation.only_sections {
            return true;
        }
        let module = &self.project.modules[module_index];
        let target = &implementation.target;
        // The prelude fixes a defaulted allocator in some impls of its
        // collections (`impl<T> Vec<T>` holds `Vec.new`), as Rust does.
        if implementation.trait_ref.is_none()
            && module.module_path != [crate::project::PRELUDE_MODULE]
        {
            let target_key = match self.references.get(&module.key(target.id)) {
                Some(ReferenceTarget::Global(key)) => Some(key.clone()),
                _ => None,
            };
            let declared = target_key.as_ref().and_then(|key| self.type_generics(key));
            if let (Some(key), Some((_, declared))) = (target_key, declared) {
                let written: Vec<Option<NodeKey>> = target
                    .arguments
                    .iter()
                    .map(|argument| self.impl_parameter_named(module, implementation, argument))
                    .collect();
                let distinct: BTreeSet<NodeKey> = written.iter().flatten().copied().collect();
                if !declared.is_empty()
                    && (written.len() != declared.len() || distinct.len() != declared.len())
                {
                    let names: Vec<&str> = declared
                        .iter()
                        .map(|parameter| parameter.name.as_str())
                        .collect();
                    let names = names.join(", ");
                    self.error(
                        "T0054",
                        format!(
                            "an inherent impl of `{name}` gives every `{name}` its methods, so it names the type's parameters: `impl<{names}> {name}<{names}>`; to give `{}` methods of its own, implement a trait for it",
                            target.written(),
                            name = key.name,
                        ),
                        module.source.range(target.span),
                    );
                    return false;
                }
            }
        }
        let mut mentioned = BTreeSet::new();
        self.mentioned_parameters(module, target, &mut mentioned);
        if let Some(trait_ref) = &implementation.trait_ref {
            for argument in &trait_ref.arguments {
                self.mentioned_parameters(module, argument, &mut mentioned);
            }
        }
        let mut valid = true;
        for parameter in &implementation.type_parameters {
            if !mentioned.contains(&module.key(parameter.id)) {
                self.error(
                    "T0055",
                    format!(
                        "impl parameter `{}` appears in neither the impl's type nor its trait's arguments, so no use of the impl fixes it; remove it",
                        parameter.name
                    ),
                    module.source.range(parameter.span),
                );
                valid = false;
            }
        }
        valid
    }

    /// The impl parameter `argument` names on its own, as in `Pair<T>`.
    fn impl_parameter_named(
        &self,
        module: &ResolvedModule,
        implementation: &ImplDeclaration,
        argument: &TypeExpression,
    ) -> Option<NodeKey> {
        if argument.path.len() != 1
            || !argument.arguments.is_empty()
            || !argument.references.is_empty()
        {
            return None;
        }
        match self.references.get(&module.key(argument.id)) {
            Some(ReferenceTarget::Local { node, .. })
                if implementation
                    .type_parameters
                    .iter()
                    .any(|parameter| module.key(parameter.id) == *node) =>
            {
                Some(*node)
            }
            _ => None,
        }
    }

    /// Adds the type parameters `expression` names anywhere inside it.
    fn mentioned_parameters(
        &self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        mentioned: &mut BTreeSet<NodeKey>,
    ) {
        if let Some(ReferenceTarget::Local { node, .. }) =
            self.references.get(&module.key(expression.id))
        {
            mentioned.insert(*node);
        }
        for argument in &expression.arguments {
            self.mentioned_parameters(module, argument, mentioned);
        }
        if let Some(callable) = &expression.callable {
            for parameter in &callable.parameters {
                self.mentioned_parameters(module, parameter, mentioned);
            }
            self.mentioned_parameters(module, &callable.result, mentioned);
        }
    }

    /// The impl methods `receiver.name(…)` may call when the rules of this
    /// item decide: a generic impl or method, a blanket impl, or impls of
    /// one trait at different arguments, told apart by the receiver. An
    /// inherent or other non-blanket method wins over a blanket one.
    /// `None` leaves the call to the plain method lookup.
    pub(crate) fn generic_impl_methods(
        &self,
        receiver: &Type,
        name: &str,
    ) -> Option<Vec<ImplMethod>> {
        let all = self.declarations.impl_methods.get(name)?;
        let receiver = self.resolve_type(receiver);
        if matches!(receiver, Type::Variable(_) | Type::Error) {
            return None;
        }
        let matching_for = |receiver: &Type| -> Vec<(ImplMethod, HashMap<NodeKey, Type>)> {
            all.iter()
                .filter_map(|method| {
                    let mut bindings = HashMap::new();
                    match_pattern(
                        &method.self_type,
                        receiver,
                        &method.impl_parameters,
                        &mut bindings,
                    )
                    .then(|| (method.clone(), bindings))
                })
                .collect()
        };
        let mut matching = matching_for(&receiver);
        // A number literal whose width no use has fixed yet takes its
        // default when it alone leaves the choice open (06 §15.09).
        if matching.len() > 1 {
            let narrowed = matching_for(&self.with_default_literals(&receiver));
            if !narrowed.is_empty() {
                matching = narrowed;
            }
        }
        if matching.iter().any(|(method, _)| !method.blanket) {
            matching.retain(|(method, _)| !method.blanket);
        }
        // Several candidates: keep those whose impl bounds hold. If none does, all stay, so the call reports T0037.
        if matching.len() > 1 {
            let holding: Vec<bool> = matching
                .iter()
                .map(|(method, bindings)| {
                    self.impl_bounds_hold(&method.impl_parameters, bindings, 0)
                })
                .collect();
            if holding.iter().any(|holds| *holds) {
                let mut holding = holding.into_iter();
                matching.retain(|_| holding.next().unwrap_or(true));
            }
        }
        let matching: Vec<ImplMethod> = matching.into_iter().map(|(method, _)| method).collect();
        // `impl String` fixes `String<A>`'s allocator: the call binds it.
        let fixes_arguments = |method: &ImplMethod| matches!(&method.self_type, Type::Named(_, arguments) if !arguments.is_empty());
        let decided = matching.iter().any(ImplMethod::generic)
            || matching.iter().any(fixes_arguments)
            || matching.iter().any(|method| method.blanket)
            || matching.len() < all.len();
        (!matching.is_empty() && decided).then_some(matching)
    }

    /// The type of a call to `method` on `receiver`: a fresh variable for
    /// each of the impl's type parameters and the method's (or the
    /// turbofish's types for the method's), the impl's target unified with
    /// the receiver. Bounds are checked with the other instantiations.
    pub(crate) fn instantiate_impl_method(
        &mut self,
        method: &ImplMethod,
        receiver: &Type,
        explicit: Option<(&[TypeExpression], &ResolvedModule)>,
        range: SourceRange,
        site: NodeKey,
    ) -> Type {
        let mut arguments: Vec<Type> = method
            .impl_parameters
            .iter()
            .map(|_| self.fresh_variable())
            .collect();
        let (declared_in, own) = method.own_parameters.clone();
        let own_arguments = match explicit {
            Some((written, module)) => {
                let written: Vec<Type> = written
                    .iter()
                    .map(|argument| self.type_from_expression(module, argument))
                    .collect();
                let count = written.len();
                match self.complete_arguments(declared_in, &own, written, None) {
                    Some(arguments) => arguments,
                    None => {
                        self.error(
                            "T0035",
                            generics::generic_arity_message(&method.name, &own, count),
                            range,
                        );
                        return Type::Error;
                    }
                }
            }
            None => own.iter().map(|_| self.fresh_variable()).collect(),
        };
        arguments.extend(own_arguments);
        let declaring = &self.project.modules[declared_in];
        let parameters: Vec<NodeKey> = method
            .impl_parameters
            .iter()
            .copied()
            .chain(own.iter().map(|parameter| declaring.key(parameter.id)))
            .collect();
        let map: HashMap<NodeKey, Type> = parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        // An inherited method instantiates the trait's default body: its
        // parameters are the trait's, given the impl's types.
        let (parameters, arguments) = match &method.inherited {
            Some(inherited) => {
                let own_count = own.len();
                let own_nodes = parameters[parameters.len() - own_count..].to_vec();
                let own_arguments = arguments[arguments.len() - own_count..].to_vec();
                inherited
                    .iter()
                    .map(|(node, ty)| (*node, substitute(ty, &map)))
                    .chain(own_nodes.into_iter().zip(own_arguments))
                    .unzip()
            }
            None => (parameters, arguments),
        };
        if !parameters.is_empty() {
            let enclosing = self.enclosing_generic();
            self.deferred
                .pending_instantiations
                .push(generics::PendingInstantiation {
                    generic: Generic::Method(method.node),
                    name: method.name.clone(),
                    written: own.len(),
                    parameters,
                    arguments,
                    range: range.clone(),
                    is_function: true,
                    site: Some(site),
                    enclosing,
                });
        }
        let self_type = substitute(&method.self_type, &map);
        let receiver = unwrap_reference_type(self.resolve_type(receiver));
        self.unify(self_type, receiver, range, "method receiver");
        substitute(&self.resolve_type(&method.ty), &map)
    }

    /// The callee type of `receiver.name(…)` through `methods`, the impl
    /// methods the receiver matches: one is instantiated; several make an
    /// overloaded call, whose type is the call's, given as `Err`.
    // `Err` holds a type as `Ok` does: boxing it would only add an
    // allocation.
    #[allow(clippy::too_many_arguments, clippy::result_large_err)]
    pub(crate) fn generic_impl_callee(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        name: &str,
        receiver: &Type,
        methods: Vec<ImplMethod>,
        explicit: Option<&[TypeExpression]>,
        arguments: &[Expression],
    ) -> Result<Type, Type> {
        let module = &self.project.modules[module_index];
        if let [method] = methods.as_slice() {
            self.record_bound_receiver(module_index, callee, method.receiver);
            // The receiver binds the impl's parameters in its trait's
            // arguments.
            let mut bindings = HashMap::new();
            match_pattern(
                &method.self_type,
                &unwrap_reference_type(self.resolve_type(receiver)),
                &method.impl_parameters,
                &mut bindings,
            );
            let candidate = Candidate {
                origin: method.origin.clone(),
                ty: Type::Error,
                receiver: method.receiver,
                via: method.via(),
                arguments: method
                    .trait_arguments
                    .iter()
                    .map(|argument| substitute(argument, &bindings))
                    .collect(),
            };
            self.record_method_call(module_index, callee, &candidate);
            let ty = self.instantiate_impl_method(
                method,
                receiver,
                explicit.map(|written| (written, module)),
                module.source.range(callee.span),
                module.key(callee.id),
            );
            // `Pair.first(&p)`: the receiver is the first argument, as
            // for a method value (03 §09.01).
            let ExpressionKind::Field { value, .. } = &callee.kind else {
                return Ok(ty);
            };
            if !self.is_type_qualifier(module, value) {
                return Ok(ty);
            }
            let owner = unwrap_reference_type(self.resolve_type(receiver));
            return Ok(super::names::with_receiver(ty, &owner, method.receiver));
        }
        if let Some(unmet) = self.unmet_impl_bounds(receiver, &methods) {
            let receiver = unwrap_reference_type(self.resolve_type(receiver));
            self.error(
                "T0037",
                format!(
                    "`{}` does not satisfy the bounds of any impl with `{name}`: {}",
                    display_type(&receiver),
                    unmet.join(", ")
                ),
                module.source.range(callee.span),
            );
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return Err(Type::Error);
        }
        let candidates = self.impl_method_candidates(&methods);
        Err(self.infer_overloaded_call(module_index, call, callee, name, candidates, arguments))
    }

    /// Each candidate's impl bounds, as `T: Show` in `Convert<str>`, when
    /// the receiver meets those of none of them; `None` when one holds.
    fn unmet_impl_bounds(&self, receiver: &Type, methods: &[ImplMethod]) -> Option<Vec<String>> {
        let receiver = unwrap_reference_type(self.resolve_type(receiver));
        let mut unmet = Vec::new();
        for method in methods {
            let mut bindings = HashMap::new();
            match_pattern(
                &method.self_type,
                &receiver,
                &method.impl_parameters,
                &mut bindings,
            );
            if self.impl_bounds_hold(&method.impl_parameters, &bindings, 0) {
                return None;
            }
            let bounds: Vec<String> = method
                .impl_parameters
                .iter()
                .filter_map(|node| {
                    let info = self.project.type_parameters.get(node)?;
                    let mut written: Vec<String> = info
                        .bounds
                        .iter()
                        .filter(|bound| crate::resolver::BUILTIN_BOUNDS.contains(&bound.as_str()))
                        .cloned()
                        .collect();
                    written.extend(
                        self.declarations
                            .parameter_bounds
                            .get(node)
                            .into_iter()
                            .flatten()
                            .map(|bound| self.bound_text(bound)),
                    );
                    (!written.is_empty()).then(|| format!("{}: {}", info.name, written.join(" + ")))
                })
                .collect();
            unmet.push(format!("`{}` in `{}`", bounds.join(", "), method.origin));
        }
        Some(unmet)
    }

    /// Several impl methods the receiver matches: each as a candidate for
    /// the overloaded call, its type parameters fresh variables.
    pub(crate) fn impl_method_candidates(&mut self, methods: &[ImplMethod]) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        for method in methods {
            let declaring = &self.project.modules[method.own_parameters.0];
            let parameters: Vec<NodeKey> = method
                .impl_parameters
                .iter()
                .copied()
                .chain(
                    method
                        .own_parameters
                        .1
                        .iter()
                        .map(|parameter| declaring.key(parameter.id)),
                )
                .collect();
            let map: HashMap<NodeKey, Type> = parameters
                .into_iter()
                .map(|node| (node, self.fresh_variable()))
                .collect();
            candidates.push(Candidate {
                origin: method.origin.clone(),
                ty: substitute(&method.ty, &map),
                receiver: method.receiver,
                via: method.via(),
                arguments: method
                    .trait_arguments
                    .iter()
                    .map(|argument| substitute(argument, &map))
                    .collect(),
            });
        }
        candidates
    }

    /// T0047 for an impl that overlaps an earlier impl of the same trait:
    /// some type matches both, and impls never specialize. Concrete impls
    /// that are equal are reported where they are compared.
    pub(crate) fn check_overlapping_impls(&mut self, impls: &[ImplRecord]) {
        for (index, later) in impls.iter().enumerate() {
            for earlier in &impls[..index] {
                if earlier.trait_key != later.trait_key
                    || (earlier.parameters.is_empty() && later.parameters.is_empty())
                    || earlier.arguments.len() != later.arguments.len()
                {
                    continue;
                }
                let parameters: BTreeSet<NodeKey> = earlier
                    .parameters
                    .iter()
                    .chain(&later.parameters)
                    .copied()
                    .collect();
                let mut bindings = HashMap::new();
                let overlapping =
                    overlap(&earlier.target, &later.target, &parameters, &mut bindings)
                        && earlier
                            .arguments
                            .iter()
                            .zip(&later.arguments)
                            .all(|(left, right)| overlap(left, right, &parameters, &mut bindings));
                if overlapping {
                    let mut diagnostic = Diagnostic::error(
                        "T0047",
                        format!(
                            "this impl of `{}` for `{}` overlaps the one for `{}`: a type could match both, and impls never specialize",
                            later.written,
                            display_type(&later.target),
                            display_type(&earlier.target)
                        ),
                        later.range.clone(),
                    );
                    diagnostic.related.push(RelatedLocation {
                        message: "the other impl is here".to_owned(),
                        range: earlier.range.clone(),
                    });
                    self.output.diagnostics.push(diagnostic);
                    break;
                }
            }
        }
    }
}

/// One checked trait impl, for the overlap check.
pub(crate) struct ImplRecord {
    pub(crate) trait_key: crate::resolver::SymbolKey,
    pub(crate) arguments: Vec<Type>,
    pub(crate) target: Type,
    pub(crate) parameters: Vec<NodeKey>,
    /// The trait as written, `Show`.
    pub(crate) written: String,
    pub(crate) range: SourceRange,
}

impl<'a> TypeChecker<'a> {
    /// `ty`, the type of the trait method `method` called through a bound,
    /// with the method's own type parameters instantiated: fresh variables,
    /// or the turbofish's types. Their bounds are checked with the other
    /// instantiations.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn instantiate_trait_method(
        &mut self,
        trait_module: usize,
        method: &Function,
        ty: Type,
        explicit: Option<(&[TypeExpression], &ResolvedModule)>,
        range: SourceRange,
        site: NodeKey,
    ) -> Type {
        let own = &method.type_parameters;
        let arguments = match explicit {
            Some((written, module)) => {
                let written: Vec<Type> = written
                    .iter()
                    .map(|argument| self.type_from_expression(module, argument))
                    .collect();
                let count = written.len();
                match self.complete_arguments(trait_module, own, written, None) {
                    Some(arguments) => arguments,
                    None => {
                        self.error(
                            "T0035",
                            generics::generic_arity_message(&method.name, own, count),
                            range,
                        );
                        return Type::Error;
                    }
                }
            }
            None => own.iter().map(|_| self.fresh_variable()).collect(),
        };
        if own.is_empty() {
            return ty;
        }
        let declaring = &self.project.modules[trait_module];
        let parameters: Vec<NodeKey> = own
            .iter()
            .map(|parameter| declaring.key(parameter.id))
            .collect();
        let map: HashMap<NodeKey, Type> = parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        let enclosing = self.enclosing_generic();
        self.deferred
            .pending_instantiations
            .push(generics::PendingInstantiation {
                generic: Generic::Method(declaring.key(method.id)),
                name: method.name.clone(),
                written: own.len(),
                parameters,
                arguments,
                range,
                is_function: true,
                site: Some(site),
                enclosing,
            });
        substitute(&ty, &map)
    }
}

impl<'a> TypeChecker<'a> {
    /// The `where` predicates on other types of `generic`: `Pair<T>: Show`.
    pub(crate) fn predicates_of(&self, generic: &Generic) -> Vec<(Type, PredicateBound)> {
        self.declarations
            .generic_nodes
            .get(generic)
            .and_then(|node| self.declarations.where_bounds.get(node))
            .cloned()
            .unwrap_or_default()
    }

    /// Whether a predicate of `enclosing`, the generic body a use is
    /// written in, says `ty` meets `bound`: inside
    /// `let f<T>(…) where Pair<T>: Show`, `Pair<T>` does.
    pub(crate) fn predicate_holds(
        &self,
        enclosing: Option<&Generic>,
        ty: &Type,
        bound: &Bound,
    ) -> bool {
        let Some(enclosing) = enclosing else {
            return false;
        };
        let ty = self.resolve_type(ty);
        self.predicates_of(enclosing)
            .iter()
            .any(|(predicate_type, predicate)| match predicate {
                PredicateBound::Trait(declared) => {
                    self.resolve_type(predicate_type) == ty
                        && declared.trait_key == bound.trait_key
                        && declared.arguments.len() == bound.arguments.len()
                        && declared
                            .arguments
                            .iter()
                            .zip(&bound.arguments)
                            .all(|(have, want)| {
                                compatible(&self.resolve_type(have), &self.resolve_type(want))
                            })
                }
                PredicateBound::Builtin(_) => false,
            })
    }

    /// The methods named `name` that the `where` predicates of the bodies
    /// being checked give `receiver`: `p.show()` inside
    /// `let f<T>(p: Pair<T>) where Pair<T>: Show`. `None` when none does.
    pub(crate) fn predicate_methods(
        &mut self,
        receiver: &Type,
        name: &str,
        range: &SourceRange,
        explicit: Option<(&[TypeExpression], &ResolvedModule)>,
        site: NodeKey,
    ) -> Option<Vec<Candidate>> {
        let receiver = self.resolve_type(receiver);
        // `type Item: Show;` bounds every projection of `Item` (01 §05.06).
        let mut bounds = self.projection_bounds(&receiver);
        bounds.extend(
            self.scope_generics()
                .iter()
                .flat_map(|generic| self.predicates_of(generic))
                .filter_map(|(ty, bound)| match bound {
                    PredicateBound::Trait(bound) if self.resolve_type(&ty) == receiver => {
                        Some(bound)
                    }
                    _ => None,
                }),
        );
        if bounds.is_empty() {
            return None;
        }
        let candidates = self.methods_of_bounds(receiver, bounds, name, range, explicit, site);
        (!candidates.is_empty()).then_some(candidates)
    }
}
