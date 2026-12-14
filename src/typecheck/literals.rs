//! A number literal bound without an annotation (`let i = 0;`) takes its
//! type from its first use (06
//! §15.09): `i < n` with `n: usize` makes `i` a `usize`. Until then
//! the binding holds a literal variable, which meets only numbers of its
//! kind; with no such use it becomes `i32` (`f32` for a float) once the
//! function bodies are checked. Range checks on its literals wait until then.

use crate::source::Span;

use super::infer::{has_float_literal, is_number_literal};
use super::*;

/// A check that needs the final type of a literal variable.
pub(super) enum PendingLiteralCheck {
    /// `300` must fit the type: T0029.
    Integer {
        module_index: usize,
        raw: String,
        negative: bool,
        ty: Type,
        span: Span,
    },
    /// `1e40` must fit `f32`: T0029.
    Float {
        module_index: usize,
        raw: String,
        ty: Type,
        span: Span,
    },
    /// `-i` needs a signed type: T0019.
    Signed {
        module_index: usize,
        ty: Type,
        span: Span,
    },
}

impl<'a> TypeChecker<'a> {
    /// The type a binding's value is checked against when it is an
    /// unannotated number made of unsuffixed literals: a fresh literal
    /// variable. `None` for any other binding.
    pub(crate) fn literal_binding_type(&mut self, binding: &Binding) -> Option<Type> {
        if binding.annotation.is_some()
            || binding.mode != BindingMode::Value
            || !is_number_literal(&binding.value)
            || has_suffixed_literal(&binding.value)
        {
            return None;
        }
        let ty = self.fresh_variable();
        if let Type::Variable(variable) = ty {
            self.deferred
                .literal_variables
                .insert(variable, has_float_literal(&binding.value));
        }
        Some(ty)
    }

    /// The literal variable `ty` resolves to, with whether it is a float.
    pub(crate) fn pending_literal(&self, ty: &Type) -> Option<(u32, bool)> {
        match self.resolve_type(ty) {
            Type::Variable(variable) => self
                .deferred
                .literal_variables
                .get(&variable)
                .map(|float| (variable, *float)),
            _ => None,
        }
    }

    /// The type a number literal may take from `ty`: a number, or a
    /// literal variable that has not met one yet.
    pub(crate) fn number_hint(&self, ty: Option<&Type>) -> Option<Type> {
        let ty = match self.written_type(ty?) {
            // A number lent to a read takes the number's type, as a bare
            // literal does (06 §15.09).
            Type::Reference {
                mutable: false,
                target,
            } => self.resolve_type(&target),
            ty => ty,
        };
        (is_numeric(&ty) || self.pending_literal(&ty).is_some()).then_some(ty)
    }

    /// `ty` resolved, and read through when it is the `ViewMut<T>` an
    /// assignment writes through: `flag = -1` with `flag: ViewMut<isize>`
    /// writes an `isize` (02 §06.01.07).
    pub(crate) fn written_type(&self, ty: &Type) -> Type {
        match self.resolve_type(ty) {
            Type::Reference {
                mutable: true,
                target,
            } if self.state.write_through.is_some() => self.resolve_type(&target),
            Type::Named(key, arguments)
                if self.state.write_through.is_some()
                    && super::writes_through(&key)
                    && !arguments.is_empty() =>
            {
                self.resolve_type(&arguments[0])
            }
            ty => ty,
        }
    }

    /// Whether a number hint is a float type or a float literal variable.
    pub(crate) fn is_float_hint(&self, ty: &Type) -> bool {
        match self.pending_literal(ty) {
            Some((_, float)) => float,
            None => is_float(&self.resolve_type(ty)),
        }
    }

    /// Unifies when either side is a literal variable; `None` leaves the
    /// pair to `unify`. A variable meeting a number of its kind becomes it.
    /// Meeting anything else, it first becomes its default, so the mismatch
    /// reads `expected u8, found str` rather than naming a variable.
    pub(crate) fn meet_literal_variable(&mut self, left: &Type, right: &Type) -> Option<Type> {
        let (variable, float, other) =
            match (self.pending_literal(left), self.pending_literal(right)) {
                (Some((left_variable, left_float)), Some((right_variable, right_float))) => {
                    if left_variable == right_variable {
                        return Some(left.clone());
                    }
                    if left_float == right_float {
                        self.state
                            .substitutions
                            .insert(right_variable, Type::Variable(left_variable));
                        return Some(Type::Variable(left_variable));
                    }
                    self.default_literal_variable(left_variable, left_float);
                    return None;
                }
                (Some((variable, float)), None) => (variable, float, right),
                (None, Some((variable, float))) => (variable, float, left),
                (None, None) => return None,
            };
        match self.resolve_type(other) {
            Type::Error => None,
            // A plain unknown waits with the literal variable.
            Type::Variable(unknown) => {
                self.bind_variable(unknown, Type::Variable(variable));
                Some(Type::Variable(variable))
            }
            ty if is_number_of_kind(&ty, float) => {
                self.bind_variable(variable, ty.clone());
                Some(ty)
            }
            _ => {
                self.default_literal_variable(variable, float);
                None
            }
        }
    }

    pub(crate) fn default_literal_variable(&mut self, variable: u32, float: bool) {
        let ty = if float {
            Type::Float { bits: 32 }
        } else {
            Type::Integer {
                signed: true,
                bits: 32,
            }
        };
        self.bind_variable(variable, ty);
    }

    /// Gives every literal variable no use has fixed its default, then
    /// runs the checks that waited for the final types.
    pub(crate) fn default_literal_variables(&mut self) {
        let open: Vec<(u32, bool)> = self
            .deferred
            .literal_variables
            .iter()
            .filter(|(variable, _)| {
                matches!(
                    self.resolve_type(&Type::Variable(**variable)),
                    Type::Variable(_)
                )
            })
            .map(|(variable, float)| (*variable, *float))
            .collect();
        for (variable, float) in open {
            let root = match self.resolve_type(&Type::Variable(variable)) {
                Type::Variable(root) => root,
                _ => continue,
            };
            self.default_literal_variable(root, float);
        }
        for check in std::mem::take(&mut self.deferred.pending_literal_checks) {
            match check {
                PendingLiteralCheck::Integer {
                    module_index,
                    raw,
                    negative,
                    ty,
                    span,
                } => {
                    let ty = self.resolve_type(&ty);
                    self.check_integer_literal(module_index, &raw, negative, &ty, span)
                }
                PendingLiteralCheck::Float {
                    module_index,
                    raw,
                    ty,
                    span,
                } => {
                    let ty = self.resolve_type(&ty);
                    self.check_float_literal(module_index, &raw, &ty, span)
                }
                PendingLiteralCheck::Signed {
                    module_index,
                    ty,
                    span,
                } => self.require_signed(module_index, &ty, span),
            }
        }
    }

    /// `-x` needs a signed type: T0019 for an unsigned one. A literal
    /// variable is checked once its type is known.
    pub(crate) fn require_signed(&mut self, module_index: usize, ty: &Type, span: Span) {
        if self.pending_literal(ty).is_some() {
            self.deferred
                .pending_literal_checks
                .push(PendingLiteralCheck::Signed {
                    module_index,
                    ty: ty.clone(),
                    span,
                });
            return;
        }
        let resolved = self.resolve_type(ty);
        if !matches!(resolved, Type::Integer { signed: false, .. } | Type::Usize) {
            return;
        }
        let module = &self.project.modules[module_index];
        self.error(
            "T0019",
            format!(
                "negation requires a signed type, found `{}`",
                display_type(&resolved)
            ),
            module.source.range(span),
        );
    }
}

fn is_number_of_kind(ty: &Type, float: bool) -> bool {
    if float {
        is_float(ty)
    } else {
        matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize)
    }
}

fn has_suffixed_literal(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Literal(Literal::Integer(raw)) => integer_suffix(raw).is_some(),
        ExpressionKind::Literal(Literal::Float(raw)) => float_suffix(raw).is_some(),
        ExpressionKind::Unary { operand, .. } => has_suffixed_literal(operand),
        ExpressionKind::Binary { left, right, .. } => {
            has_suffixed_literal(left) || has_suffixed_literal(right)
        }
        _ => false,
    }
}
