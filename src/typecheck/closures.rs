//! Lambdas: their closure types and how they capture (03 §09.02).

use crate::resolver::{CaptureKind, SymbolKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::*;

impl<'a> TypeChecker<'a> {
    /// The concrete closure type of `lambda`. Parameter types come from
    /// their annotations, or are inferred from the body; the result comes
    /// from the body's `return`s, or is `unit` without one.
    pub(crate) fn infer_lambda(
        &mut self,
        module_index: usize,
        lambda: &Expression,
        parameters: &[Parameter],
        body: &Block,
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let key = module.key(lambda.id);
        self.record_closure_site(module_index, key, lambda.span);
        // An expected `dyn Fn` or function type with the same arity gives
        // the unannotated parameters their types,
        // and so does the `Fn` bound of a type parameter the lambda is
        // passed for.
        let expected_parameters = match expected.map(|ty| self.resolve_type(ty)) {
            Some(
                Type::DynamicFunction {
                    parameters: expected,
                    ..
                }
                | Type::Function(expected, _),
            ) if expected.len() == parameters.len() => Some(expected),
            Some(Type::Variable(variable)) => self
                .variable_fn_bound(variable)
                .map(|(expected, _)| expected)
                .filter(|expected| expected.len() == parameters.len()),
            _ => None,
        };
        let mut parameter_types = Vec::with_capacity(parameters.len());
        for (index, parameter) in parameters.iter().enumerate() {
            let expected = expected_parameters
                .as_ref()
                .and_then(|expected| expected.get(index).cloned());
            let ty = match (&parameter.ty, expected) {
                // With no mode written, the function type it meets gives
                // it (02 §06.01.06 "Modes"): a by-value parameter there
                // takes the value, a read one reads, even of a `Copy`
                // type; with none, it reads.
                (Some(annotation), expected) => {
                    let given = expected.map(|expected| self.resolve_type(&expected));
                    let bare =
                        parameter.mode == ParameterMode::Read && annotation.references.is_empty();
                    match given {
                        Some(given @ Type::Reference { mutable: false, .. }) if bare => {
                            let outer = std::mem::replace(&mut self.state.names_unsized, true);
                            let target = self.type_from_expression(module, annotation);
                            self.state.names_unsized = outer;
                            // A read of a read (`&&T` for `Fn(T)` with `T`
                            // a `&U`) is read as written: `U`.
                            let mut behind = given.clone();
                            while let Type::Reference { target, .. } = behind {
                                behind = self.resolve_type(&target);
                            }
                            if behind == target {
                                given
                            } else {
                                Type::Reference {
                                    mutable: false,
                                    target: Box::new(target),
                                }
                            }
                        }
                        Some(given) if bare && !matches!(given, Type::Variable(_)) => {
                            self.type_from_expression(module, annotation)
                        }
                        _ => self.mode_parameter_type(module, parameter.mode, annotation),
                    }
                }
                (None, Some(expected)) => expected,
                (None, None) => {
                    let ty = self.fresh_variable();
                    self.deferred.inference_sites.push(InferenceSite {
                        ty: ty.clone(),
                        range: module.source.range(parameter.span),
                        name: parameter.name.clone(),
                    });
                    ty
                }
            };
            let parameter_key = module.key(parameter.id);
            self.output
                .parameter_modes
                .insert(parameter_key, parameter.mode);
            self.state.local_types.insert(parameter_key, ty.clone());
            self.state
                .local_mutability
                .insert(parameter_key, parameter.mutable);
            parameter_types.push(ty);
        }
        let result = self.fresh_variable();
        // A result the expected type already fixes is the lambda's: a
        // `return x` of a read parameter meets it as any return does.
        let expected_result = match expected.map(|ty| self.resolve_type(ty)) {
            Some(Type::DynamicFunction { result, .. } | Type::Function(_, result)) => Some(*result),
            Some(Type::Variable(variable)) => {
                self.variable_fn_bound(variable).map(|(_, result)| result)
            }
            _ => None,
        };
        if let Some(known) = expected_result
            .map(|ty| self.resolve_type(&ty))
            .filter(|ty| !matches!(ty, Type::Variable(_) | Type::Error))
        {
            self.unify(
                result.clone(),
                known,
                module.source.range(lambda.span),
                "lambda result",
            );
        }
        let enclosing = self.state.return_state.replace(ReturnState {
            ty: result.clone(),
            value_count: 0,
        });
        // The body owns its own values, whatever borrows the lambda.
        let borrowed = std::mem::take(&mut self.state.unify_borrowed);
        self.check_block(module_index, body);
        self.state.unify_borrowed = borrowed;
        let state = std::mem::replace(&mut self.state.return_state, enclosing)
            .expect("lambda return context exists");
        let range = module.source.range(lambda.span);
        if state.value_count == 0 {
            self.unify(
                state.ty,
                Type::Unit,
                range.clone(),
                "lambda with no return value",
            );
        } else if !matches!(self.resolve_type(&state.ty), Type::Unit)
            && !block_always_returns(body, &|expression| {
                self.output.diverging.contains(&module.key(expression.id))
            })
        {
            self.error(
                "T0011",
                "lambda may finish without returning a value",
                range,
            );
        }
        self.record_captures(module_index, key, body);
        Type::Closure {
            lambda: key,
            parameters: parameter_types,
            result: Box::new(result),
            generics: self.enclosing_generic_arguments(),
        }
    }

    /// Keeps where the closure `key` is written, as `line:column`.
    pub(crate) fn record_closure_site(&mut self, module_index: usize, key: NodeKey, span: Span) {
        let source = &self.project.modules[module_index].source;
        if let Some(at) = source.line_column(span.start) {
            self.state
                .closure_sites
                .insert(key, format!("{}:{}", at.line, at.column));
        }
    }

    /// The two sides of a mismatch as messages print them. When they print
    /// alike, closures are told apart by where their lambdas are.
    pub(crate) fn mismatch_texts(&self, left: &Type, right: &Type) -> (String, String) {
        let (left_text, right_text) = (display_type(left), display_type(right));
        if left_text != right_text {
            return (left_text, right_text);
        }
        let closure_at = |key: &NodeKey| self.state.closure_sites.get(key).cloned();
        let text = TypeText {
            closure_at: &closure_at,
            ..TypeText::DIAGNOSTIC
        };
        (
            display_type_with(left, &text),
            display_type_with(right, &text),
        )
    }

    /// Copies the resolver's captures of `lambda` with the kinds its body's
    /// uses give: a `move` lambda moves; a capture the body mutates is a
    /// mutable borrow; the rest borrow, or copy once [`Self::finish_captures`]
    /// knows their types.
    fn record_captures(&mut self, module_index: usize, lambda: NodeKey, body: &Block) {
        // A lambda that captures nothing has an empty entry, so every
        // lambda has capture facts (SAI `symbol.inspect`).
        let Some(captures) = self.project.captures.get(&lambda) else {
            self.output.captures.insert(lambda, Vec::new());
            return;
        };
        let mut finder = MutatedLocals {
            checker: self,
            module_index,
            mutated: BTreeSet::new(),
        };
        finder.visit_block(body);
        let mutated = finder.mutated;
        let captures = captures
            .iter()
            .cloned()
            .map(|mut capture| {
                if capture.kind != CaptureKind::Move {
                    capture.kind = if mutated.contains(&capture.declaration) {
                        CaptureKind::BorrowMutable
                    } else {
                        CaptureKind::Borrow
                    };
                }
                capture
            })
            .collect();
        self.output.captures.insert(lambda, captures);
    }

    /// A user type's type argument may be a closure that holds no view
    /// (02 §06.01.01 rule 5). Runs once the capture kinds
    /// are final.
    pub(crate) fn check_closure_type_arguments(&mut self) {
        for (name, range, arguments) in std::mem::take(&mut self.deferred.closure_type_arguments) {
            let mut seen = BTreeSet::new();
            if arguments
                .iter()
                .any(|argument| self.holds_a_view(argument, &mut seen))
            {
                self.error(
                    "T0024",
                    format!(
                        "`{name}` is a user type, and user types can't hold references; only compiler-known types such as `Option` can"
                    ),
                    range,
                );
            }
        }
    }

    /// Whether a value of type `ty` holds a view: a reference, or a closure
    /// that borrows a capture or keeps one that holds a view.
    fn holds_a_view(&self, ty: &Type, seen: &mut BTreeSet<NodeKey>) -> bool {
        match self.resolve_type(ty) {
            Type::Reference { .. } => true,
            Type::Closure { lambda, .. } => {
                if !seen.insert(lambda) {
                    return false;
                }
                self.output
                    .captures
                    .get(&lambda)
                    .into_iter()
                    .flatten()
                    .any(|capture| {
                        matches!(
                            capture.kind,
                            CaptureKind::Borrow | CaptureKind::BorrowMutable
                        ) || self
                            .state
                            .local_types
                            .get(&capture.declaration)
                            .is_some_and(|ty| self.holds_a_view(ty, seen))
                    })
            }
            Type::Named(_, arguments) | Type::Tuple(arguments) => arguments
                .iter()
                .any(|argument| self.holds_a_view(argument, seen)),
            _ => false,
        }
    }

    /// Shared captures of `Copy` values copy. Runs once every type is known.
    pub(crate) fn finish_captures(&mut self) {
        let mut captures = std::mem::take(&mut self.output.captures);
        for capture in captures.values_mut().flatten() {
            if capture.kind == CaptureKind::Borrow {
                let ty = self.state.local_types.get(&capture.declaration).cloned();
                if ty.is_some_and(|ty| {
                    is_copy_type(&self.resolve_type(&ty), &self.declarations.copy_types)
                }) {
                    capture.kind = CaptureKind::Copy;
                }
            }
        }
        self.output.captures = captures;
    }

    /// Whether `name` on a value of type `receiver` is a `mut this`
    /// method.
    fn mutates_receiver(&self, receiver: &Type, name: &str) -> bool {
        let Type::Named(key, _) = unwrap_reference_type(self.resolve_type(receiver)) else {
            return false;
        };
        let method = key.into_member(name, SymbolKind::Method);
        self.declarations.functions.iter().any(|entry| {
            entry.key == method && entry.function.declared_receiver() == Some(ReceiverMode::Mutable)
        })
    }
}

/// The user types whose values are copied rather than moved: those with a valid `impl Copy`, and their variants.
#[derive(Clone, Debug, Default)]
pub struct CopyTypes {
    /// `impl Copy for Point`: every value of the type.
    pub keys: BTreeSet<SymbolKey>,
    /// `impl<T: Copy> Copy for Wrap<T>`: the values whose type arguments
    /// match the impl's target arguments, with the impl parameters bounded
    /// by `Copy` bound to `Copy` types.
    pub generic: BTreeMap<SymbolKey, CopyRule>,
    /// `where Pair<T>: Copy`: types a `where` predicate
    /// makes `Copy`. They name the declaration's own type parameters, so
    /// they occur only in its body.
    pub predicates: Vec<Type>,
    /// `type Item: Copy;`: each trait's associated types declared `Copy`,
    /// so every projection of one is `Copy` (01 §05.06).
    pub associated: BTreeSet<(SymbolKey, String)>,
    /// `type X = nominal T;`: `X` is `Copy` when `T` is (01 §05.07). Each
    /// nominal type's parameters and base type.
    pub nominal: BTreeMap<SymbolKey, (Vec<NodeKey>, Type)>,
}

/// One generic `impl Copy`: its target's arguments, its type parameters,
/// and those of them that must be `Copy`.
#[derive(Clone, Debug)]
pub struct CopyRule {
    pub arguments: Vec<Type>,
    pub parameters: Vec<NodeKey>,
    pub copied: Vec<NodeKey>,
}

impl CopyTypes {
    /// Whether the type `key` has a valid `impl Copy`, at some arguments.
    pub fn contains(&self, key: &SymbolKey) -> bool {
        self.keys.contains(key) || self.generic.contains_key(key)
    }
}

/// The prelude's `Integer`, as a type parameter's bounds list it
/// (01 §05.04.09).
pub(crate) const INTEGER_BOUND: &str = "Integer";

/// The prelude's number bounds, as a type parameter's bounds list them: a
/// `T` with one is `Copy`, `Send` and `Sync`, as every number is
/// (01 §05.04.09).
pub(crate) const NUMBER_BOUNDS: [&str; 3] = ["Number", INTEGER_BOUND, "Float"];

/// Whether values of `ty` are copied rather than moved: a copy builtin, a
/// type parameter bounded by `Copy`, a user type (or one of its variants)
/// in `copy_types`, the types with a valid `impl Copy`, or a type a
/// `where … : Copy` predicate names.
pub(crate) fn is_copy_type(ty: &Type, copy_types: &CopyTypes) -> bool {
    copy_within(ty, copy_types, &mut Vec::new())
}

/// `is_copy_type`, inside the nominal types `nominals`: one that is its
/// own base, directly or not, is T0030 and not `Copy` (01 §05.07).
fn copy_within(ty: &Type, copy_types: &CopyTypes, nominals: &mut Vec<SymbolKey>) -> bool {
    if copy_types.predicates.contains(ty) {
        return true;
    }
    match ty {
        Type::Parameter { bounds, .. } => {
            return bounds
                .iter()
                .any(|bound| bound == "Copy" || NUMBER_BOUNDS.contains(&bound.as_str()))
        }
        Type::Projection {
            trait_key,
            associated,
            ..
        } => {
            return copy_types
                .associated
                .contains(&(trait_key.clone(), associated.clone()))
        }
        // A tuple is `Copy` when every element is.
        Type::Tuple(elements) => {
            return elements
                .iter()
                .all(|element| copy_within(element, copy_types, nominals))
        }
        Type::Named(key, arguments) => {
            if copy_types.keys.contains(key) {
                return true;
            }
            if let Some((parameters, base)) = copy_types.nominal.get(key) {
                if nominals.contains(key) {
                    return false;
                }
                let map = parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                nominals.push(key.clone());
                let copied = copy_within(
                    &super::generics::substitute(base, &map),
                    copy_types,
                    nominals,
                );
                nominals.pop();
                return copied;
            }
            let Some(rule) = copy_types.generic.get(key) else {
                return false;
            };
            let mut bindings = HashMap::new();
            return super::generic_impls::match_pattern(
                &Type::Named(key.clone(), rule.arguments.clone()),
                &Type::Named(key.clone(), arguments.clone()),
                &rule.parameters,
                &mut bindings,
            ) && rule.copied.iter().all(|parameter| {
                bindings
                    .get(parameter)
                    .is_none_or(|ty| copy_within(ty, copy_types, nominals))
            });
        }
        _ => {}
    }
    matches!(
        ty,
        Type::Unit
            | Type::Never
            | Type::Bool
            | Type::Char
            | Type::Integer { .. }
            | Type::Isize
            | Type::Usize
            | Type::Float { .. }
            | Type::Reference { mutable: false, .. }
            | Type::Function(..)
            | Type::Error
    )
}

/// The locals a lambda body writes, borrows mutably, or calls a `mut this`
/// method on, nested lambdas included except `move` ones.
struct MutatedLocals<'c, 'a> {
    checker: &'c TypeChecker<'a>,
    module_index: usize,
    mutated: BTreeSet<NodeKey>,
}

impl MutatedLocals<'_, '_> {
    /// Marks the local at the root of the place `expression`.
    fn mutate(&mut self, expression: &Expression) {
        let mut current = expression;
        loop {
            match &current.kind {
                ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                    current = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => current = operand,
                ExpressionKind::Name(_) => {
                    let module = &self.checker.project.modules[self.module_index];
                    if let Some(ReferenceTarget::Local { node, .. }) =
                        self.checker.references.get(&module.key(current.id))
                    {
                        self.mutated.insert(*node);
                    }
                    return;
                }
                _ => return,
            }
        }
    }
}

impl<'ast> Visitor<'ast> for MutatedLocals<'_, '_> {
    fn visit_statement(&mut self, statement: &'ast Statement) {
        if let Statement::Assignment { target, .. } | Statement::CompoundAssignment { target, .. } =
            statement
        {
            self.mutate(target);
        }
        walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowMutable | UnaryOperator::Mut,
                operand,
            } => self.mutate(operand),
            ExpressionKind::Call { callee, .. } => {
                if let ExpressionKind::Field { value, name } = &callee.kind {
                    let module = &self.checker.project.modules[self.module_index];
                    let receiver = self
                        .checker
                        .output
                        .expression_types
                        .get(&module.key(value.id));
                    if receiver.is_some_and(|ty| self.checker.mutates_receiver(ty, name)) {
                        self.mutate(value);
                    }
                }
            }
            // A nested `move` lambda mutates its own copy of a capture.
            ExpressionKind::Lambda { is_move: true, .. } => return,
            _ => {}
        }
        walk_expression(self, expression);
    }
}
