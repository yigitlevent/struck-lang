//! Numeric conversions (06 §15.09)
//! and the operator-trait methods of builtin types called by name.
//!
//! `T.from(x)` converts a number to the number type `T` without loss,
//! `T.fromLossy(x)` converts any number, and `T.tryFrom(x)` returns
//! `Option<T>` for an integer type `T`. `T.floor(x)` and the other
//! roundings take a float into an integer type `T`. They are static
//! methods the toolchain gives every number type, not prelude trait impls.

use super::bounds::{Bound, Candidate};
use super::operators::prelude_trait;
use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::project::PRELUDE_MODULE;
use crate::resolver::{ResolvedModule, SymbolKind};
use crate::source::SourceRange;

/// The conversion methods every number type has.
pub(crate) const CONVERSIONS: [&str; 3] = ["from", "fromLossy", "tryFrom"];

/// The roundings every integer type has (06 §15.09 "Float to integer"):
/// `i32.floor(x)` panics when the rounded float is no `i32`, and
/// `i32.tryFloor(x)` gives `None` instead.
pub(crate) const ROUNDINGS: [&str; 8] = [
    "floor", "ceil", "round", "trunc", "tryFloor", "tryCeil", "tryRound", "tryTrunc",
];

/// Whether `ty` is a type parameter bounded by `Number`, `Integer` or
/// `Float`: it converts as a number does, except by `from` (01 §05.04.09).
pub(crate) fn is_number_parameter(ty: &Type) -> bool {
    matches!(ty, Type::Parameter { bounds, .. }
        if bounds.iter().any(|bound| super::closures::NUMBER_BOUNDS.contains(&bound.as_str())))
}

/// Whether `name` is a conversion or a rounding a number type has built in.
pub(crate) fn is_number_conversion(name: &str) -> bool {
    CONVERSIONS.contains(&name) || ROUNDINGS.contains(&name)
}

/// The message of the panic `target.name(x)` gives when the rounded float
/// is no value of `target`, the same in every backend.
pub(crate) fn rounding_panic(name: &str, target: &Type) -> String {
    let target = display_type(target);
    format!("`{target}.{name}`: the float is NaN, infinite or past the range of `{target}`")
}

/// The rounding `name` does, as its plain name (`floor` for `tryFloor`), and
/// whether it is the `try` form; `None` for a name that is no rounding.
pub(crate) fn rounding(name: &str) -> Option<(&'static str, bool)> {
    let index = ROUNDINGS.iter().position(|rounding| *rounding == name)?;
    Some((ROUNDINGS[index % 4], index >= 4))
}

/// The prelude traits a builtin type may have built in, whose methods it
/// takes by name: `a.cmp(&b)`, `n.clone()`, `a.wrappingAdd(b)`.
const BUILTIN_TRAITS: [&str; 21] = [
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Neg",
    "Not",
    "AddAssign",
    "SubAssign",
    "MulAssign",
    "DivAssign",
    "RemAssign",
    "Eq",
    "Ord",
    "Clone",
    "Show",
    "Hash",
    "WrappingArithmetic",
    "SaturatingArithmetic",
    "CheckedArithmetic",
    "Rotate",
];

impl<'a> TypeChecker<'a> {
    /// The number type `expression` names as a type qualifier: `i32` in
    /// `i32.from(x)`.
    pub(crate) fn names_number_type(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> Option<Type> {
        if !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        // `T.fromLossy(n)` in a body generic over `T: Number`.
        if let Some(crate::resolver::ReferenceTarget::Local { node, .. }) =
            self.references.get(&module.key(expression.id))
        {
            let parameter = self.parameter_type(*node);
            return is_number_parameter(&parameter).then_some(parameter);
        }
        let key = self
            .references
            .get(&module.key(expression.id))
            .and_then(global_reference)?;
        if key.module != ["builtin"] || key.kind != SymbolKind::Type {
            return None;
        }
        primitive_type(&key.name).filter(|ty| is_numeric(ty) || *ty == HALF)
    }

    /// `target.name(arguments)`, one of `CONVERSIONS`.
    pub(crate) fn infer_conversion(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        name: &str,
        target: Type,
        arguments: &[Expression],
    ) -> Type {
        let range = self.project.modules[module_index].source.range(callee.span);
        let result = if name == "tryFrom" {
            Type::Named(
                SymbolKey {
                    module: vec![PRELUDE_MODULE.to_owned()],
                    name: "Option".to_owned(),
                    kind: SymbolKind::Type,
                },
                vec![target.clone()],
            )
        } else {
            target.clone()
        };
        if arguments.len() != 1 {
            self.error(
                "T0005",
                format!("function expects 1 arguments, got {}", arguments.len()),
                self.project.modules[module_index].source.range(call.span),
            );
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return result;
        }
        let argument = &arguments[0];
        // `u8.from(200)`: the literal is a `u8`, and must fit it. A suffix
        // gives the literal its own type (`i64.from(5i32)`).
        let hint = (name == "from"
            && infer::is_number_literal(argument)
            && !has_suffixed_literal(argument))
        .then(|| target.clone());
        let source = self.infer_expression(module_index, argument, hint);
        if name == "from" && self.pending_literal(&source).is_some() {
            self.unify(target.clone(), source.clone(), range.clone(), "conversion");
        }
        let mut source = self.resolve_type(&source);
        // A view of a number converts the number it views.
        if matches!(source, Type::Reference { .. }) {
            if let Some((value, elaboration)) = self.read_chain(&source) {
                let module = &self.project.modules[module_index];
                self.output
                    .elaborations
                    .insert(module.key(argument.id), elaboration);
                source = value;
            }
        }
        self.check_conversion(name, &source, &target, range);
        result
    }

    /// The type of `target.name` named as a value, one of `CONVERSIONS`
    /// (03 §09.01 rule 7): `Fn(S) -> target`, its source `S` from the
    /// expected `Fn` type and checked as a call's argument would be.
    pub(crate) fn infer_conversion_value(
        &mut self,
        module_index: usize,
        expression: &Expression,
        name: &str,
        target: Type,
        expected: Option<&Type>,
    ) -> Type {
        let range = self.project.modules[module_index]
            .source
            .range(expression.span);
        let result = if name == "tryFrom" {
            super::infer::prelude_type("Option", vec![target.clone()])
        } else {
            target.clone()
        };
        let source = self
            .expected_function(expected)
            .and_then(|(parameters, _)| match parameters.as_slice() {
                [parameter] => Some(self.resolve_type(parameter)),
                _ => None,
            })
            .filter(|source| !matches!(source, Type::Variable(_)));
        let Some(source) = source else {
            self.error(
                "T0003",
                format!(
                    "nothing fixes the type `{}.{name}` converts from; pass it where an `Fn` bound gives it, or call it",
                    display_type(&target)
                ),
                range,
            );
            return Type::Error;
        };
        // A view of a number converts the number it views, as a call's
        // argument does.
        let number = match &source {
            Type::Reference { .. } => self
                .read_chain(&source)
                .map_or_else(|| source.clone(), |(value, _)| value),
            _ => source.clone(),
        };
        self.check_conversion(name, &number, &target, range);
        Type::Function(vec![source], Box::new(result))
    }

    /// The errors of converting a `source` into `target` with `name`.
    fn check_conversion(&mut self, name: &str, source: &Type, target: &Type, range: SourceRange) {
        let (source, target) = (source.clone(), target.clone());
        // A `char` is a Unicode scalar value, below 2^21: `from` takes it
        // into an integer type of at least 32 bits.
        if name == "from" && source == Type::Char {
            if !matches!(target, Type::Integer { bits, .. } if bits >= 32) {
                self.error(
                    "T0059",
                    format!(
                        "`{}.from` converts a `char` only into an integer type of at least 32 bits, such as `u32`",
                        display_type(&target)
                    ),
                    range,
                );
            }
            return;
        }
        if target == HALF || source == HALF {
            self.check_half_conversion(name, &source, &target, range);
            return;
        }
        let numeric = is_numeric(&source)
            || is_number_parameter(&source)
            || self.pending_literal(&source).is_some();
        let target_text = display_type(&target);
        let problem = if source == Type::Error {
            None
        } else if !numeric {
            Some(format!(
                "`{target_text}.{name}` converts a number, not `{}`",
                display_type(&source)
            ))
        } else if name == "tryFrom" && !is_integer(&target) && !is_number_parameter(&target) {
            Some(format!(
                "`tryFrom` converts to an integer type; use `{target_text}.from` or `{target_text}.fromLossy` for `{target_text}`"
            ))
        } else if name == "from" && (is_number_parameter(&source) || is_number_parameter(&target)) {
            // Whether it loses nothing depends on the instance (01 §05.04.09).
            Some(format!(
                "`{target_text}.from` converts only without loss, and a `{}` may not fit in `{target_text}` in every instance; use `{target_text}.fromLossy` or `{target_text}.tryFrom`",
                display_type(&source)
            ))
        } else if name == "from" && is_numeric(&source) && !widens(&source, &target) {
            Some(format!(
                "`{target_text}.from` converts only without loss, and a `{}` may not fit in `{target_text}`; use `{target_text}.fromLossy` or `{target_text}.tryFrom`",
                display_type(&source)
            ))
        } else {
            None
        };
        if let Some(message) = problem {
            let mut diagnostic = Diagnostic::error("T0059", message, range.clone());
            if name == "from" && numeric {
                diagnostic
                    .repairs
                    .push(rename_method(&range, name, "fromLossy"));
            }
            self.output.diagnostics.push(diagnostic);
        }
    }

    /// A conversion into or out of `f16`, a float for storage (06 §15.09.06):
    /// `f16.fromLossy` takes an `f32` or `f64`, and `f32.from` or `f64.from`
    /// takes an `f16` back. No integer converts to or from it.
    fn check_half_conversion(
        &mut self,
        name: &str,
        source: &Type,
        target: &Type,
        range: SourceRange,
    ) {
        if *source == Type::Error {
            return;
        }
        let float_source =
            is_float(source) || matches!(self.pending_literal(source), Some((_, true)));
        let target_text = display_type(target);
        let source_text = display_type(source);
        let problem = if *target == HALF && *source == HALF {
            (name == "tryFrom").then(|| {
                "`tryFrom` converts to an integer type; use `f16.from` for `f16`".to_owned()
            })
        } else if *target == HALF {
            if !float_source {
                Some(format!(
                    "`f16.{name}` converts an `f32` or an `f64`, not `{source_text}`; convert through `f32`"
                ))
            } else if name == "fromLossy" {
                None
            } else {
                Some(format!(
                    "`f16.{name}` may lose precision: an `f16` holds fewer values than a float; use `f16.fromLossy`"
                ))
            }
        } else if is_float(target) && name != "tryFrom" {
            None
        } else {
            Some(format!(
                "an `f16` converts only into `f32` or `f64`, not `{target_text}`; convert through `f32`"
            ))
        };
        if let Some(message) = problem {
            let mut diagnostic = Diagnostic::error("T0059", message, range.clone());
            if *target == HALF && float_source && name == "from" {
                diagnostic
                    .repairs
                    .push(rename_method(&range, name, "fromLossy"));
            }
            self.output.diagnostics.push(diagnostic);
        }
    }

    /// `target.name(arguments)`, one of `ROUNDINGS`: a float rounded into
    /// the integer type `target` (06 §15.09 "Float to integer"). The
    /// argument's float type comes from the argument; a literal with no
    /// suffix defaults as any literal does.
    pub(crate) fn infer_rounding(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        name: &str,
        target: Type,
        arguments: &[Expression],
    ) -> Type {
        let range = self.project.modules[module_index].source.range(callee.span);
        let tries = rounding(name).is_some_and(|(_, tries)| tries);
        let result = if tries {
            Type::Named(
                SymbolKey {
                    module: vec![PRELUDE_MODULE.to_owned()],
                    name: "Option".to_owned(),
                    kind: SymbolKind::Type,
                },
                vec![target.clone()],
            )
        } else {
            target.clone()
        };
        if arguments.len() != 1 {
            self.error(
                "T0005",
                format!("function expects 1 arguments, got {}", arguments.len()),
                self.project.modules[module_index].source.range(call.span),
            );
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return result;
        }
        let argument = &arguments[0];
        let source = self.infer_expression(module_index, argument, None);
        let mut source = self.resolve_type(&source);
        // A view of a float rounds the float it views.
        if matches!(source, Type::Reference { .. }) {
            if let Some((value, elaboration)) = self.read_chain(&source) {
                let module = &self.project.modules[module_index];
                self.output
                    .elaborations
                    .insert(module.key(argument.id), elaboration);
                source = value;
            }
        }
        let float = is_float(&source) || matches!(self.pending_literal(&source), Some((_, true)));
        let target_text = display_type(&target);
        let problem = if !is_integer(&target) {
            Some(format!(
                "`{name}` rounds a float into an integer type, and `{target_text}` is a float; use `{target_text}.from` or `{target_text}.fromLossy`"
            ))
        } else if source == Type::Error || float {
            None
        } else if source == HALF {
            Some(format!(
                "`{target_text}.{name}` rounds an `f32` or an `f64`, not an `f16`; convert it with `f32.from` first"
            ))
        } else if self.pending_literal(&source).is_some() {
            Some(format!(
                "`{target_text}.{name}` rounds a float, not an integer literal; write it as a float (`1.0`)"
            ))
        } else {
            Some(format!(
                "`{target_text}.{name}` rounds a float, not `{}`; use `{target_text}.from`, `{target_text}.fromLossy` or `{target_text}.tryFrom`",
                display_type(&source)
            ))
        };
        if let Some(message) = problem {
            self.error("T0059", message, range);
        }
        result
    }

    /// The method `name` of a prelude operator trait or `Clone` that the
    /// builtin type `ty` has built in, typed for `ty`.
    pub(crate) fn builtin_trait_method(
        &mut self,
        ty: &Type,
        name: &str,
        range: &SourceRange,
        site: NodeKey,
    ) -> Option<Candidate> {
        // A record or a union has only the traits it derives (01 §05.04.07).
        let derived_only = match ty {
            Type::Named(key, _) => self.is_derived_named(key),
            _ => false,
        };
        if operators::takes_operator_traits(ty) && !derived_only {
            return None;
        }
        // `let n = 1; n.addAssign(2);`: the literal takes its default type.
        let ty = &match self.pending_literal(ty) {
            Some((variable, float)) if self.is_builtin_trait_method(name) => {
                self.default_literal_variable(variable, float);
                self.resolve_type(ty)
            }
            _ => ty.clone(),
        };
        let bounds: Vec<Bound> = BUILTIN_TRAITS
            .iter()
            .filter_map(|trait_name| {
                let trait_key = prelude_trait(trait_name);
                let (arguments, associated) = self.builtin_implementation(ty, &trait_key)?;
                Some(Bound {
                    trait_key,
                    arguments,
                    associated,
                })
            })
            .collect();
        let mut candidates = self.methods_of_bounds(ty.clone(), bounds, name, range, None, site);
        // The builtin type implements the trait: an impl, not a bound.
        (candidates.len() == 1).then(|| Candidate {
            via: MethodVia::Impl,
            ..candidates.remove(0)
        })
    }

    /// Whether one of `BUILTIN_TRAITS` declares a method `name`.
    fn is_builtin_trait_method(&self, name: &str) -> bool {
        BUILTIN_TRAITS.iter().any(|trait_name| {
            self.declarations
                .trait_definitions
                .get(&prelude_trait(trait_name))
                .is_some_and(|(_, declaration)| {
                    declaration.methods.iter().any(|method| method.name == name)
                })
        })
    }
}

/// Whether every value of the number type `source` is exactly a value of
/// `target`. `isize` and `usize` are at least 16 bits and at most 64.
pub(crate) fn widens(source: &Type, target: &Type) -> bool {
    if source == target {
        return true;
    }
    match (source, target) {
        (
            Type::Integer {
                signed: from_signed,
                bits: from_bits,
            },
            Type::Integer { signed, bits },
        ) => {
            (from_signed == signed && from_bits <= bits)
                || (!from_signed && *signed && from_bits < bits)
        }
        (
            Type::Integer {
                signed: false,
                bits,
            },
            Type::Usize,
        ) => *bits <= 16,
        (Type::Integer { signed, bits }, Type::Isize) => *bits <= if *signed { 16 } else { 8 },
        (Type::Usize, Type::Integer { signed, bits }) => *bits >= 64 && (!signed || *bits > 64),
        (Type::Isize, Type::Integer { signed: true, bits }) => *bits >= 64,
        (Type::Integer { bits, .. }, Type::Float { bits: 32 }) => *bits <= 16,
        (Type::Integer { bits, .. }, Type::Float { bits: 64 }) => *bits <= 32,
        (Type::Float { bits: 32 }, Type::Float { bits: 64 }) => true,
        (Type::Float { bits: 16 }, Type::Float { bits: 32 | 64 }) => true,
        _ => false,
    }
}

fn is_integer(ty: &Type) -> bool {
    matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize)
}

/// Replaces the method name at the end of `callee`.
fn rename_method(callee: &SourceRange, old: &str, new: &str) -> Repair {
    Repair {
        label: format!("convert with `{new}`, which may lose precision or wrap"),
        certainty: RepairCertainty::Suggested,
        edits: vec![TextEdit {
            range: SourceRange {
                start_byte: callee.end_byte - old.len() as u32,
                ..callee.clone()
            },
            replacement: new.to_owned(),
        }],
    }
}

/// Whether a number literal expression has a literal with a type suffix
/// (`7u8`, `0.1f32`).
fn has_suffixed_literal(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Literal(Literal::Integer(text)) => text.contains(['i', 'u']),
        ExpressionKind::Literal(Literal::Float(text)) => {
            text.ends_with("f32") || text.ends_with("f64")
        }
        ExpressionKind::Unary { operand, .. } => has_suffixed_literal(operand),
        ExpressionKind::Binary { left, right, .. } => {
            has_suffixed_literal(left) || has_suffixed_literal(right)
        }
        _ => false,
    }
}
