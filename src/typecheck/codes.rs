//! Numeric codes of unions whose variants carry no data (06 §15.05 "Numeric codes").
//!
//! A literal integer variant's code is its own value, a named case with
//! `= n` has `n`, and one without takes the previous code plus one (the
//! first takes 0). Codes are unique (T0032) and fit the `@repr` integer
//! type, `i32` by default (T0069). An integer `@repr` or a written code on
//! a type that can't have codes is T0070. Such unions get `toRepr` and
//! `tryFromRepr`.

use super::*;
use crate::ast::{AttributeArgument, Declaration, VariantDeclaration, VariantForm};
use crate::resolver::{ResolvedModule, SymbolKind};

/// The codes of one union, in declaration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnionCodes {
    /// The `@repr` integer type, `i32` by default.
    pub repr: Type,
    /// Each variant's name (a literal variant's is its text) and code.
    pub codes: Vec<(String, i128)>,
}

/// The integer type names `@repr` takes for codes.
const INTEGER_REPRS: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128", "isize", "usize",
];

impl TypeChecker<'_> {
    /// Assigns and checks the codes of every union in the project, and
    /// rejects an integer `@repr` where there are none.
    pub(crate) fn collect_union_codes(&mut self) {
        for module_index in 0..self.project.modules.len() {
            let module = &self.project.modules[module_index];
            for declaration in &module.ast.declarations {
                let DeclarationKind::Type(type_decl) = &declaration.kind else {
                    continue;
                };
                let repr = self.integer_repr(module, declaration);
                let key = SymbolKey {
                    module: module.module_path.clone(),
                    name: type_decl.name.clone(),
                    kind: SymbolKind::Type,
                };
                let TypeDefinition::Union(variants) = &type_decl.definition else {
                    if let Some((_, span)) = repr {
                        self.no_codes(module, span, format!(
                            "an integer `@repr` gives a union's numeric codes their type, and `{}` is not a union",
                            type_decl.name
                        ));
                    }
                    continue;
                };
                if let Some(codes) = self.union_codes_of(module, &type_decl.name, variants, repr) {
                    self.declarations.union_codes.insert(key, codes);
                }
            }
        }
    }

    /// The integer type and span of `declaration`'s `@repr(intType)`, if
    /// it has one. `@repr(C)` is a layout request (`layout` checks it);
    /// any other argument is T0070.
    fn integer_repr(
        &mut self,
        module: &ResolvedModule,
        declaration: &Declaration,
    ) -> Option<(Type, crate::source::Span)> {
        let attribute = declaration
            .attributes
            .iter()
            .find(|attribute| attribute.name == "repr")?;
        let [AttributeArgument::Identifier(name)] = attribute.arguments.as_slice() else {
            return None;
        };
        if name == "C" {
            return None;
        }
        if !INTEGER_REPRS.contains(&name.as_str()) {
            self.no_codes(
                module,
                attribute.span,
                format!("`@repr({name})` is not a representation: use `@repr(C)` or an integer type such as `@repr(u8)`"),
            );
            return None;
        }
        Some((primitive_type(name)?, attribute.span))
    }

    fn union_codes_of(
        &mut self,
        module: &ResolvedModule,
        name: &str,
        variants: &[VariantDeclaration],
        repr: Option<(Type, crate::source::Span)>,
    ) -> Option<UnionCodes> {
        // A payload (an adopted schema's too), or a `bool`, `char` or
        // string literal variant.
        let adopts = |variant: &VariantDeclaration| {
            variant.is_named()
                && variant.fields.is_none()
                && variant.constant.is_none()
                && self.declarations.type_definitions.contains_key(&SymbolKey {
                    module: module.module_path.clone(),
                    name: variant.name.clone(),
                    kind: SymbolKind::Type,
                })
        };
        let blocker = variants.iter().find(|variant| {
            variant.fields.is_some()
                || adopts(variant)
                || (variant.form == VariantForm::Literal
                    && !matches!(variant.constant, Some(Literal::Integer(_))))
        });
        if let Some(blocker) = blocker {
            let message = |what: &str| {
                format!(
                    "{what}, but `{name}` has no numeric codes: variant `{}` is not a plain case or integer literal",
                    blocker.name
                )
            };
            if let Some((_, span)) = repr {
                self.no_codes(
                    module,
                    span,
                    message("an integer `@repr` types numeric codes"),
                );
            }
            for variant in variants
                .iter()
                .filter(|variant| variant.form == VariantForm::Named && variant.constant.is_some())
            {
                self.no_codes(
                    module,
                    variant.span,
                    message(&format!(
                        "variant `{}` declares a numeric code",
                        variant.name
                    )),
                );
            }
            return None;
        }
        let repr = repr.map_or(
            Type::Integer {
                signed: true,
                bits: 32,
            },
            |(ty, _)| ty,
        );
        let (maximum, negative_limit) = integer_limits(&repr).expect("an integer repr");
        let mut codes: Vec<(String, i128)> = Vec::with_capacity(variants.len());
        let mut first_at: BTreeMap<i128, (crate::source::Span, VariantForm)> = BTreeMap::new();
        let mut next = Some(0i128);
        // Whether the previous code failed: the implied codes after it are
        // not reported again.
        let mut after_failure = false;
        for variant in variants {
            if variant.constant.is_none() && after_failure {
                continue;
            }
            let code = match &variant.constant {
                Some(Literal::Integer(raw)) => literal_code(raw),
                _ => next,
            };
            let fits = code.is_some_and(|code| {
                if code < 0 {
                    code.unsigned_abs() <= negative_limit
                } else {
                    code.unsigned_abs() <= maximum
                }
            });
            let Some(code) = code.filter(|_| fits) else {
                let what = if variant.constant.is_some() {
                    format!("the code of variant `{}`", variant.name)
                } else {
                    format!(
                        "the implied code of variant `{}` (the previous code plus one)",
                        variant.name
                    )
                };
                self.error(
                    "T0069",
                    format!("{what} does not fit `{}`", display_type(&repr)),
                    module.source.range(variant.span),
                );
                next = None;
                after_failure = true;
                continue;
            };
            after_failure = false;
            if let Some((first, form)) = first_at.get(&code) {
                // Two equal literal variants are reported as duplicates.
                if (*form, variant.form) == (VariantForm::Literal, VariantForm::Literal) {
                    codes.push((variant.name.clone(), code));
                    next = code.checked_add(1);
                    continue;
                }
                let mut diagnostic = Diagnostic::error(
                    "T0032",
                    format!(
                        "variant `{}` has the numeric code {code}, as an earlier variant does",
                        variant.name
                    ),
                    module.source.range(variant.span),
                );
                diagnostic.related.push(crate::diagnostic::RelatedLocation {
                    message: "first declared here".to_owned(),
                    range: module.source.range(*first),
                });
                self.output.diagnostics.push(diagnostic);
            } else {
                first_at.insert(code, (variant.span, variant.form));
            }
            codes.push((variant.name.clone(), code));
            next = code.checked_add(1);
        }
        Some(UnionCodes { repr, codes })
    }

    fn no_codes(&mut self, module: &ResolvedModule, span: crate::source::Span, message: String) {
        self.error("T0070", message, module.source.range(span));
    }
}

/// The value of an integer literal code such as `-0x10` or `200_u16`, or
/// `None` when it is beyond `i128`.
pub(crate) fn literal_code(raw: &str) -> Option<i128> {
    let (digits, negative) = match raw.strip_prefix('-') {
        Some(digits) => (digits, true),
        None => (raw, false),
    };
    let magnitude = integer_literal_value(digits)?;
    if negative {
        0i128.checked_sub_unsigned(magnitude)
    } else {
        i128::try_from(magnitude).ok()
    }
}

/// The functions a union with numeric codes gets.
pub(crate) const REPR_FUNCTIONS: [&str; 2] = ["toRepr", "tryFromRepr"];

impl TypeChecker<'_> {
    /// The union `expression` names as a type qualifier, when it declares
    /// no function `name` of its own: `Status` in `Status.toRepr(s)`.
    pub(crate) fn names_union_for(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
        name: &str,
    ) -> Option<SymbolKey> {
        if !REPR_FUNCTIONS.contains(&name) || !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        let key = self
            .references
            .get(&module.key(expression.id))
            .and_then(global_reference)?;
        let (_, declaration) = self.declarations.type_definitions.get(key)?;
        let union = matches!(declaration.definition, TypeDefinition::Union(_))
            && declaration.type_parameters.is_empty();
        (union
            && self
                .method_type(&Type::Named(key.clone(), Vec::new()), name)
                .is_none())
        .then(|| key.clone())
    }

    /// `Union.toRepr(value)` or `Union.tryFromRepr(code)`.
    pub(crate) fn infer_repr_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        name: &str,
        union: SymbolKey,
        arguments: &[Expression],
    ) -> Type {
        let module = &self.project.modules[module_index];
        let range = module.source.range(callee.span);
        let union_type = Type::Named(union.clone(), Vec::new());
        let Some(codes) = self.declarations.union_codes.get(&union).cloned() else {
            // A union in a module with earlier errors has no codes recorded.
            let declared_in_error =
                self.declarations
                    .type_definitions
                    .get(&union)
                    .is_some_and(|(index, _)| {
                        self.module_has_prior_errors(&self.project.modules[*index])
                    });
            if declared_in_error {
                for argument in arguments {
                    self.infer_expression(module_index, argument, None);
                }
                return Type::Error;
            }
            self.error(
                "T0070",
                format!(
                    "`{}` has no numeric codes, so it has no `{name}`: only a union whose variants are plain cases or integer literals has them",
                    union.name
                ),
                range,
            );
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return Type::Error;
        };
        let (parameter, result) = if name == "toRepr" {
            (union_type, codes.repr)
        } else {
            (
                codes.repr,
                Type::Named(
                    SymbolKey {
                        module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                        name: "Option".to_owned(),
                        kind: SymbolKind::Type,
                    },
                    vec![union_type],
                ),
            )
        };
        if arguments.len() != 1 {
            self.error(
                "T0005",
                format!("function expects 1 arguments, got {}", arguments.len()),
                module.source.range(call.span),
            );
            for argument in arguments {
                self.infer_expression(module_index, argument, None);
            }
            return result;
        }
        let argument = &arguments[0];
        let actual = self.infer_expression(module_index, argument, Some(parameter.clone()));
        let argument_range = self.project.modules[module_index]
            .source
            .range(argument.span);
        self.unify(parameter, actual, argument_range, "argument");
        result
    }
}
