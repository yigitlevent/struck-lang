use crate::resolver::{ResolvedModule, SymbolKey, SymbolKind};

use super::threads::callable_parameters;
use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::source::{SourceRange, Span};

impl<'a> TypeChecker<'a> {
    /// An ordered comparison needs numbers, or a type with `Ord`: an impl,
    /// or a type parameter bounded by it (T0036 without it, T0051 for a
    /// type without the impl).
    pub(crate) fn require_ordered(&mut self, ty: &Type, module: &ResolvedModule, span: Span) {
        let mut resolved = self.resolve_type(ty);
        // A borrowed operand compares as its value (01 §05.04.02).
        while let Type::Reference { target, .. } = resolved {
            resolved = self.resolve_type(&target);
        }
        if resolved == Type::Bool {
            return;
        }
        if !operators::takes_operator_traits(&resolved) && !matches!(resolved, Type::Tuple(_)) {
            return self.require_numeric(&resolved, module, span, "ordered comparison");
        }
        if self.has_operator(&resolved, "Ord") {
            return;
        }
        let range = module.source.range(span);
        match resolved {
            Type::Parameter { name, .. } => self.error(
                "T0036",
                format!(
                    "an ordered comparison needs `{name}` to be ordered; add the bound `{name}: Ord`"
                ),
                range,
            ),
            other => {
                let message = self.missing_trait_message(&other, "Ord", "<");
                self.error("T0051", message, range)
            }
        }
    }

    pub(crate) fn require_numeric(
        &mut self,
        ty: &Type,
        module: &ResolvedModule,
        span: Span,
        context: &str,
    ) {
        let resolved = self.resolve_type(ty);
        match resolved {
            Type::Error => {}
            Type::Variable(_) => self.deferred.numeric_constraints.push(NumericConstraint {
                ty: ty.clone(),
                range: module.source.range(span),
                context: context.to_owned(),
                integer: false,
            }),
            ty if is_numeric(&ty) => {}
            HALF => self.half_operand(context, module.source.range(span)),
            ty => self.error(
                "T0019",
                format!(
                    "{context} requires a numeric type, found `{}`",
                    display_type(&ty)
                ),
                module.source.range(span),
            ),
        }
    }

    /// An `f16` as an operand: it stores a float and does no arithmetic and
    /// no comparison (06 §15.09.06).
    pub(crate) fn half_operand(&mut self, context: &str, range: SourceRange) {
        self.error(
            "T0019",
            format!(
                "{context} requires a numeric type, and `f16` only stores a float; convert it with `f32.from` first"
            ),
            range,
        );
    }

    /// The one type of the branches of an `if` or `match` used as
    /// a value. Variants of one union meet at the union: `A.None` and
    /// `A.Some {…}` join as `A<T>`. Only here, so an
    /// assignment never turns a variant-typed place into its union.
    pub(crate) fn join_branches(
        &mut self,
        types: Vec<Type>,
        range: SourceRange,
        context: &str,
    ) -> Type {
        let resolved: Vec<Type> = types.iter().map(|ty| self.resolve_type(ty)).collect();
        let mut keys: Vec<&SymbolKey> = resolved
            .iter()
            .filter_map(|ty| match ty {
                Type::Named(key, _) => Some(key),
                _ => None,
            })
            .collect();
        keys.dedup();
        let types = if keys.len() > 1 {
            resolved.iter().map(|ty| self.variant_union(ty)).collect()
        } else {
            resolved
        };
        let mut types = types.into_iter();
        let first = types.next().unwrap_or(Type::Unit);
        types.fold(first, |joined, ty| {
            self.unify(joined, ty, range.clone(), context)
        })
    }

    /// The branches' types once a view met beside a value is read: a
    /// choice between `View<T>` and `T` has type `T`, for a `Copy` `T`
    /// (02 §06.01.07 rule 2). `values` are the branches' value
    /// expressions. A view of a value that isn't `Copy` beside the value
    /// is T0002, and its branch an error.
    pub(crate) fn read_view_branches(
        &mut self,
        module_index: usize,
        types: Vec<Type>,
        values: &[Option<&Expression>],
    ) -> Vec<Type> {
        let is_view = |this: &Self, ty: &Type| {
            matches!(
                this.resolve_type(ty),
                Type::Reference { mutable: false, .. }
            )
        };
        let is_value = |this: &Self, ty: &Type| match this.resolve_type(ty) {
            Type::Error | Type::Never | Type::Reference { .. } => false,
            Type::Variable(id) => this.deferred.literal_variables.contains_key(&id),
            _ => true,
        };
        if !types.iter().any(|ty| is_value(self, ty)) || !types.iter().any(|ty| is_view(self, ty)) {
            return types;
        }
        let module = &self.project.modules[module_index];
        let mut read = Vec::with_capacity(types.len());
        for (ty, value) in types.into_iter().zip(values) {
            match value {
                Some(value) if is_view(self, &ty) => {
                    if self.read_chain(&ty).is_some() {
                        read.push(self.read_operand(module_index, value, ty));
                    } else {
                        let text = module.source.slice(value.span).unwrap_or("the view");
                        self.error(
                            "T0002",
                            format!(
                                "this branch is a view of `{}` and another is a value: write `{text}.clone()`, or give every branch a view",
                                display_type(&self.looked_through(&ty))
                            ),
                            module.source.range(value.span),
                        );
                        read.push(Type::Error);
                    }
                }
                _ => read.push(ty),
            }
        }
        read
    }

    /// The union a variant's value belongs to, with the same arguments;
    /// any other type unchanged.
    pub(crate) fn variant_union(&self, ty: &Type) -> Type {
        match self.resolve_type(ty) {
            Type::Named(key, arguments) => match self.variant_parent_key(&key) {
                Some(parent) => Type::Named(parent, arguments),
                None => Type::Named(key, arguments),
            },
            other => other,
        }
    }

    /// Records a closure or function value becoming a `dyn Fn`, or a value
    /// becoming a `dyn Trait`, whose effects the effects pass checks
    /// against the `dyn`'s.
    fn record_dynamic_coercion(&mut self, left: &Type, right: &Type, range: &SourceRange) {
        let Some(node) = self.state.coerced_expression else {
            return;
        };
        let owned = self.state.unify_borrowed == 0;
        if let (target @ Type::DynamicTrait { effects, .. }, source)
        | (source, target @ Type::DynamicTrait { effects, .. }) = (left, right)
        {
            if !matches!(
                source,
                Type::DynamicTrait { .. } | Type::Variable(_) | Type::Error | Type::Never
            ) && !self
                .output
                .dynamic_coercions
                .iter()
                .any(|coercion| coercion.node == node)
            {
                self.output.dynamic_coercions.push(DynamicCoercion {
                    node,
                    range: range.clone(),
                    source: source.clone(),
                    target: target.clone(),
                    effects: *effects,
                    callable: false,
                    owned,
                });
            }
            return;
        }
        let (source, target, effects, arity) = match (left, right) {
            (
                target @ Type::DynamicFunction {
                    effects,
                    parameters,
                    ..
                },
                source,
            )
            | (
                source,
                target @ Type::DynamicFunction {
                    effects,
                    parameters,
                    ..
                },
            ) => (source, target, effects, parameters.len()),
            _ => return,
        };
        let source_arity = match source {
            Type::Function(parameters, _) | Type::Closure { parameters, .. } => parameters.len(),
            _ => return,
        };
        // One record per expression: a later unify of the same place may see the
        // closure's types further resolved, but it is the same closure.
        if source_arity != arity
            || self
                .output
                .dynamic_coercions
                .iter()
                .any(|coercion| coercion.node == node)
        {
            return;
        }
        self.output.dynamic_coercions.push(DynamicCoercion {
            node,
            range: range.clone(),
            source: source.clone(),
            target: target.clone(),
            effects: *effects,
            callable: true,
            owned,
        });
    }

    /// Whether a borrow of `found` passes where one of `expected` is wanted
    /// without being the same type: a `Vec` or `Array` as a `Slice`, a
    /// shared `String` as a `str`.
    fn borrowed_view(&self, expected: &Type, found: &Type, mutable: bool) -> bool {
        match (self.resolve_type(expected), self.resolve_type(found)) {
            (Type::Named(view, _), Type::Named(container, _)) => {
                is_prelude_type(&view, "Slice")
                    && (is_prelude_type(&container, "Vec") || is_prelude_type(&container, "Array"))
            }
            (Type::Str, Type::Named(container, _)) => {
                !mutable && is_prelude_type(&container, "String")
            }
            _ => false,
        }
    }

    pub(crate) fn unify(
        &mut self,
        left: Type,
        right: Type,
        range: SourceRange,
        context: &str,
    ) -> Type {
        let nested = std::mem::replace(&mut self.state.unify_nested, true);
        let ty = self.unify_parts(left, right, range, context, !nested);
        self.state.unify_nested = nested;
        ty
    }

    /// `unify`; `coerce` says whether a borrowed view may coerce here. Inside
    /// a type (a parameter, an argument, a reference's target) the parts
    /// must be equal: `Fn(Vec<i32>)` is not an `Fn(Slice<i32>)`.
    fn unify_parts(
        &mut self,
        left: Type,
        right: Type,
        range: SourceRange,
        context: &str,
        coerce: bool,
    ) -> Type {
        if let Some(ty) = self.meet_literal_variable(&left, &right) {
            return ty;
        }
        let left = self.resolve_type(&left);
        let right = self.resolve_type(&right);
        self.record_dynamic_coercion(&left, &right, &range);
        match (left, right) {
            // The variables of a type met by an error are that error, so a
            // use that waits on them reports nothing more (T0003).
            (ty, Type::Error) | (Type::Error, ty) => {
                let mut variables = std::collections::BTreeSet::new();
                super::unresolved_variables(&ty, &mut variables);
                for variable in variables {
                    self.bind_variable(variable, Type::Error);
                }
                Type::Error
            }
            // `never` meets every type and binds no variable (03 §09.05).
            (Type::Never, ty) | (ty, Type::Never) => ty,
            (Type::Variable(variable), ty) | (ty, Type::Variable(variable)) => {
                if ty == Type::Variable(variable) {
                    return ty;
                }
                if self.occurs(variable, &ty) {
                    self.error("T0022", "infinite type detected during inference", range);
                    return Type::Error;
                }
                self.bind_variable(variable, ty.clone());
                ty
            }
            (Type::Tuple(left), Type::Tuple(right)) if left.len() == right.len() => {
                Type::Tuple(self.unify_arguments(left, right, &range, context))
            }
            (
                Type::Function(left_params, left_result),
                Type::Function(right_params, right_result),
            ) if left_params.len() == right_params.len() => {
                let parameters = left_params
                    .into_iter()
                    .zip(right_params)
                    .map(|(left, right)| self.unify(left, right, range.clone(), context))
                    .collect();
                let result = self.unify(*left_result, *right_result, range, context);
                Type::Function(parameters, Box::new(result))
            }
            (
                Type::Closure {
                    lambda: left_lambda,
                    parameters: left_params,
                    result: left_result,
                    generics: left_generics,
                },
                Type::Closure {
                    lambda: right_lambda,
                    parameters: right_params,
                    result: right_result,
                    generics: right_generics,
                },
            ) if left_lambda == right_lambda
                && left_params.len() == right_params.len()
                && left_generics.len() == right_generics.len() =>
            {
                let generics = self.unify_arguments(left_generics, right_generics, &range, context);
                let parameters = left_params
                    .into_iter()
                    .zip(right_params)
                    .map(|(left, right)| self.unify(left, right, range.clone(), context))
                    .collect();
                let result = self.unify(*left_result, *right_result, range, context);
                Type::Closure {
                    lambda: left_lambda,
                    parameters,
                    result: Box::new(result),
                    generics,
                }
            }
            (
                Type::DynamicFunction {
                    parameters: left_params,
                    result: left_result,
                    effects: left_effects,
                    capabilities: left_capabilities,
                },
                Type::DynamicFunction {
                    parameters: right_params,
                    result: right_result,
                    effects: right_effects,
                    capabilities: right_capabilities,
                },
            ) if left_params.len() == right_params.len()
                && left_effects == right_effects
                && right_capabilities.covers(left_capabilities) =>
            {
                let parameters = left_params
                    .into_iter()
                    .zip(right_params)
                    .map(|(left, right)| self.unify(left, right, range.clone(), context))
                    .collect();
                let result = self.unify(*left_result, *right_result, range, context);
                Type::DynamicFunction {
                    parameters,
                    result: Box::new(result),
                    effects: left_effects,
                    capabilities: left_capabilities,
                }
            }
            // A closure or function value coerces to a `dyn Fn` with its
            // signature (03 §09.01). The effects stage checks its effects.
            (
                Type::DynamicFunction {
                    parameters: dynamic_params,
                    result: dynamic_result,
                    effects,
                    capabilities,
                },
                callable @ (Type::Function(..) | Type::Closure { .. }),
            )
            | (
                callable @ (Type::Function(..) | Type::Closure { .. }),
                Type::DynamicFunction {
                    parameters: dynamic_params,
                    result: dynamic_result,
                    effects,
                    capabilities,
                },
            ) if dynamic_params.len() == callable_parameters(&callable).len() => {
                self.check_dyn_capabilities(&callable, capabilities, &range);
                let (params, result) = match callable {
                    Type::Function(params, result)
                    | Type::Closure {
                        parameters: params,
                        result,
                        ..
                    } => (params, result),
                    _ => unreachable!("matched as a callable"),
                };
                for (dynamic, param) in dynamic_params.iter().zip(params) {
                    self.unify(dynamic.clone(), param, range.clone(), context);
                }
                self.unify((*dynamic_result).clone(), *result, range, context);
                Type::DynamicFunction {
                    parameters: dynamic_params,
                    result: dynamic_result,
                    effects,
                    capabilities,
                }
            }
            (
                Type::DynamicTrait {
                    trait_key,
                    arguments: left_arguments,
                    associated: left_associated,
                    effects,
                    capabilities,
                },
                Type::DynamicTrait {
                    trait_key: right_key,
                    arguments: right_arguments,
                    associated: right_associated,
                    effects: right_effects,
                    capabilities: right_capabilities,
                },
            ) if trait_key == right_key
                && effects == right_effects
                && right_capabilities.covers(capabilities)
                && left_arguments.len() == right_arguments.len()
                && left_associated.len() == right_associated.len() =>
            {
                let arguments =
                    self.unify_arguments(left_arguments, right_arguments, &range, context);
                let associated = left_associated
                    .into_iter()
                    .zip(right_associated)
                    .map(|((name, left), (_, right))| {
                        (name, self.unify(left, right, range.clone(), context))
                    })
                    .collect();
                Type::DynamicTrait {
                    trait_key,
                    arguments,
                    associated,
                    effects,
                    capabilities,
                }
            }
            // A type that implements an `@dyn` trait coerces to `dyn Trait`
            // with the impl's arguments and associated types (01 §05.04).
            (dynamic @ Type::DynamicTrait { .. }, concrete)
            | (concrete, dynamic @ Type::DynamicTrait { .. })
                if !matches!(concrete, Type::DynamicTrait { .. })
                    && self.dynamic_trait_equations(&dynamic, &concrete).is_some() =>
            {
                let equations = self
                    .dynamic_trait_equations(&dynamic, &concrete)
                    .unwrap_or_default();
                if let Type::DynamicTrait { capabilities, .. } = &dynamic {
                    self.check_dyn_capabilities(&concrete, *capabilities, &range);
                }
                for (want, have) in equations {
                    self.unify(want, have, range.clone(), context);
                }
                dynamic
            }
            // A borrowed `Vec` or `Array` passes as a `Slice<T>`, a
            // `String` as a `str` (02 §07.03); never the other way, and
            // a `mut String` never passes as a `str`. `left` is expected.
            (
                Type::Reference {
                    mutable: left_mutable,
                    target: left_target,
                },
                Type::Reference {
                    mutable: right_mutable,
                    target: right_target,
                },
            ) if coerce
                && left_mutable == right_mutable
                && self.borrowed_view(&left_target, &right_target, left_mutable) =>
            {
                if let (Type::Named(_, expected), Type::Named(_, found)) = (
                    self.resolve_type(&left_target),
                    self.resolve_type(&right_target),
                ) {
                    // The slice's element is the container's.
                    if let (Some(want), Some(have)) = (expected.first(), found.first()) {
                        self.unify(want.clone(), have.clone(), range.clone(), context);
                    }
                }
                if let Some(node) = self.state.coerced_expression {
                    self.output.view_coercions.insert(node);
                }
                Type::Reference {
                    mutable: left_mutable,
                    target: left_target,
                }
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
            ) if left_mutable == right_mutable => {
                self.state.unify_borrowed += 1;
                let target = self.unify(*left_target, *right_target, range, context);
                self.state.unify_borrowed -= 1;
                Type::Reference {
                    mutable: left_mutable,
                    target: Box::new(target),
                }
            }
            // A variant's value is a value of its union, with the same
            // arguments.
            (Type::Named(left, left_arguments), Type::Named(right, right_arguments))
                if self.variant_parent_key(&left).as_ref() == Some(&right)
                    && left_arguments.len() == right_arguments.len() =>
            {
                let arguments =
                    self.unify_arguments(left_arguments, right_arguments, &range, context);
                Type::Named(right, arguments)
            }
            (Type::Named(left, left_arguments), Type::Named(right, right_arguments))
                if self.variant_parent_key(&right).as_ref() == Some(&left)
                    && left_arguments.len() == right_arguments.len() =>
            {
                let arguments =
                    self.unify_arguments(left_arguments, right_arguments, &range, context);
                Type::Named(left, arguments)
            }
            (Type::Named(left, left_arguments), Type::Named(right, right_arguments))
                if left == right
                    && left_arguments.len() == right_arguments.len()
                    && left_arguments != right_arguments =>
            {
                // Report the whole types, not the first differing argument,
                // and keep no binding the failed unification made.
                let before = self.output.diagnostics.len();
                let trial = self.begin_trial();
                let arguments = self.unify_arguments(
                    left_arguments.clone(),
                    right_arguments.clone(),
                    &range,
                    context,
                );
                if self.output.diagnostics.len() > before {
                    self.output.diagnostics.truncate(before);
                    self.undo_trial(trial);
                    let (expected, found) = self.mismatch_texts(
                        &self.resolve_type(&Type::Named(left.clone(), left_arguments)),
                        &self.resolve_type(&Type::Named(right, right_arguments)),
                    );
                    self.error(
                        "T0002",
                        format!("{context} expected `{expected}`, found `{found}`"),
                        range,
                    );
                    return Type::Error;
                }
                self.keep_trial(trial);
                Type::Named(left, arguments)
            }
            (left, right) if left == right => left,
            // `S.Item` of a type not yet known waits for it (01 §05.06).
            (projection, other) | (other, projection) if Self::projection_waits(&projection) => {
                self.deferred
                    .projection_equations
                    .push(projection::ProjectionEquation {
                        projection,
                        other: other.clone(),
                        range,
                        context: context.to_owned(),
                    });
                other
            }
            (left, right) => {
                let (expected, found) = self.mismatch_texts(&left, &right);
                let mut diagnostic = Diagnostic::error(
                    "T0002",
                    format!("{context} expected `{expected}`, found `{found}`"),
                    range.clone(),
                );
                if let Some(repair) = self.float_conversion_repair(&left, &right, &range) {
                    diagnostic.repairs.push(repair);
                }
                self.output.diagnostics.push(diagnostic);
                Type::Error
            }
        }
    }

    /// For an integer where a float is expected: the repair that converts
    /// it, `f64.from(n)`, or `f64.fromLossy(n)` when some integer of its
    /// type is no float of that width (06 §15.09, 02 §07.06.11).
    fn float_conversion_repair(
        &self,
        expected: &Type,
        found: &Type,
        range: &SourceRange,
    ) -> Option<Repair> {
        if !matches!(expected, Type::Float { bits: 32 | 64 })
            || !matches!(found, Type::Integer { .. } | Type::Isize | Type::Usize)
        {
            return None;
        }
        let text = self
            .project
            .modules
            .iter()
            .find(|module| module.source.path() == range.path)?
            .source
            .slice(Span::new(range.start_byte, range.end_byte)?)?;
        let target = display_type(expected);
        let name = if super::conversions::widens(found, expected) {
            "from"
        } else {
            "fromLossy"
        };
        let written = format!("{target}.{name}({text})");
        Some(Repair {
            label: format!("write `{written}`"),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range: range.clone(),
                replacement: written,
            }],
        })
    }

    fn unify_arguments(
        &mut self,
        left: Vec<Type>,
        right: Vec<Type>,
        range: &SourceRange,
        context: &str,
    ) -> Vec<Type> {
        left.into_iter()
            .zip(right)
            .map(|(left, right)| self.unify(left, right, range.clone(), context))
            .collect()
    }

    /// Binds a type variable. Inside a trial the binding is logged, so
    /// [`Self::undo_trial`] can take it back.
    pub(crate) fn bind_variable(&mut self, variable: u32, ty: Type) {
        let previous = self.state.substitutions.insert(variable, ty);
        if self.state.trials > 0 {
            self.state.trial_log.push((variable, previous));
        }
    }

    /// Starts a unification that may be taken back: `unify` reports a
    /// mismatch only after it has bound variables. The result goes to
    /// [`Self::keep_trial`] or [`Self::undo_trial`]. Trials nest.
    ///
    /// A copy of `substitutions` would do the same, but the map holds every
    /// variable of the project so far, and this runs at each generic call.
    pub(crate) fn begin_trial(&mut self) -> usize {
        self.state.trials += 1;
        self.state.trial_log.len()
    }

    /// Ends a trial and keeps its bindings.
    pub(crate) fn keep_trial(&mut self, _trial: usize) {
        self.state.trials -= 1;
        if self.state.trials == 0 {
            self.state.trial_log.clear();
        }
    }

    /// Ends a trial and takes back every binding made since it began.
    pub(crate) fn undo_trial(&mut self, trial: usize) {
        while self.state.trial_log.len() > trial {
            match self.state.trial_log.pop() {
                Some((variable, Some(previous))) => {
                    self.state.substitutions.insert(variable, previous);
                }
                Some((variable, None)) => {
                    self.state.substitutions.remove(&variable);
                }
                None => break,
            }
        }
        self.keep_trial(trial);
    }

    pub(crate) fn resolve_type(&self, ty: &Type) -> Type {
        match ty {
            Type::Variable(variable) => self
                .state
                .substitutions
                .get(variable)
                .map_or_else(|| ty.clone(), |resolved| self.resolve_type(resolved)),
            Type::Function(parameters, result) => Type::Function(
                parameters
                    .iter()
                    .map(|parameter| self.resolve_type(parameter))
                    .collect(),
                Box::new(self.resolve_type(result)),
            ),
            Type::Closure {
                lambda,
                parameters,
                result,
                generics,
            } => Type::Closure {
                lambda: *lambda,
                parameters: parameters
                    .iter()
                    .map(|parameter| self.resolve_type(parameter))
                    .collect(),
                result: Box::new(self.resolve_type(result)),
                generics: generics
                    .iter()
                    .map(|argument| self.resolve_type(argument))
                    .collect(),
            },
            Type::DynamicFunction {
                parameters,
                result,
                effects,
                capabilities,
            } => Type::DynamicFunction {
                parameters: parameters
                    .iter()
                    .map(|parameter| self.resolve_type(parameter))
                    .collect(),
                result: Box::new(self.resolve_type(result)),
                effects: *effects,
                capabilities: *capabilities,
            },
            Type::Reference { mutable, target } => match self.resolve_type(target) {
                // `View<T>` at `T = Slice<U>` or `str` is the view itself,
                // as `substitute` gives it for a type parameter (02
                // §06.01.07).
                Type::Reference {
                    mutable: false,
                    target: inner,
                } if !*mutable
                    && matches!(**target, Type::Variable(_))
                    && super::generics::is_unsized_view_target(&inner) =>
                {
                    Type::Reference {
                        mutable: false,
                        target: inner,
                    }
                }
                resolved => Type::Reference {
                    mutable: *mutable,
                    target: Box::new(resolved),
                },
            },
            Type::Named(key, arguments) => Type::Named(
                key.clone(),
                arguments
                    .iter()
                    .map(|argument| self.resolve_type(argument))
                    .collect(),
            ),
            Type::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|element| self.resolve_type(element))
                    .collect(),
            ),
            Type::DynamicTrait { .. } => ty.map_dynamic_trait(|ty| self.resolve_type(ty)),
            Type::Projection {
                base,
                trait_key,
                arguments,
                associated,
            } => self.normalize_projection(
                self.resolve_type(base),
                trait_key,
                arguments
                    .iter()
                    .map(|argument| self.resolve_type(argument))
                    .collect(),
                associated,
            ),
            _ => ty.clone(),
        }
    }

    pub(crate) fn occurs(&self, variable: u32, ty: &Type) -> bool {
        match self.resolve_type(ty) {
            Type::Variable(other) => variable == other,
            Type::Function(parameters, result)
            | Type::Closure {
                parameters, result, ..
            }
            | Type::DynamicFunction {
                parameters, result, ..
            } => {
                parameters
                    .iter()
                    .any(|parameter| self.occurs(variable, parameter))
                    || self.occurs(variable, &result)
            }
            Type::Reference { target, .. } => self.occurs(variable, &target),
            Type::Projection {
                base, arguments, ..
            } => {
                self.occurs(variable, &base)
                    || arguments
                        .iter()
                        .any(|argument| self.occurs(variable, argument))
            }
            Type::Named(_, arguments) | Type::Tuple(arguments) => arguments
                .iter()
                .any(|argument| self.occurs(variable, argument)),
            ty @ Type::DynamicTrait { .. } => ty
                .dynamic_trait_types()
                .into_iter()
                .any(|argument| self.occurs(variable, argument)),
            _ => false,
        }
    }

    pub(crate) fn fresh_variable(&mut self) -> Type {
        let variable = self.state.next_variable;
        self.state.next_variable += 1;
        Type::Variable(variable)
    }

    pub(crate) fn variant_parent_key(&self, key: &SymbolKey) -> Option<SymbolKey> {
        if key.kind != SymbolKind::Variant {
            return None;
        }
        let (parent, variant) = key.split_member()?;
        let parent_key = SymbolKey {
            module: key.module.clone(),
            name: parent.to_owned(),
            kind: SymbolKind::Type,
        };
        let (_, definition) = self.declarations.type_definitions.get(&parent_key)?;
        let TypeDefinition::Union(variants) = &definition.definition else {
            return None;
        };
        variants
            .iter()
            .any(|candidate| candidate.name == variant)
            .then_some(parent_key)
    }

    /// Whether `module` failed to lex or parse, so its syntax tree is the
    /// parser's recovered one. It is checked all the same; its follow-on
    /// errors are dropped with `diagnostic::drop_follow_on_errors`.
    pub(crate) fn module_has_prior_errors(&self, module: &ResolvedModule) -> bool {
        self.project.diagnostics.iter().any(|diagnostic| {
            diagnostic.primary.path == module.source_path
                && diagnostic.severity == crate::diagnostic::Severity::Error
                && (diagnostic.code.starts_with('L') || diagnostic.code.starts_with('P'))
        })
    }
}
