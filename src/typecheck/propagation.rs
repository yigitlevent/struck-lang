//! `|> try` and the unused-`Result` rule (03 §09.05). `e |> try` is the
//! `Ok`/`Some` value of `e`, or an early return
//! of its `Err`/`None`; the enclosing function must return the same kind,
//! with exactly the same error type. There is no implicit conversion.

use crate::ast::Expression;
use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::project::PRELUDE_MODULE;
use crate::resolver::{SymbolKey, SymbolKind};
use crate::source::Span;

use super::*;

/// What `try` unwraps: an `Option`, or a `Result` with its error type.
enum Fallible {
    Option,
    Result(Type),
}

impl<'a> TypeChecker<'a> {
    /// The type of `operand |> try`: the `Ok`/`Some` value.
    pub(crate) fn infer_try(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operand: &Expression,
    ) -> Type {
        let operand_type = self.infer_expression(module_index, operand, None);
        // A `Copy` `Option` or `Result` read through its reference.
        let operand_type = self.read_operand(module_index, operand, operand_type);
        let module = &self.project.modules[module_index];
        // `operand |> try` is reported at its `try` (03 §09.05 "Propagation
        // with `try`"); written in parentheses, at the whole stage.
        let span = match module.source.slice(expression.span) {
            Some(text) if text.ends_with("try") && expression.span.start == operand.span.start => {
                Span {
                    start: expression.span.end - 3,
                    end: expression.span.end,
                }
            }
            _ => expression.span,
        };
        let range = module.source.range(span);
        let returned = self
            .state
            .return_state
            .as_ref()
            .map(|state| state.ty.clone());
        let Some(returned) = returned else {
            self.error(
                "T0057",
                "`try` returns early from a function, so it is valid only inside one",
                range,
            );
            return Type::Error;
        };
        let returned = self.variant_union(&returned);
        let (value, unwrapped) = match self.fallible(&operand_type) {
            Some(found) => found,
            // An operand of unknown type takes the function's kind.
            None if matches!(self.resolve_type(&operand_type), Type::Variable(_)) => {
                let value = self.fresh_variable();
                let Some((_, kind)) = self.fallible(&returned) else {
                    return value;
                };
                let shell = fallible_type(&kind, value.clone());
                self.unify(shell, operand_type, range, "`try` operand");
                return value;
            }
            None => {
                if !matches!(self.resolve_type(&operand_type), Type::Error) {
                    self.error(
                        "T0056",
                        format!(
                            "`try` needs an `Option` or a `Result`, not `{}`",
                            display_type(&self.resolve_type(&operand_type))
                        ),
                        self.project.modules[module_index]
                            .source
                            .range(operand.span),
                    );
                }
                return Type::Error;
            }
        };
        match (self.fallible(&returned), &unwrapped) {
            // A function whose result is still inferred returns this kind.
            _ if matches!(self.resolve_type(&returned), Type::Variable(_)) => {
                let shell = fallible_type(&unwrapped, self.fresh_variable());
                self.unify(returned, shell, range, "`try` early return");
            }
            (Some(_), Fallible::Option) if self.is_prelude(&returned, "Option") => {}
            (Some((_, Fallible::Result(want))), Fallible::Result(have)) => {
                let (want, have) = (self.resolve_type(&want), self.resolve_type(have));
                if matches!(want, Type::Variable(_)) || matches!(have, Type::Variable(_)) {
                    self.unify(want, have, range, "`try` error type");
                } else if want != have
                    // A variant's errors are its union's (01 §05.03 "Cheap
                    // variants").
                    && want != self.variant_union(&have)
                    && !matches!(want, Type::Error)
                    && !matches!(have, Type::Error)
                {
                    self.error(
                        "T0057",
                        format!(
                            "`try` propagates errors of type `{}`, but the function returns errors of type `{}`; convert them with `Result.mapErr`",
                            display_type(&have),
                            display_type(&want)
                        ),
                        range,
                    );
                }
            }
            _ if matches!(self.resolve_type(&returned), Type::Error) => {}
            _ => {
                let (operand_kind, needed) = match unwrapped {
                    Fallible::Option => ("an `Option`", "an `Option<_>`"),
                    Fallible::Result(_) => ("a `Result`", "a `Result<_, E>` with the same `E`"),
                };
                self.error(
                    "T0057",
                    format!(
                        "`try` on {operand_kind} returns it early, so the function must return {needed}, not `{}`",
                        display_type(&self.resolve_type(&returned))
                    ),
                    range,
                );
            }
        }
        value
    }

    /// An expression statement whose value is a `Result` drops it
    /// silently, which is T0058; `let _ = expr;` discards it on purpose
    /// (03 §09.05).
    pub(crate) fn check_unused_result(&mut self, module_index: usize, ty: &Type, span: Span) {
        if !self.is_prelude(&self.variant_union(ty), "Result") {
            return;
        }
        let module = &self.project.modules[module_index];
        let mut diagnostic = Diagnostic::error(
            "T0058",
            "this `Result` is unused; handle it, propagate it with `try`, or discard it with `let _ = …;`",
            module.source.range(span),
        );
        diagnostic.repairs.push(Repair {
            label: "discard the `Result` with `let _ =`".to_owned(),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range: module.source.range(Span {
                    start: span.start,
                    end: span.start,
                }),
                replacement: "let _ = ".to_owned(),
            }],
        });
        self.output.diagnostics.push(diagnostic);
    }

    /// `Option<T>` as `(T, Option)`; `Result<T, E>` as `(T, Result(E))`.
    fn fallible(&self, ty: &Type) -> Option<(Type, Fallible)> {
        match self.variant_union(ty) {
            Type::Named(key, arguments) if is_prelude_key(&key, "Option") => {
                Some((arguments.first()?.clone(), Fallible::Option))
            }
            Type::Named(key, arguments) if is_prelude_key(&key, "Result") => Some((
                arguments.first()?.clone(),
                Fallible::Result(arguments.get(1)?.clone()),
            )),
            _ => None,
        }
    }

    fn is_prelude(&self, ty: &Type, name: &str) -> bool {
        matches!(self.resolve_type(ty), Type::Named(key, _) if is_prelude_key(&key, name))
    }
}

fn is_prelude_key(key: &SymbolKey, name: &str) -> bool {
    key.kind == SymbolKind::Type && key.name == name && key.module == [PRELUDE_MODULE]
}

/// `Option<value>`, or `Result<value, E>` with the given error type.
fn fallible_type(kind: &Fallible, value: Type) -> Type {
    let key = |name: &str| SymbolKey {
        module: vec![PRELUDE_MODULE.to_owned()],
        name: name.to_owned(),
        kind: SymbolKind::Type,
    };
    match kind {
        Fallible::Option => Type::Named(key("Option"), vec![value]),
        Fallible::Result(error) => Type::Named(key("Result"), vec![value, error.clone()]),
    }
}
