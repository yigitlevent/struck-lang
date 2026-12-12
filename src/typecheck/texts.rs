//! Text of unions whose every variant is a string literal (06 §15.05.01
//! "Text"): `Union.toText(value)` and `Union.tryFromText(text)`.

use super::*;
use crate::ast::{VariantDeclaration, VariantForm};
use crate::resolver::{ResolvedModule, SymbolKind};

/// The functions a union of string literals gets.
pub(crate) const TEXT_FUNCTIONS: [&str; 2] = ["toText", "tryFromText"];

/// The texts of a union whose every variant is a string literal, in
/// declaration order, or `None` for any other union.
pub(crate) fn union_texts(variants: &[VariantDeclaration]) -> Option<Vec<&str>> {
    let texts: Option<Vec<&str>> = variants
        .iter()
        .map(|variant| match (&variant.form, &variant.constant) {
            (VariantForm::Literal, Some(Literal::String(text))) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    texts.filter(|texts| !texts.is_empty())
}

impl TypeChecker<'_> {
    /// The union of string literals `expression` names as a type
    /// qualifier, when it declares no function `name` of its own:
    /// `Keyword` in `Keyword.toText(k)`.
    pub(crate) fn names_text_union_for(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
        name: &str,
    ) -> Option<SymbolKey> {
        if !TEXT_FUNCTIONS.contains(&name) || !matches!(expression.kind, ExpressionKind::Name(_)) {
            return None;
        }
        let key = self
            .references
            .get(&module.key(expression.id))
            .and_then(global_reference)?;
        let (_, declaration) = self.declarations.type_definitions.get(key)?;
        let TypeDefinition::Union(variants) = &declaration.definition else {
            return None;
        };
        (declaration.type_parameters.is_empty()
            && union_texts(variants).is_some()
            && self
                .method_type(&Type::Named(key.clone(), Vec::new()), name)
                .is_none())
        .then(|| key.clone())
    }

    /// `Union.toText(value)` or `Union.tryFromText(text)`.
    pub(crate) fn infer_text_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        name: &str,
        union: SymbolKey,
        arguments: &[Expression],
    ) -> Type {
        if name == "toText" {
            let key = self.project.modules[module_index].key(call.id);
            self.output.text_calls.insert(key);
        }
        let union_type = Type::Named(union, Vec::new());
        let text = Type::Reference {
            mutable: false,
            target: Box::new(Type::Str),
        };
        let (parameter, result) = if name == "toText" {
            (union_type, text)
        } else {
            (
                text,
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
            let module = &self.project.modules[module_index];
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
