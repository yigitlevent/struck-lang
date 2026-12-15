//! Derived impls (01 §05.04.07): a record, a union or a tuple has `Clone`,
//! `Eq`, `Hash`, `Ord` and `Show` when it has no impl of the trait and every part
//! has it. The rule is answered where built-in impls are, on demand; a type
//! being answered is assumed to have the trait, so a recursive type
//! qualifies. `@derive(…)` is not an attribute, and is reported where it is
//! written from habit.

use super::*;
use crate::ast::{AttributeArgument, DeclarationKind};
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::project::{known, PRELUDE_MODULE};
use crate::resolver::SymbolKind;
use crate::source::Span;

/// The traits a type has from its parts.
pub(crate) const DERIVED_TRAITS: [&str; 5] = ["Clone", "Eq", "Hash", "Ord", "Show"];

/// One part of a type that a derived impl reaches: a field of a record, a
/// field of a variant, or an element of a tuple. Its type is written in the
/// declaration's own type parameters.
#[derive(Clone, Debug)]
pub(crate) struct DerivedPart {
    pub(crate) variant: Option<String>,
    pub(crate) name: String,
    pub(crate) ty: Type,
}

impl DerivedPart {
    /// How a message names the part: "its field `tags`".
    fn describe(&self, ty: &Type) -> String {
        match &self.variant {
            Some(variant) => format!(
                "its variant `{variant}`'s field `{}` (`{}`)",
                self.name,
                display_type(ty)
            ),
            None if self.name == NOMINAL_FIELD => {
                format!("its base type `{}`", display_type(ty))
            }
            None if self.name.parse::<usize>().is_ok() => {
                format!("its element {} (`{}`)", self.name, display_type(ty))
            }
            None => format!("its field `{}` (`{}`)", self.name, display_type(ty)),
        }
    }
}

/// Whether a type has a derived trait.
#[derive(Clone)]
pub(crate) enum Derived {
    /// It has the trait from its parts.
    Has,
    /// The part, with its type, that lacks the trait.
    Lacks(Box<DerivedPart>, Type),
    /// The rule doesn't reach the type.
    Outside,
}

/// What is known of types' derived traits, so each is decided once (01
/// §05.04.07). A type that lacks one lacks it for good. A type found to
/// have one while others were still being decided has it only if they
/// do: it is kept apart until the outermost question is answered, then
/// kept for good if the answer is yes and dropped if no.
#[derive(Default)]
pub(super) struct DerivedMemo {
    decided: BTreeMap<(Type, String), Derived>,
    provisional: BTreeSet<(Type, String)>,
}

/// Whether the answer for `ty` holds wherever it is asked: no inference
/// variable a later step may bind, no closure whose captures may grow,
/// and no type parameter or projection, whose bounds depend on where
/// the question is asked.
fn plain(ty: &Type) -> bool {
    match ty {
        Type::Variable(_)
        | Type::Closure { .. }
        | Type::Parameter { .. }
        | Type::Projection { .. } => false,
        Type::Function(parameters, result)
        | Type::DynamicFunction {
            parameters, result, ..
        } => parameters.iter().all(plain) && plain(result),
        Type::Reference { target, .. } => plain(target),
        Type::DynamicTrait { .. } => ty.dynamic_trait_types().into_iter().all(plain),
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().all(plain),
        _ => true,
    }
}

/// Whether `key` is a type the rule reaches: one outside the prelude, or
/// one of the prelude's listed types.
pub(crate) fn derives(key: &SymbolKey) -> bool {
    key.module != [PRELUDE_MODULE] || known::DERIVING_PRELUDE_TYPES.contains(&key.name.as_str())
}

impl<'a> TypeChecker<'a> {
    /// Records each type's parts, converted once, after the impls are
    /// known; and reports `@derive` (W0005, T0095).
    pub(crate) fn collect_derived_parts(&mut self) {
        let keys: Vec<SymbolKey> = self
            .declarations
            .type_definitions
            .keys()
            .filter(|key| derives(key))
            .cloned()
            .collect();
        for key in keys {
            let Some((module_index, declaration)) =
                self.declarations.type_definitions.get(&key).cloned()
            else {
                continue;
            };
            let mut parts = Vec::new();
            match &declaration.definition {
                TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                    for field in fields {
                        let ty = self.declared_type(module_index, &field.ty);
                        parts.push(DerivedPart {
                            variant: None,
                            name: field.name.clone(),
                            ty,
                        });
                    }
                }
                TypeDefinition::Alias(_) => {}
                // Its base is its one part; `Show` is not derived for it
                // (01 §05.07).
                TypeDefinition::Nominal(base) => {
                    let ty = self.declared_type(module_index, base);
                    parts.push(DerivedPart {
                        variant: None,
                        name: NOMINAL_FIELD.to_owned(),
                        ty,
                    });
                }
                TypeDefinition::Union(variants) => {
                    for variant in variants {
                        let Some((declared_in, fields)) = self.variant_fields(variant) else {
                            continue;
                        };
                        for field in fields {
                            let ty = self.declared_type(declared_in, &field.ty);
                            parts.push(DerivedPart {
                                variant: Some(variant.name.clone()),
                                name: field.name.clone(),
                                ty,
                            });
                        }
                    }
                }
            }
            self.declarations.derived_parts.insert(key, parts);
        }
        self.report_derive_attributes();
    }

    /// `@derive(…)` on a type: W0005 when it names only derived traits,
    /// T0095 for `copy` or any other name.
    fn report_derive_attributes(&mut self) {
        let project = self.project;
        for module in &project.modules {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Type(ty) = &declaration.kind else {
                    continue;
                };
                for attribute in declaration.attributes.iter().filter(|a| a.name == "derive") {
                    let range = module.source.range(attribute.span);
                    let names: Vec<String> = attribute
                        .arguments
                        .iter()
                        .map(|argument| match argument {
                            AttributeArgument::Identifier(name) => name.clone(),
                            AttributeArgument::Literal(_) => String::new(),
                        })
                        .collect();
                    if names.iter().any(|name| name == "copy") {
                        self.error(
                            "T0095",
                            format!(
                                "`Copy` is stated with `when Copy;` in `{}`'s block, not with `@derive` (01 §05.04.07)",
                                ty.name
                            ),
                            range,
                        );
                    } else if let Some(other) = names
                        .iter()
                        .find(|name| !known::DERIVED_ATTRIBUTE_NAMES.contains(&name.as_str()))
                    {
                        let shown = if other.is_empty() { "a literal" } else { other };
                        self.error(
                            "T0095",
                            format!(
                                "`@derive` is not an attribute, and `{shown}` is not a derived trait; `{}` has `Clone`, `Eq`, `Hash`, `Ord` and `Show` from its parts, with nothing written (01 §05.04.07)",
                                ty.name
                            ),
                            range,
                        );
                    } else {
                        let mut diagnostic = Diagnostic::error(
                            "W0005",
                            format!(
                                "`{}` has these traits from its parts, with nothing written; remove `@derive` (01 §05.04.07)",
                                ty.name
                            ),
                            range,
                        );
                        diagnostic.severity = crate::diagnostic::Severity::Warning;
                        // Remove the attribute and the space after it.
                        let text = module.source.text().as_bytes();
                        let mut end = attribute.span.end as usize;
                        while text.get(end).is_some_and(u8::is_ascii_whitespace) {
                            end += 1;
                        }
                        diagnostic.repairs.push(Repair {
                            label: "remove `@derive`".to_owned(),
                            certainty: RepairCertainty::Proven,
                            edits: vec![TextEdit {
                                range: module.source.range(Span {
                                    start: attribute.span.start,
                                    end: end as u32,
                                }),
                                replacement: String::new(),
                            }],
                        });
                        self.output.diagnostics.push(diagnostic);
                    }
                }
            }
        }
    }

    /// Whether `ty` has the trait `name` from its parts.
    pub(crate) fn derived(&self, ty: &Type, name: &str) -> Derived {
        if !DERIVED_TRAITS.contains(&name) {
            return Derived::Outside;
        }
        let parts: Vec<(DerivedPart, Type)> = match ty {
            Type::Tuple(elements) => elements
                .iter()
                .enumerate()
                .map(|(index, element)| {
                    let part = DerivedPart {
                        variant: None,
                        name: index.to_string(),
                        ty: element.clone(),
                    };
                    (part, element.clone())
                })
                .collect(),
            Type::Named(key, arguments) => {
                let key = self.variant_parent_key(key).unwrap_or_else(|| key.clone());
                if !derives(&key) {
                    return Derived::Outside;
                }
                // A nominal type shows itself only through its own impl.
                if name == "Show" && self.declarations.nominal_bases.contains_key(&key) {
                    return Derived::Outside;
                }
                let Some(parts) = self.declarations.derived_parts.get(&key) else {
                    return Derived::Outside;
                };
                let map = self.type_substitution(&key, arguments);
                parts
                    .iter()
                    .map(|part| (part.clone(), generics::substitute(&part.ty, &map)))
                    .collect()
            }
            _ => return Derived::Outside,
        };
        let assumed = (ty.clone(), name.to_owned());
        if self
            .declarations
            .derived_assumed
            .borrow()
            .contains(&assumed)
        {
            return Derived::Has;
        }
        let plain = plain(ty);
        if plain {
            let memo = self.derived_memo.borrow();
            if let Some(result) = memo.decided.get(&assumed) {
                return result.clone();
            }
            if memo.provisional.contains(&assumed) {
                return Derived::Has;
            }
        }
        self.declarations
            .derived_assumed
            .borrow_mut()
            .push(assumed.clone());
        let lacking = parts
            .into_iter()
            .find(|(_, part_ty)| !self.has_operator(part_ty, name));
        let outermost = {
            let mut deciding = self.declarations.derived_assumed.borrow_mut();
            deciding.pop();
            deciding.is_empty()
        };
        let result = match lacking {
            Some((part, part_ty)) => Derived::Lacks(Box::new(part), part_ty),
            None => Derived::Has,
        };
        let mut memo = self.derived_memo.borrow_mut();
        match result {
            Derived::Has if outermost => {
                let provisional = std::mem::take(&mut memo.provisional);
                for found in provisional {
                    memo.decided.insert(found, Derived::Has);
                }
                if plain {
                    memo.decided.insert(assumed, Derived::Has);
                }
            }
            Derived::Has => {
                if plain {
                    memo.provisional.insert(assumed);
                }
            }
            _ => {
                if outermost {
                    memo.provisional.clear();
                }
                if plain {
                    memo.decided.insert(assumed, result.clone());
                }
            }
        }
        result
    }

    /// Why a derived trait is missing: "its field `tags` (`Vec<Tag>`) has
    /// none", followed down to the first part that is not derived itself.
    pub(crate) fn derived_blocker(&self, ty: &Type, name: &str) -> Option<String> {
        let mut base = self.resolve_type(ty);
        while let Type::Reference { target, .. } = base {
            base = *target;
        }
        match self.derived(&base, name) {
            Derived::Lacks(part, part_ty) => Some(format!("{} has none", part.describe(&part_ty))),
            _ => None,
        }
    }

    /// The variant keys of a union are reached through their union.
    pub(crate) fn is_derived_named(&self, key: &SymbolKey) -> bool {
        let key = if key.kind == SymbolKind::Variant {
            self.variant_parent_key(key).unwrap_or_else(|| key.clone())
        } else {
            key.clone()
        };
        derives(&key) && self.declarations.derived_parts.contains_key(&key)
    }
}

/// What one derived trait is for a type, for the semantic model (01
/// §05.04.07): the type has it, or the part that lacks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedTrait {
    pub name: &'static str,
    /// Why the type lacks it: "its field `owner` (`String`) has none".
    pub blocked_by: Option<String>,
}

impl<'a> TypeChecker<'a> {
    /// Each type's derived traits: the five the rule gives, except those
    /// an impl writes. A generic type is asked with every argument `i32`,
    /// so it has a trait where its arguments do.
    pub(super) fn derived_traits_of_types(&self) -> BTreeMap<SymbolKey, Vec<DerivedTrait>> {
        let keys: Vec<SymbolKey> = self.declarations.derived_parts.keys().cloned().collect();
        keys.into_iter()
            .map(|key| {
                let count = self
                    .type_generics(&key)
                    .map(|(_, parameters)| parameters.len())
                    .unwrap_or(0);
                let argument = Type::Integer {
                    signed: true,
                    bits: 32,
                };
                let ty = Type::Named(key.clone(), vec![argument; count]);
                let traits = DERIVED_TRAITS
                    .iter()
                    .filter(|name| {
                        self.instantiated_implementations(
                            &ty,
                            &operators::prelude_trait(name),
                            None,
                            0,
                        )
                        .is_empty()
                    })
                    .filter_map(|name| match self.derived(&ty, name) {
                        Derived::Has => Some(DerivedTrait {
                            name,
                            blocked_by: None,
                        }),
                        Derived::Lacks(part, part_ty) => Some(DerivedTrait {
                            name,
                            blocked_by: Some(format!("{} has none", part.describe(&part_ty))),
                        }),
                        Derived::Outside => None,
                    })
                    .collect();
                (key, traits)
            })
            .collect()
    }
}

impl<'a> TypeChecker<'a> {
    /// What a T0037 adds when the bound is a derived trait the type lacks:
    /// ": its field `shape` (`Box<dyn Area>`) has none"; or, for an integer
    /// where `Float` is bound, the conversion to write.
    pub(crate) fn derived_bound_note(&self, ty: &Type, trait_key: &SymbolKey) -> String {
        if trait_key.module != [PRELUDE_MODULE] {
            return String::new();
        }
        // An integer converts to a float by name (06 §15.09).
        if trait_key.name == "Float"
            && matches!(
                self.resolve_type(ty),
                Type::Integer { .. } | Type::Isize | Type::Usize
            )
        {
            return "; convert the integer first, as in `f64.from(n)`".to_owned();
        }
        self.derived_blocker(ty, &trait_key.name)
            .map(|blocker| format!(": {blocker}"))
            .unwrap_or_default()
    }

    /// What a T0006 adds when `name` is the method of a derived trait the
    /// type lacks: "; `main:Plain` has no `Clone`: its field `shape` (…)
    /// has none".
    pub(crate) fn derived_method_note(&self, ty: &Type, name: &str) -> String {
        let trait_name = match name {
            "clone" => "Clone",
            "eq" => "Eq",
            "hash" => "Hash",
            "cmp" => "Ord",
            "show" => "Show",
            _ => return String::new(),
        };
        self.derived_blocker(ty, trait_name)
            .map(|blocker| format!("; `{}` has no `{trait_name}`: {blocker}", display_type(ty)))
            .unwrap_or_default()
    }
}
