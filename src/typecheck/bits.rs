//! Bit operators on integers (01 §05.04.08): `&`, `|`
//! and `^` take two integers of one type, `<<` and `>>` an integer and a
//! `u32`, and a type that takes operator traits calls `BitAnd.bitAnd` and
//! the like.

use super::*;
use crate::ast::BinaryOperator;

/// The shift amount's type: `x << n` takes `n: u32`.
pub(crate) const SHIFT_AMOUNT: Type = Type::Integer {
    signed: false,
    bits: 32,
};

pub(crate) fn is_shift(operator: BinaryOperator) -> bool {
    matches!(
        operator,
        BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight
    )
}

pub(crate) fn is_bit_operator(operator: BinaryOperator) -> bool {
    is_shift(operator)
        || matches!(
            operator,
            BinaryOperator::BitAnd | BinaryOperator::BitOr | BinaryOperator::BitXor
        )
}

fn is_integer(ty: &Type) -> bool {
    matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize)
}

/// What a `bool` writes for the bit operator `symbol`, if anything.
fn boolean_form(symbol: &str) -> Option<&'static str> {
    match symbol {
        "&" | "&=" => Some("&&"),
        "|" | "|=" => Some("||"),
        "^" | "^=" => Some("!="),
        _ => None,
    }
}

impl TypeChecker<'_> {
    /// `!a`: a `bool`'s negation, or an integer with every bit flipped.
    pub(crate) fn infer_not(
        &mut self,
        module_index: usize,
        operand: &Expression,
        operand_type: Type,
    ) -> Type {
        let integer_literal = matches!(self.pending_literal(&operand_type), Some((_, false)));
        if integer_literal || is_integer(&self.resolve_type(&operand_type)) {
            return operand_type;
        }
        let module = &self.project.modules[module_index];
        self.unify(
            operand_type,
            Type::Bool,
            module.source.range(operand.span),
            "logical negation",
        );
        Type::Bool
    }

    /// `a & b`, `a | b`, `a ^ b`, `a << n` and `a >> n`.
    pub(crate) fn infer_bit_operator(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operator: BinaryOperator,
        (left, right): (&Expression, &Expression),
        (left_type, right_type): (Type, Type),
    ) -> Type {
        let module = &self.project.modules[module_index];
        if operators::takes_operator_traits(&self.resolve_type(&left_type)) {
            return self.infer_arithmetic_operator(
                module.key(expression.id),
                operator,
                &left_type,
                &right_type,
                module.source.range(expression.span),
            );
        }
        let (_, symbol) = operators::arithmetic_trait(operator).expect("a bit operator");
        if is_shift(operator) {
            self.unify(
                SHIFT_AMOUNT,
                right_type,
                module.source.range(right.span),
                "shift amount",
            );
            self.require_integer(module_index, &left_type, left.span, symbol);
            return left_type;
        }
        let common = self.unify(
            left_type,
            right_type,
            module.source.range(expression.span),
            "bit operands",
        );
        self.require_integer(module_index, &common, expression.span, symbol);
        common
    }

    /// An operand of the bit operator `symbol` must be an integer: T0019
    /// otherwise, with the `bool` form when the operand is a `bool`.
    pub(crate) fn require_integer(
        &mut self,
        module_index: usize,
        ty: &Type,
        span: Span,
        symbol: &str,
    ) {
        let module = &self.project.modules[module_index];
        if let Some((_, float)) = self.pending_literal(ty) {
            if !float {
                return;
            }
        }
        let resolved = self.resolve_type(ty);
        match resolved {
            Type::Error => {}
            Type::Variable(_) if self.pending_literal(ty).is_none() => {
                self.deferred.numeric_constraints.push(NumericConstraint {
                    ty: ty.clone(),
                    range: module.source.range(span),
                    context: format!("`{symbol}`"),
                    integer: true,
                });
            }
            ty if is_integer(&ty) => {}
            ty => {
                let hint = match (&ty, boolean_form(symbol)) {
                    (Type::Bool, Some(form)) => format!("; a `bool` uses `{form}`"),
                    _ => String::new(),
                };
                let found = if self.pending_literal(&ty).is_some() {
                    "a float literal".to_owned()
                } else {
                    format!("`{}`", display_type(&ty))
                };
                self.error(
                    "T0019",
                    format!("`{symbol}` requires an integer type, found {found}{hint}"),
                    module.source.range(span),
                );
            }
        }
    }
}
