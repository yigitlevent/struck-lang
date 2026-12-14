//! Generics: type parameters, substitution (01 §05.06),
//! instantiation at each use, and the compiler-known bound `Copy`.

use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::source::SourceRange;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::*;

/// What a generic use instantiates: a top-level function or type, or a
/// generic function declared in a block.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Generic {
    Symbol(SymbolKey),
    Local(NodeKey),
    /// An impl method, by its declaration: the impl's type parameters,
    /// then the method's.
    Method(NodeKey),
}

/// One use of a generic declaration, with the type arguments it was given
/// or inferred. Checked once inference is done: every argument must be
/// known (T0003) and satisfy its parameter's bounds (T0037).
pub(crate) struct PendingInstantiation {
    pub(crate) generic: Generic,
    /// How the declaration is written in messages: `make`, `Pair`.
    pub(crate) name: String,
    pub(crate) parameters: Vec<NodeKey>,
    pub(crate) arguments: Vec<Type>,
    pub(crate) range: SourceRange,
    /// A function is called (`make::<T>()`); a type is written.
    pub(crate) is_function: bool,
    /// How many of `arguments` a turbofish writes: a method's own type
    /// parameters, after its impl's, which the receiver gives.
    pub(crate) written: usize,
    /// The name expression that uses a generic function, whose type
    /// arguments ownership reads (02 §06.01 rule 3).
    pub(crate) site: Option<NodeKey>,
    /// The innermost generic body (a function, or a type's fields) the use
    /// is written in; its arguments may name that body's type parameters.
    pub(crate) enclosing: Option<Generic>,
}

/// A generic body being checked, and its type parameters as types.
pub(crate) struct GenericScope {
    generic: Generic,
    parameters: Vec<Type>,
    /// Whether the body is a local function, which may name the type
    /// parameters of the bodies around it.
    local: bool,
}

/// How many distinct instantiations expansion records before it stops.
const INSTANTIATION_LIMIT: usize = 4096;

/// How deeply generic types may nest in an instantiation's arguments.
/// Polymorphic recursion (`f<T>` calling `f<Pair<T>>`) nests one level more
/// each time, so expansion stops there.
const INSTANTIATION_DEPTH: usize = 32;

/// One recorded use of a generic, before expansion.
struct GenericUse {
    enclosing: Option<Generic>,
    generic: Generic,
    parameters: Vec<NodeKey>,
    arguments: Vec<Type>,
    /// Where the use is written; `None` for a type reached through an
    /// argument.
    range: Option<SourceRange>,
}

/// Replaces each type parameter in `ty` that `map` names (01 §05.06). The
/// replacement is not substituted again.
pub(crate) fn substitute(ty: &Type, map: &HashMap<NodeKey, Type>) -> Type {
    if map.is_empty() {
        return ty.clone();
    }
    let all = |types: &[Type]| types.iter().map(|ty| substitute(ty, map)).collect();
    match ty {
        Type::Parameter { node, .. } => map.get(node).cloned().unwrap_or_else(|| ty.clone()),
        Type::Named(key, arguments) => Type::Named(key.clone(), all(arguments)),
        Type::Tuple(elements) => Type::Tuple(all(elements)),
        Type::Reference { mutable, target } => {
            let viewed = substitute(target, map);
            match viewed {
                // `View<str>` and `View<Slice<T>>` name `str` and
                // `Slice<T>` (02 §06.01.07): `View<T>` at `T = str` is
                // `str`, as when written.
                Type::Reference {
                    mutable: false,
                    target: inner_target,
                } if !*mutable
                    && matches!(**target, Type::Parameter { .. })
                    && is_unsized_view_target(&inner_target) =>
                {
                    Type::Reference {
                        mutable: false,
                        target: inner_target,
                    }
                }
                viewed => Type::Reference {
                    mutable: *mutable,
                    target: Box::new(viewed),
                },
            }
        }
        Type::Function(parameters, result) => {
            Type::Function(all(parameters), Box::new(substitute(result, map)))
        }
        Type::Closure {
            lambda,
            parameters,
            result,
            generics,
        } => Type::Closure {
            lambda: *lambda,
            parameters: all(parameters),
            result: Box::new(substitute(result, map)),
            generics: all(generics),
        },
        Type::DynamicFunction {
            parameters,
            result,
            effects,
            capabilities,
        } => Type::DynamicFunction {
            parameters: all(parameters),
            result: Box::new(substitute(result, map)),
            effects: *effects,
            capabilities: *capabilities,
        },
        Type::DynamicTrait { .. } => ty.map_dynamic_trait(|ty| substitute(ty, map)),
        Type::Projection {
            base,
            trait_key,
            arguments,
            associated,
        } => Type::Projection {
            base: Box::new(substitute(base, map)),
            trait_key: trait_key.clone(),
            arguments: all(arguments),
            associated: associated.clone(),
        },
        _ => ty.clone(),
    }
}

/// `str` or `Slice<T>`: what a read view of an unsized value views.
/// A view of `element`, `ViewMut` when `mutable`. A read view of a read
/// view of `str` or a slice is that view (02 §06.01.07): a loop over a
/// `Slice<str>` binds each element as a `str`.
pub(crate) fn view_of(mutable: bool, element: Type) -> Type {
    match element {
        Type::Reference {
            mutable: false,
            target,
        } if !mutable && is_unsized_view_target(&target) => Type::Reference {
            mutable: false,
            target,
        },
        element => Type::Reference {
            mutable,
            target: Box::new(element),
        },
    }
}

pub fn is_unsized_view_target(ty: &Type) -> bool {
    matches!(ty, Type::Str)
        || matches!(ty, Type::Named(key, _) if super::is_prelude_type(key, "Slice"))
}

/// Whether `ty` satisfies the compiler-known bound `bound`: `Copy` is the
/// built-in copy rule; a type parameter satisfies the bounds it declares.
pub(crate) fn satisfies_bound(ty: &Type, bound: &str, copy_types: &CopyTypes) -> bool {
    match ty {
        Type::Error | Type::Variable(_) => true,
        Type::Parameter { bounds, .. } => bounds.iter().any(|declared| {
            declared == bound
                || super::closures::NUMBER_BOUNDS.contains(&declared.as_str())
                    && matches!(bound, "Copy" | "Send" | "Sync")
        }),
        _ => match bound {
            "Copy" => is_copy_type(ty, copy_types),
            _ => false,
        },
    }
}

impl<'a> TypeChecker<'a> {
    /// The type of the type parameter declared at `node`.
    pub(crate) fn parameter_type(&self, node: NodeKey) -> Type {
        let info = self.project.type_parameters.get(&node);
        Type::Parameter {
            node,
            name: info.map(|info| info.name.clone()).unwrap_or_default(),
            bounds: info.map(|info| info.bounds.clone()).unwrap_or_default(),
        }
    }

    /// A declared type's type parameters and the module that declares them;
    /// a variant's are its union's.
    pub(crate) fn type_generics(&self, key: &SymbolKey) -> Option<(usize, Vec<TypeParameter>)> {
        let key = if key.kind == SymbolKind::Variant {
            self.variant_parent_key(key)?
        } else {
            key.clone()
        };
        let (module_index, declaration) = self.declarations.type_definitions.get(&key)?;
        Some((*module_index, declaration.type_parameters.clone()))
    }

    /// `T ↦ argument` for each type parameter of `key`.
    pub(crate) fn type_substitution(
        &self,
        key: &SymbolKey,
        arguments: &[Type],
    ) -> HashMap<NodeKey, Type> {
        let Some((module_index, parameters)) = self.type_generics(key) else {
            return HashMap::new();
        };
        let module = &self.project.modules[module_index];
        parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, argument)| (module.key(parameter.id), argument.clone()))
            .collect()
    }

    /// The type a declaration writes (a field type, a default), converted
    /// once, so its diagnostics are reported once and only where it is
    /// written. It may name the declaration's own type parameters.
    pub(crate) fn declared_type(
        &mut self,
        module_index: usize,
        expression: &TypeExpression,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let key = module.key(expression.id);
        if let Some(ty) = self.declarations.declared_types.get(&key) {
            return ty.clone();
        }
        let ty = self.type_from_expression(module, expression);
        self.declarations.declared_types.insert(key, ty.clone());
        ty
    }

    /// `key` with a fresh variable for each of its type parameters, for a
    /// use that leaves them to inference (`Pair { … }`, `Maybe.Nothing`).
    pub(crate) fn instantiate_named(&mut self, key: &SymbolKey, range: SourceRange) -> Type {
        if self.declarations.aliases.contains_key(key) {
            return self.instantiate_alias(key);
        }
        let Some((module_index, parameters)) = self.type_generics(key) else {
            return Type::Named(key.clone(), Vec::new());
        };
        if parameters.is_empty() {
            return Type::Named(key.clone(), Vec::new());
        }
        let module = &self.project.modules[module_index];
        let nodes: Vec<NodeKey> = parameters
            .iter()
            .map(|parameter| module.key(parameter.id))
            .collect();
        let arguments: Vec<Type> = nodes.iter().map(|_| self.fresh_variable()).collect();
        let owner = self.variant_parent_key(key).unwrap_or_else(|| key.clone());
        self.deferred
            .pending_instantiations
            .push(PendingInstantiation {
                generic: Generic::Symbol(owner.clone()),
                name: owner.name.clone(),
                parameters: nodes,
                arguments: arguments.clone(),
                range,
                is_function: false,
                written: arguments.len(),
                site: None,
                enclosing: self.enclosing_generic(),
            });
        Type::Named(key.clone(), arguments)
    }

    /// `Pair<i32>` written in a type: its arguments converted, missing ones
    /// taken from defaults. A wrong count is T0035.
    pub(crate) fn named_type_from_expression(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        key: SymbolKey,
    ) -> Type {
        // `Box<dyn Fn(A) -> R>` and `Box<dyn Trait>` own a value of any size.
        let boxed = super::is_box(&key);
        // `Array<T, N>`'s `N` is a literal, and only it takes one (02 §07.03).
        let array = super::is_prelude_type(&key, "Array");
        if array && expression.arguments.len() == 1 {
            self.error(
                "T0062",
                "`Array<T, N>` needs its length, a `usize` literal: `Array<f32, 4>`",
                module.source.range(expression.span),
            );
            return Type::Error;
        }
        let written: Vec<Type> = expression
            .arguments
            .iter()
            .enumerate()
            .map(|(index, argument)| match &argument.callable {
                None if array && index == 1 => match argument.constant {
                    Some(length) => Type::Length(length),
                    // The prelude's own impls name the length `N`.
                    None if module.module_path == [crate::project::PRELUDE_MODULE] => {
                        self.type_from_expression(module, argument)
                    }
                    None => {
                        self.error(
                            "T0062",
                            "an `Array`'s length is a `usize` literal, as in `Array<f32, 4>`",
                            module.source.range(argument.span),
                        );
                        Type::Error
                    }
                },
                // Only the boxed value may be a `dyn`; `A` is a plain type.
                Some(callable) if boxed && index == 0 => {
                    self.callable_type(module, argument, callable, true)
                }
                None if boxed && index == 0 && argument.dynamic => {
                    self.dynamic_trait_type(module, argument, true)
                }
                _ => self.type_from_expression(module, argument),
            })
            .collect();
        let (declared_in, parameters) = self.type_generics(&key).unwrap_or_default();
        let Some(arguments) = self.complete_arguments(declared_in, &parameters, written, None)
        else {
            self.error(
                "T0035",
                generic_arity_message(&key.name, &parameters, expression.arguments.len()),
                module.source.range(expression.span),
            );
            return Type::Error;
        };
        if !parameters.is_empty() {
            let declaring = &self.project.modules[declared_in];
            // A variant instantiates its union (`Maybe.Some<i32>` is `Maybe<i32>`).
            let owner = self.variant_parent_key(&key).unwrap_or_else(|| key.clone());
            self.deferred
                .pending_instantiations
                .push(PendingInstantiation {
                    generic: Generic::Symbol(owner.clone()),
                    name: owner.name.clone(),
                    parameters: parameters
                        .iter()
                        .map(|parameter| declaring.key(parameter.id))
                        .collect(),
                    arguments: arguments.clone(),
                    range: module.source.range(expression.span),
                    is_function: false,
                    written: arguments.len(),
                    site: None,
                    enclosing: self.enclosing_generic(),
                });
        }
        Type::Named(key, arguments)
    }

    /// The written arguments followed by the defaults of the parameters they
    /// leave out (01 §05.06); `None` when there are too many, or a left-out
    /// parameter has no default. A default may name earlier parameters,
    /// and a trait's may name `Self` (`trait Add<Rhs = Self>`): `this_type`
    /// gives the trait's node and the type `Self` stands for.
    pub(crate) fn complete_arguments(
        &mut self,
        declared_in: usize,
        parameters: &[TypeParameter],
        written: Vec<Type>,
        this_type: Option<(NodeKey, Type)>,
    ) -> Option<Vec<Type>> {
        if written.len() > parameters.len() {
            return None;
        }
        let module = &self.project.modules[declared_in];
        let mut arguments = written;
        let mut map: HashMap<NodeKey, Type> = parameters
            .iter()
            .zip(&arguments)
            .map(|(parameter, argument)| (module.key(parameter.id), argument.clone()))
            .collect();
        map.extend(this_type);
        for parameter in &parameters[arguments.len()..] {
            let default = parameter.default.as_ref()?;
            let ty = substitute(&self.declared_type(declared_in, default), &map);
            map.insert(module.key(parameter.id), ty.clone());
            arguments.push(ty);
        }
        Some(arguments)
    }

    /// The type of a use of a generic function: its signature with a fresh
    /// variable, or an explicit argument, for each type parameter.
    pub(crate) fn instantiate_function(
        &mut self,
        generic: Generic,
        ty: Type,
        explicit: Option<(&[TypeExpression], &ResolvedModule)>,
        range: SourceRange,
        site: NodeKey,
    ) -> Type {
        let Some((declared_in, parameters)) = self.function_generics(&generic) else {
            if let Some((written, _)) = explicit {
                if !written.is_empty() {
                    self.error(
                        "T0035",
                        format!(
                            "`{}` takes no type arguments, but {} were given",
                            self.generic_name(&generic),
                            written.len()
                        ),
                        range,
                    );
                    return Type::Error;
                }
            }
            return ty;
        };
        let name = self.generic_name(&generic);
        let arguments = match explicit {
            Some((written, module)) => {
                let written: Vec<Type> = written
                    .iter()
                    .map(|argument| self.type_from_expression(module, argument))
                    .collect();
                let count = written.len();
                match self.complete_arguments(declared_in, &parameters, written, None) {
                    Some(arguments) => arguments,
                    None => {
                        self.error(
                            "T0035",
                            generic_arity_message(&name, &parameters, count),
                            range,
                        );
                        return Type::Error;
                    }
                }
            }
            None => parameters.iter().map(|_| self.fresh_variable()).collect(),
        };
        let declaring = &self.project.modules[declared_in];
        let nodes: Vec<NodeKey> = parameters
            .iter()
            .map(|parameter| declaring.key(parameter.id))
            .collect();
        let map: HashMap<NodeKey, Type> = nodes
            .iter()
            .cloned()
            .zip(arguments.iter().cloned())
            .collect();
        self.deferred
            .pending_instantiations
            .push(PendingInstantiation {
                generic,
                name,
                parameters: nodes,
                written: arguments.len(),
                arguments,
                range,
                is_function: true,
                site: Some(site),
                enclosing: self.enclosing_generic(),
            });
        substitute(&self.resolve_type(&ty), &map)
    }

    fn function_generics(&self, generic: &Generic) -> Option<(usize, Vec<TypeParameter>)> {
        self.declarations
            .generic_functions
            .get(generic)
            .filter(|(_, parameters)| !parameters.is_empty())
            .cloned()
    }

    fn generic_name(&self, generic: &Generic) -> String {
        match generic {
            Generic::Symbol(key) => key.name.clone(),
            Generic::Method(_) => String::new(),
            Generic::Local(node) => self
                .project
                .references
                .iter()
                .find(|reference| {
                    matches!(&reference.target, ReferenceTarget::Local { node: declared, .. } if declared == node)
                })
                .map(|reference| reference.name.clone())
                .unwrap_or_default(),
        }
    }

    /// After inference: each instantiation's arguments must be known
    /// (T0003, naming the turbofish) and satisfy their bounds (T0037).
    /// Starts checking the body of `generic` (a generic function, or a
    /// generic type's fields). `false`, and nothing to leave, when it has no
    /// type parameters.
    pub(crate) fn enter_generic(
        &mut self,
        generic: Generic,
        module_index: usize,
        parameters: &[TypeParameter],
        local: bool,
    ) -> bool {
        if parameters.is_empty() {
            return false;
        }
        let module = &self.project.modules[module_index];
        let parameters = parameters
            .iter()
            .map(|parameter| self.parameter_type(module.key(parameter.id)))
            .collect();
        self.state.generic_scopes.push(GenericScope {
            generic,
            parameters,
            local,
        });
        true
    }

    pub(crate) fn leave_generic(&mut self, entered: bool) {
        if entered {
            self.state.generic_scopes.pop();
        }
    }

    /// The generic bodies being checked, outermost first.
    pub(crate) fn scope_generics(&self) -> Vec<Generic> {
        self.state
            .generic_scopes
            .iter()
            .map(|scope| scope.generic.clone())
            .collect()
    }

    pub(crate) fn enclosing_generic(&self) -> Option<Generic> {
        self.state
            .generic_scopes
            .last()
            .map(|scope| scope.generic.clone())
    }

    /// The type parameters of the generic bodies a lambda is written in,
    /// outermost first: the bodies a local function sees, and the nearest
    /// non-local one.
    pub(crate) fn enclosing_generic_arguments(&self) -> Vec<Type> {
        let start = self
            .state
            .generic_scopes
            .iter()
            .rposition(|scope| !scope.local)
            .unwrap_or(0);
        self.state.generic_scopes[start..]
            .iter()
            .flat_map(|scope| scope.parameters.iter().cloned())
            .collect()
    }

    pub(crate) fn check_instantiations(&mut self) {
        let mut uses = Vec::new();
        for pending in std::mem::take(&mut self.deferred.pending_instantiations) {
            let arguments: Vec<Type> = pending
                .arguments
                .iter()
                .map(|argument| self.resolve_type(argument))
                .collect();
            if arguments.iter().any(contains_unresolved_variable) {
                // One report per ambiguity: a later instantiation that only
                // waits on variables already reported is not reported again.
                let mut variables = BTreeSet::new();
                for argument in &arguments {
                    super::unresolved_variables(argument, &mut variables);
                }
                if variables.is_subset(&self.state.ambiguous_variables) {
                    continue;
                }
                self.state.ambiguous_variables.extend(variables);
                let placeholders = vec!["_"; pending.written].join(", ");
                let message = if pending.is_function {
                    format!(
                        "cannot infer the type arguments of `{}`; write them with the turbofish: `{}::<{placeholders}>(…)`",
                        pending.name, pending.name
                    )
                } else {
                    format!(
                        "cannot infer the type arguments of `{}`; give the value a type: `{}<{placeholders}>`",
                        pending.name, pending.name
                    )
                };
                self.error("T0003", message, pending.range.clone());
                continue;
            }
            // User types can't hold references (02 §06.01 rule 5); the
            // prelude's `Option`, `Result` and `Box` are compiler-known.
            let user_type = match &pending.generic {
                Generic::Symbol(key) => {
                    !pending.is_function && key.module != [crate::project::PRELUDE_MODULE]
                }
                Generic::Local(_) | Generic::Method(_) => false,
            };
            if user_type && arguments.iter().any(holds_reference) {
                self.error(
                    "T0024",
                    format!(
                        "`{}` is a user type, and user types can't hold references; only compiler-known types such as `Option` can",
                        pending.name
                    ),
                    pending.range.clone(),
                );
            } else if user_type && arguments.iter().any(holds_borrow) {
                // A closure holds only the views it captures, known once
                // the capture kinds are final.
                self.deferred.closure_type_arguments.push((
                    pending.name.clone(),
                    pending.range.clone(),
                    arguments.clone(),
                ));
            }
            if let Some(site) = pending.site {
                self.output.type_arguments.insert(
                    site,
                    pending
                        .parameters
                        .iter()
                        .copied()
                        .zip(arguments.iter().cloned())
                        .collect(),
                );
            }
            for (node, argument) in pending.parameters.iter().zip(&arguments) {
                let Some(info) = self.project.type_parameters.get(node) else {
                    continue;
                };
                let builtin: Vec<String> = info
                    .bounds
                    .iter()
                    .filter(|bound| crate::resolver::BUILTIN_BOUNDS.contains(&bound.as_str()))
                    .cloned()
                    .collect();
                let parameter_name = info.name.clone();
                for bound in &builtin {
                    // `Send` and `Sync` (03 §10.01): T0079 with the part
                    // that lacks it; a closure's once its captures are final.
                    if let Some(capability) = super::threads::Capability::of_bound(bound) {
                        let needed_by = format!(
                            "the bound `{parameter_name}: {bound}` of `{}`",
                            pending.name
                        );
                        let resolved = self.resolve_type(argument);
                        if super::threads::holds_closure(&resolved) {
                            self.deferred.pending_capability_checks.push(
                                super::threads::PendingCapabilityCheck {
                                    ty: resolved,
                                    capability,
                                    needed_by,
                                    range: pending.range.clone(),
                                },
                            );
                        } else if let Err(reasons) = self.capability(&resolved, capability) {
                            let message = self
                                .thread_safety_message(&resolved, capability, &needed_by, &reasons);
                            self.error("T0079", message, pending.range.clone());
                        }
                        continue;
                    }
                    if !satisfies_bound(argument, bound, &self.declarations.copy_types) {
                        self.error(
                            "T0037",
                            format!(
                                "`{}` does not satisfy the bound `{}: {bound}` of `{}`",
                                display_type(argument),
                                info.name,
                                pending.name
                            ),
                            pending.range.clone(),
                        );
                    }
                }
            }
            // Trait bounds, which may name other parameters.
            let map: HashMap<NodeKey, Type> = pending
                .parameters
                .iter()
                .copied()
                .zip(arguments.iter().cloned())
                .collect();
            for (node, argument) in pending.parameters.iter().zip(&arguments) {
                let Some(name) = self
                    .project
                    .type_parameters
                    .get(node)
                    .map(|info| info.name.clone())
                else {
                    continue;
                };
                if let Some((parameters, result)) = self.declarations.fn_bounds.get(node).cloned() {
                    let bound = (
                        parameters.iter().map(|ty| substitute(ty, &map)).collect(),
                        substitute(&result, &map),
                    );
                    if !self.satisfies_fn_bound(argument, &bound) {
                        let bound = (
                            bound.0.iter().map(|ty| self.resolve_type(ty)).collect(),
                            self.resolve_type(&bound.1),
                        );
                        self.error(
                            "T0037",
                            format!(
                                "`{}` does not satisfy the bound `{name}: {}` of `{}`",
                                display_type(argument),
                                super::fn_bounds::fn_bound_text(&bound),
                                pending.name
                            ),
                            pending.range.clone(),
                        );
                    }
                }
                let bounds = self
                    .declarations
                    .parameter_bounds
                    .get(node)
                    .cloned()
                    .unwrap_or_default();
                for bound in bounds {
                    let bound = super::bounds::substitute_bound(&bound, &map);
                    if !self.satisfies_trait_bound(argument, &bound)
                        && !self.predicate_holds(pending.enclosing.as_ref(), argument, &bound)
                    {
                        self.error(
                            "T0037",
                            format!(
                                "`{}` does not satisfy the bound `{name}: {}` of `{}`{}",
                                display_type(argument),
                                self.bound_text(&bound),
                                pending.name,
                                self.derived_bound_note(argument, &bound.trait_key)
                            ),
                            pending.range.clone(),
                        );
                    }
                }
            }
            // `where Pair<T>: Show`.
            for (ty, bound) in self.predicates_of(&pending.generic) {
                let actual = self.resolve_type(&substitute(&ty, &map));
                let (holds, text, note) = match &bound {
                    super::bounds::PredicateBound::Trait(bound) => {
                        let bound = super::bounds::substitute_bound(bound, &map);
                        (
                            self.satisfies_trait_bound(&actual, &bound)
                                || self.predicate_holds(
                                    pending.enclosing.as_ref(),
                                    &actual,
                                    &bound,
                                ),
                            self.bound_text(&bound),
                            self.derived_bound_note(&actual, &bound.trait_key),
                        )
                    }
                    super::bounds::PredicateBound::Builtin(name) => (
                        self.satisfies_builtin_bound(&actual, name),
                        name.clone(),
                        String::new(),
                    ),
                };
                if !holds {
                    self.error(
                        "T0037",
                        format!(
                            "`{}` does not satisfy the bound `{}: {text}` of `{}`{note}",
                            display_type(&actual),
                            display_type(&ty),
                            pending.name
                        ),
                        pending.range.clone(),
                    );
                }
            }
            uses.push(GenericUse {
                enclosing: pending.enclosing,
                generic: pending.generic,
                parameters: pending.parameters,
                arguments,
                range: Some(pending.range),
            });
        }
        self.expand_instantiations(uses);
    }

    /// Records every instantiation the program reaches: the
    /// concrete uses outside generic bodies, then, for each instantiation
    /// of a body, the uses written in it with that instantiation's
    /// arguments in place of its type parameters, until nothing new
    /// appears. A generic type in a recorded argument (`Pair<i32>` in
    /// `id::<Pair<i32>>`) is recorded too. Uses that still name a type
    /// parameter are not instantiations and are left out.
    fn expand_instantiations(&mut self, uses: Vec<GenericUse>) {
        let mut inside: BTreeMap<Generic, Vec<GenericUse>> = BTreeMap::new();
        let mut pending: Vec<(GenericUse, HashMap<NodeKey, Type>)> = Vec::new();
        for generic_use in uses {
            match &generic_use.enclosing {
                Some(enclosing) => inside
                    .entry(enclosing.clone())
                    .or_default()
                    .push(generic_use),
                None => pending.push((generic_use, HashMap::new())),
            }
        }
        // Reverse, so the worklist (a stack) visits uses in source order.
        pending.reverse();
        let mut seen: BTreeSet<(Generic, Vec<(NodeKey, Type)>)> = BTreeSet::new();
        let mut reported = BTreeSet::new();
        while let Some((generic_use, environment)) = pending.pop() {
            if self.output.instantiations.len() >= INSTANTIATION_LIMIT {
                break;
            }
            let arguments: Vec<Type> = generic_use
                .arguments
                .iter()
                .map(|argument| substitute(argument, &environment))
                .collect();
            if arguments.iter().any(names_parameter) {
                continue;
            }
            if arguments
                .iter()
                .any(|argument| type_depth(argument) > INSTANTIATION_DEPTH)
            {
                self.report_growing_use(&generic_use, &environment, &mut reported);
                continue;
            }
            // A generic type inside an argument is instantiated too; the
            // types inside it are reached when it is.
            for (key, nested) in arguments.iter().flat_map(named_arguments) {
                if let Some(nested) = self.type_use(&key, nested) {
                    let recorded = self.output.instantiations.contains(&Instantiation {
                        generic: nested.generic.clone(),
                        arguments: nested.arguments.clone(),
                    });
                    if !recorded {
                        pending.push((nested, HashMap::new()));
                    }
                }
            }
            // A local generic function sees the bodies around it.
            let mut body = if matches!(generic_use.generic, Generic::Local(_)) {
                environment
            } else {
                HashMap::new()
            };
            body.extend(
                generic_use
                    .parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned()),
            );
            self.output.instantiations.insert(Instantiation {
                generic: generic_use.generic.clone(),
                arguments,
            });
            let mut key: Vec<(NodeKey, Type)> = body.clone().into_iter().collect();
            key.sort();
            if !seen.insert((generic_use.generic.clone(), key)) {
                continue;
            }
            for inner in inside.get(&generic_use.generic).into_iter().flatten() {
                pending.push((
                    GenericUse {
                        enclosing: None,
                        generic: inner.generic.clone(),
                        parameters: inner.parameters.clone(),
                        arguments: inner.arguments.clone(),
                        range: inner.range.clone(),
                    },
                    body.clone(),
                ));
            }
        }
    }

    /// The use of generic type `key` with `arguments`, written in no body.
    fn type_use(&self, key: &SymbolKey, arguments: Vec<Type>) -> Option<GenericUse> {
        let (module_index, parameters) = self.type_generics(key)?;
        if parameters.is_empty() {
            return None;
        }
        let module = &self.project.modules[module_index];
        let owner = self.variant_parent_key(key).unwrap_or_else(|| key.clone());
        Some(GenericUse {
            enclosing: None,
            generic: Generic::Symbol(owner),
            parameters: parameters
                .iter()
                .map(|parameter| module.key(parameter.id))
                .collect(),
            arguments,
            range: None,
        })
    }

    /// Reports a use whose instantiations nest deeper than
    /// `INSTANTIATION_DEPTH`: polymorphic recursion, which has no end of
    /// instantiations to lower. It names the
    /// written argument that grows, once per use.
    fn report_growing_use(
        &mut self,
        generic_use: &GenericUse,
        environment: &HashMap<NodeKey, Type>,
        reported: &mut BTreeSet<(String, u32, u32)>,
    ) {
        let Some(range) = &generic_use.range else {
            return;
        };
        if !reported.insert((range.path.clone(), range.start_byte, range.end_byte)) {
            return;
        }
        let growing = generic_use
            .parameters
            .iter()
            .zip(&generic_use.arguments)
            .find(|(_, argument)| {
                type_depth(&substitute(argument, environment)) > INSTANTIATION_DEPTH
            });
        let Some((parameter, argument)) = growing else {
            return;
        };
        let parameter = self
            .project
            .type_parameters
            .get(parameter)
            .map(|info| info.name.clone())
            .unwrap_or_default();
        let name = self.generic_name(&generic_use.generic);
        self.error(
            "T0071",
            format!(
                "`{name}` is instantiated with `{}` for `{parameter}` inside itself, so its instantiations never end (polymorphic recursion); keep the type arguments of a recursive call the same",
                display_type(argument)
            ),
            range.clone(),
        );
    }
}

/// One instantiation of a generic declaration with the arguments it was
/// used with. Arguments may name the type parameters of an
/// enclosing generic declaration.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Instantiation {
    pub generic: Generic,
    pub arguments: Vec<Type>,
}

/// How deeply named types nest in `ty`: `i32` is 0, `Pair<i32>` is 1.
fn type_depth(ty: &Type) -> usize {
    match ty {
        Type::Named(_, arguments) => 1 + arguments.iter().map(type_depth).max().unwrap_or(0),
        Type::Tuple(elements) => elements.iter().map(type_depth).max().unwrap_or(0),
        Type::Reference { target, .. } => type_depth(target),
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        }
        | Type::DynamicFunction {
            parameters, result, ..
        } => parameters
            .iter()
            .chain([&**result])
            .map(type_depth)
            .max()
            .unwrap_or(0),
        Type::DynamicTrait { .. } => ty
            .dynamic_trait_types()
            .into_iter()
            .map(type_depth)
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

/// Whether `ty` names a type parameter anywhere.
fn names_parameter(ty: &Type) -> bool {
    match ty {
        Type::Parameter { .. } => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(names_parameter),
        Type::Reference { target, .. } => names_parameter(target),
        Type::Function(parameters, result)
        | Type::DynamicFunction {
            parameters, result, ..
        } => parameters.iter().any(names_parameter) || names_parameter(result),
        Type::Closure {
            parameters,
            result,
            generics,
            ..
        } => {
            parameters.iter().any(names_parameter)
                || names_parameter(result)
                || generics.iter().any(names_parameter)
        }
        Type::DynamicTrait { .. } => ty.dynamic_trait_types().into_iter().any(names_parameter),
        _ => false,
    }
}

/// The outermost generic named types in `ty`, with their arguments:
/// `Wrap<Pair<i32>>` in `&Wrap<Pair<i32>>`.
fn named_arguments(ty: &Type) -> Vec<(SymbolKey, Vec<Type>)> {
    let mut found = Vec::new();
    let mut stack = vec![ty];
    while let Some(ty) = stack.pop() {
        match ty {
            Type::Named(key, arguments) if !arguments.is_empty() => {
                found.push((key.clone(), arguments.clone()));
            }
            Type::Reference { target, .. } => stack.push(target),
            Type::Tuple(elements) => stack.extend(elements.iter().rev()),
            Type::Function(parameters, result)
            | Type::Closure {
                parameters, result, ..
            }
            | Type::DynamicFunction {
                parameters, result, ..
            } => {
                stack.push(result);
                stack.extend(parameters.iter().rev());
            }
            _ => {}
        }
    }
    found
}

/// Whether a value of `ty` may hold a borrow: a reference, or a closure,
/// which holds what it captures.
/// Whether `ty` is or holds a reference, closures aside.
fn holds_reference(ty: &Type) -> bool {
    match ty {
        Type::Reference { .. } => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(holds_reference),
        _ => false,
    }
}

pub(crate) fn holds_borrow(ty: &Type) -> bool {
    match ty {
        Type::Reference { .. } | Type::Closure { .. } => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(holds_borrow),
        _ => false,
    }
}

pub(crate) fn generic_arity_message(
    name: &str,
    parameters: &[TypeParameter],
    given: usize,
) -> String {
    let required = parameters
        .iter()
        .filter(|parameter| parameter.default.is_none())
        .count();
    let expected = match (required, parameters.len()) {
        (_, 0) => "no type arguments".to_owned(),
        (required, all) if required == all => format!("{all} type argument(s)"),
        (required, all) => format!("{required} to {all} type arguments"),
    };
    format!("`{name}` takes {expected}, but {given} were given")
}
