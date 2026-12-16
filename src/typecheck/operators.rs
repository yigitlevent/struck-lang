//! Operators on user types (01 §05.04).
//!
//! An operator on a user type, a type parameter or a `dyn` type is a static
//! call of a prelude operator trait's method: `a + b` is `Add.add`, `a == b`
//! is `Eq.eq`, `g[i]` is `Index.index`. Numbers, `bool`, `char` and `str`
//! have the operators built in, and they satisfy the matching trait bounds
//! without an impl.

use super::bounds::Bound;
use super::*;
use crate::ast::BinaryOperator;
use crate::project::PRELUDE_MODULE;
use crate::resolver::SymbolKind;
use crate::source::SourceRange;

/// What one impl, built-in impl or bound gives an operator trait for a
/// type: the trait's arguments (`Rhs`, `Idx`) and associated types.
pub(crate) type OperatorView = (Vec<Type>, Vec<(String, Type)>);

/// The prelude trait behind an arithmetic operator, and the operator.
pub(crate) fn arithmetic_trait(operator: BinaryOperator) -> Option<(&'static str, &'static str)> {
    Some(match operator {
        BinaryOperator::Add => ("Add", "+"),
        BinaryOperator::Subtract => ("Sub", "-"),
        BinaryOperator::Multiply => ("Mul", "*"),
        BinaryOperator::Divide => ("Div", "/"),
        BinaryOperator::Remainder => ("Rem", "%"),
        BinaryOperator::BitAnd => ("BitAnd", "&"),
        BinaryOperator::BitOr => ("BitOr", "|"),
        BinaryOperator::BitXor => ("BitXor", "^"),
        BinaryOperator::ShiftLeft => ("Shl", "<<"),
        BinaryOperator::ShiftRight => ("Shr", ">>"),
        _ => return None,
    })
}

/// The prelude trait behind a compound assignment, and the operator.
pub(crate) fn assignment_trait(operator: BinaryOperator) -> Option<(&'static str, &'static str)> {
    Some(match operator {
        BinaryOperator::Add => ("AddAssign", "+="),
        BinaryOperator::Subtract => ("SubAssign", "-="),
        BinaryOperator::Multiply => ("MulAssign", "*="),
        BinaryOperator::Divide => ("DivAssign", "/="),
        BinaryOperator::Remainder => ("RemAssign", "%="),
        BinaryOperator::BitAnd => ("BitAndAssign", "&="),
        BinaryOperator::BitOr => ("BitOrAssign", "|="),
        BinaryOperator::BitXor => ("BitXorAssign", "^="),
        BinaryOperator::ShiftLeft => ("ShlAssign", "<<="),
        BinaryOperator::ShiftRight => ("ShrAssign", ">>="),
        _ => return None,
    })
}

pub(crate) fn prelude_trait(name: &str) -> SymbolKey {
    SymbolKey {
        module: vec![PRELUDE_MODULE.to_owned()],
        name: name.to_owned(),
        kind: SymbolKind::Trait,
    }
}

/// Whether an operator on `ty` goes through an operator trait rather than
/// the built-in rules: a declared type, a type parameter or a `dyn` type.
pub(crate) fn takes_operator_traits(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Named(..) | Type::Parameter { .. } | Type::DynamicTrait { .. }
    )
}

impl<'a> TypeChecker<'a> {
    /// The operator trait `trait_key` as the toolchain implements it for a
    /// builtin type: numbers have the arithmetic traits with `Output` the
    /// same type, signed numbers `Neg`, `bool` `Not`, numbers `Ord`, and
    /// `Eq` holds for numbers, `bool`, `char`, `str`, `()`, and references
    /// and prelude types whose arguments have it. `Clone` holds for the
    /// copy builtins.
    pub(crate) fn builtin_implementation(
        &self,
        ty: &Type,
        trait_key: &SymbolKey,
    ) -> Option<OperatorView> {
        if trait_key.module != [PRELUDE_MODULE] {
            return None;
        }
        let output = |ty: &Type| vec![("Output".to_owned(), ty.clone())];
        let numeric = is_numeric(ty);
        let integer = matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize);
        match trait_key.name.as_str() {
            "Add" | "Sub" | "Mul" | "Div" | "Rem" if numeric => {
                Some((vec![ty.clone()], output(ty)))
            }
            "AddAssign" | "SubAssign" | "MulAssign" | "DivAssign" | "RemAssign" if numeric => {
                Some((vec![ty.clone()], Vec::new()))
            }
            "Neg"
                if matches!(ty, Type::Integer { signed: true, .. } | Type::Isize)
                    || is_float(ty) =>
            {
                Some((Vec::new(), output(ty)))
            }
            "Not" if *ty == Type::Bool || integer => Some((Vec::new(), output(ty))),
            "BitAnd" | "BitOr" | "BitXor" if integer => Some((vec![ty.clone()], output(ty))),
            "Shl" | "Shr" if integer => Some((vec![super::bits::SHIFT_AMOUNT], output(ty))),
            "BitAndAssign" | "BitOrAssign" | "BitXorAssign" if integer => {
                Some((vec![ty.clone()], Vec::new()))
            }
            "ShlAssign" | "ShrAssign" if integer => {
                Some((vec![super::bits::SHIFT_AMOUNT], Vec::new()))
            }
            "Ord" | "Number" if numeric => Some((Vec::new(), Vec::new())),
            // `false` orders before `true` (01 §05.04.02).
            "Ord" if *ty == Type::Bool => Some((Vec::new(), Vec::new())),
            "Float" if is_float(ty) => Some((Vec::new(), Vec::new())),
            "Integer" if integer => Some((Vec::new(), Vec::new())),
            "WrappingArithmetic" | "SaturatingArithmetic" | "CheckedArithmetic" | "Rotate"
                if matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize) =>
            {
                Some((Vec::new(), Vec::new()))
            }
            "Eq" if self.builtin_eq(ty) => Some((Vec::new(), Vec::new())),
            "Clone"
                if !takes_operator_traits(ty)
                    && !matches!(ty, Type::Tuple(_))
                    && is_copy_type(ty, &self.declarations.copy_types) =>
            {
                Some((Vec::new(), Vec::new()))
            }
            // A record, a union or a tuple has these from its parts
            // (01 §05.04.07).
            name => match self.derived(ty, name) {
                derived::Derived::Has => Some((Vec::new(), Vec::new())),
                _ => None,
            },
        }
    }

    fn builtin_eq(&self, ty: &Type) -> bool {
        match ty {
            Type::Unit | Type::Bool | Type::Char | Type::Str => true,
            Type::Reference { target, .. } => self.has_operator(target, "Eq"),
            // Pointers compare addresses, whatever they point at (02 §06.06).
            ty if super::raw_pointer(ty).is_some() => true,
            Type::Named(key, arguments) if key.module == [PRELUDE_MODULE] => arguments
                .iter()
                .all(|argument| self.has_operator(argument, "Eq")),
            ty => is_numeric(ty),
        }
    }

    /// Whether `ty` has the argument-free operator trait `name` (`Eq`, `Ord`).
    pub(crate) fn has_operator(&self, ty: &Type, name: &str) -> bool {
        self.satisfies_trait_bound(
            ty,
            &Bound {
                trait_key: prelude_trait(name),
                arguments: Vec::new(),
                associated: Vec::new(),
            },
        )
    }

    /// Every impl, built-in impl or bound that gives `ty` the operator
    /// trait `trait_key`.
    pub(crate) fn operator_views(&self, ty: &Type, trait_key: &SymbolKey) -> Vec<OperatorView> {
        let ty = self.resolve_type(ty);
        if let Type::Parameter { node, .. } = &ty {
            return self
                .held_bounds(*node)
                .iter()
                .filter(|bound| &bound.trait_key == trait_key)
                .map(|bound| (bound.arguments.clone(), bound.associated.clone()))
                .collect();
        }
        let views: Vec<OperatorView> = self
            .instantiated_implementations(&ty, trait_key, None, 0)
            .into_iter()
            .map(|implementation| (implementation.arguments, implementation.associated))
            .collect();
        if views.is_empty() {
            self.builtin_implementation(&ty, trait_key)
                .into_iter()
                .collect()
        } else {
            views
        }
    }

    /// The one view whose first argument (`Rhs`, `Idx`) fits `argument`,
    /// unified with it; T0036 or T0051 and `None` when there is none.
    ///
    /// The view's trait arguments are kept under `site`, the operator's
    /// node, so both backends call the method of the impl picked here.
    pub(crate) fn select_operator(
        &mut self,
        site: NodeKey,
        operand: &Type,
        trait_name: &str,
        symbol: &str,
        argument: Option<&Type>,
        range: SourceRange,
    ) -> Option<OperatorView> {
        let operand = self.resolve_type(operand);
        let views = self.operator_views(&operand, &prelude_trait(trait_name));
        let fitting: Vec<OperatorView> = match argument {
            Some(argument) => {
                let argument = self.resolve_type(argument);
                views
                    .iter()
                    .filter(|(arguments, _)| {
                        arguments
                            .first()
                            .is_some_and(|have| traits::compatible(have, &argument))
                    })
                    .cloned()
                    .collect()
            }
            _ => views.clone(),
        };
        let [view] = fitting.as_slice() else {
            self.report_missing_operator(&operand, trait_name, symbol, argument, &views, range);
            return None;
        };
        if let (Some(argument), Some(declared)) = (argument, view.0.first()) {
            let (argument, declared) = (argument.clone(), declared.clone());
            self.unify(declared, argument, range.clone(), "operator operand");
        }
        self.output.operator_impls.insert(site, view.0.clone());
        Some(view.clone())
    }

    /// The number type an unsuffixed literal takes as the right operand of
    /// `trait_name` on `left`: the `Rhs` of the one view whose `Rhs` is a
    /// number of the literal's kind (01 §05.04.02 "How an operator is
    /// resolved").
    pub(crate) fn literal_operand_hint(
        &self,
        left: &Type,
        trait_name: &str,
        float: bool,
    ) -> Option<Type> {
        let left = self.resolve_type(left);
        if !takes_operator_traits(&left) {
            return None;
        }
        let numbers: Vec<Type> = self
            .operator_views(&left, &prelude_trait(trait_name))
            .into_iter()
            .filter_map(|(arguments, _)| arguments.first().map(|ty| self.resolve_type(ty)))
            .filter(|ty| super::is_numeric(ty) && super::is_float(ty) == float)
            .collect();
        match numbers.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        }
    }

    fn report_missing_operator(
        &mut self,
        operand: &Type,
        trait_name: &str,
        symbol: &str,
        argument: Option<&Type>,
        views: &[OperatorView],
        range: SourceRange,
    ) {
        if matches!(operand, Type::Error) || argument.is_some_and(|ty| *ty == Type::Error) {
            return;
        }
        let shown = display_type(operand);
        // A read parameter `a: T` is a view of a `T`: the bound is on `T`.
        let mut base = operand;
        while let Type::Reference { target, .. } = base {
            base = target;
        }
        if let Type::Parameter { name, .. } = base {
            self.error(
                "T0036",
                format!("`{symbol}` needs `{name}` to implement `{trait_name}`; add the bound `{name}: {trait_name}`"),
                range,
            );
            return;
        }
        // `Wrapping<f32> + …`: a generic impl matches, but not its bounds.
        let unmet = self
            .declarations
            .implementations
            .iter()
            .find(|implementation| {
                implementation.trait_key == prelude_trait(trait_name)
                    && !implementation.parameters.is_empty()
                    && generic_impls::match_pattern(
                        &implementation.target,
                        operand,
                        &implementation.parameters,
                        &mut std::collections::HashMap::new(),
                    )
            });
        let message = match (argument, views.is_empty()) {
            _ if views.is_empty() && unmet.is_some() => format!(
                "`{shown}` does not meet the bounds of the `when {trait_name}` section of `{}`, so `{symbol}` is not defined for it",
                display_type(&unmet.expect("checked").target)
            ),
            (Some(argument), false) => format!(
                "`{shown}` has no `{trait_name}<{}>` impl, so `{symbol}` with a `{}` is not defined",
                display_type(&self.resolve_type(argument)),
                display_type(&self.resolve_type(argument)),
            ),
            _ => self.missing_trait_message(operand, trait_name, symbol),
        };
        self.error("T0051", message, range);
    }

    /// The associated type `Output` a selected view gives; a bound that
    /// leaves it open gives the projection `T.Output` (01 §05.06).
    pub(crate) fn operator_output(
        &mut self,
        operand: &Type,
        trait_name: &str,
        view: &OperatorView,
    ) -> Type {
        if let Some((_, ty)) = view.1.iter().find(|(name, _)| name == "Output") {
            return ty.clone();
        }
        Type::Projection {
            base: Box::new(self.resolve_type(operand)),
            trait_key: prelude_trait(trait_name),
            arguments: view.0.clone(),
            associated: "Output".to_owned(),
        }
    }

    /// `a + b` and the other arithmetic operators on a type that takes
    /// operator traits: `Output` of the impl whose `Rhs` fits `b`.
    pub(crate) fn infer_arithmetic_operator(
        &mut self,
        site: NodeKey,
        operator: BinaryOperator,
        left: &Type,
        right: &Type,
        range: SourceRange,
    ) -> Type {
        let (trait_name, symbol) = arithmetic_trait(operator).expect("an arithmetic operator");
        match self.select_operator(site, left, trait_name, symbol, Some(right), range.clone()) {
            Some(view) => self.operator_output(left, trait_name, &view),
            None => Type::Error,
        }
    }

    /// `-a` and `!a` on a type that takes operator traits.
    pub(crate) fn infer_unary_operator(
        &mut self,
        site: NodeKey,
        trait_name: &str,
        symbol: &str,
        operand: &Type,
        range: SourceRange,
    ) -> Type {
        match self.select_operator(site, operand, trait_name, symbol, None, range.clone()) {
            Some(view) => self.operator_output(operand, trait_name, &view),
            None => Type::Error,
        }
    }

    /// Why `symbol` is not defined for `ty`: the part that blocks a derived
    /// trait (01 §05.04.07), or the impl to write.
    pub(crate) fn missing_trait_message(
        &self,
        ty: &Type,
        trait_name: &str,
        symbol: &str,
    ) -> String {
        let mut base = self.resolve_type(ty);
        while let Type::Reference { target, .. } = base {
            base = self.resolve_type(&target);
        }
        let shown = display_type(&base);
        match self.derived_blocker(&base, trait_name) {
            Some(blocker) => format!(
                "`{shown}` has no `{trait_name}`, so `{symbol}` is not defined for it: {blocker}"
            ),
            None => format!(
                "`{shown}` has no `{trait_name}` impl, so `{symbol}` is not defined for it; add `when {trait_name}` to `{shown}`'s block"
            ),
        }
    }

    /// `a == b`: the operands' common type must have `Eq`.
    pub(crate) fn require_eq(&mut self, ty: &Type, range: SourceRange) {
        let ty = self.resolve_type(ty);
        if ty == HALF {
            return self.half_operand("equality", range);
        }
        if matches!(ty, Type::Variable(_) | Type::Error)
            || (!takes_operator_traits(&ty)
                && !matches!(ty, Type::Reference { .. } | Type::Tuple(_)))
        {
            return;
        }
        if !self.has_operator(&ty, "Eq") && !self.is_payload_free_union(&ty) {
            self.report_missing_operator(&ty, "Eq", "==", None, &[], range);
        }
    }

    /// Whether `ty` is a union none of whose variants holds a value, which
    /// compares with `==` without an `Eq` impl (01 §05.03 "Cheap
    /// variants").
    fn is_payload_free_union(&mut self, ty: &Type) -> bool {
        let Some(union) = self.union_of(ty) else {
            return false;
        };
        (0..union.variants.len()).all(|index| {
            union.variants[index].fields.is_none()
                && self.variant_field_types(&union, index).is_empty()
        })
    }

    /// `g[i]` on a type that takes operator traits, through references:
    /// `Output` of the `Index` impl whose `Idx` fits `i`.
    pub(crate) fn infer_index_operator(
        &mut self,
        site: NodeKey,
        value: &Type,
        index: &Type,
        range: SourceRange,
    ) -> Type {
        match self.select_operator(site, value, "Index", "[…]", Some(index), range.clone()) {
            Some(view) => self.operator_output(value, "Index", &view),
            None => Type::Error,
        }
    }

    /// `a op= b` on a type that takes operator traits.
    pub(crate) fn check_assignment_operator(
        &mut self,
        site: NodeKey,
        operator: BinaryOperator,
        target: &Type,
        value: &Type,
        range: SourceRange,
    ) {
        let (trait_name, symbol) = assignment_trait(operator).expect("an arithmetic operator");
        self.select_operator(site, target, trait_name, symbol, Some(value), range);
    }

    /// Why `g[i]` can't be written: `g`'s type takes operator traits and
    /// has no `IndexMut` impl.
    pub(crate) fn index_write_problem(&self, value: &Type) -> Option<String> {
        let value = unwrap_reference_type(self.resolve_type(value));
        if !takes_operator_traits(&value) {
            return None;
        }
        self.operator_views(&value, &prelude_trait("IndexMut"))
            .is_empty()
            .then(|| {
                format!(
                    "`{}` has no `IndexMut` impl, so its elements can't be written",
                    display_type(&value)
                )
            })
    }
}
