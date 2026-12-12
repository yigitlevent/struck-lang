//! `impl Copy for T` (01 §05.04): accepted only when
//! every field of `T` is `Copy` and `T` has no `drop`. Values of an accepted
//! type, and of its variants, are copied instead of moved.

use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind};

use super::bounds::PredicateBound;
use super::*;

impl<'a> TypeChecker<'a> {
    /// Fills `copy_types` from the `impl Copy` blocks, T0052 for each that
    /// is not valid. A type whose field is another `impl Copy` type is
    /// checked with that type assumed `Copy`; dropping a type that fails
    /// drops the types that rely on it, until none changes.
    pub(crate) fn check_copy_impls(&mut self) {
        let impls = std::mem::take(&mut self.deferred.copy_impls);
        // Each impl's type, target arguments and parameters.
        let mut pending: Vec<(SymbolKey, Vec<Type>, Vec<NodeKey>, SourceRange)> = impls
            .into_iter()
            .filter_map(|(ty, parameters, range)| match ty {
                Type::Named(key, arguments) => Some((key, arguments, parameters, range)),
                _ => None,
            })
            .collect();
        loop {
            self.declarations.copy_types = CopyTypes {
                nominal: self.declarations.nominal_bases.clone(),
                ..CopyTypes::default()
            };
            for (key, arguments, parameters, _) in &pending {
                self.declare_copy_impl(key, arguments, parameters);
            }
            let problems: Vec<Option<String>> = pending
                .iter()
                .map(|(key, arguments, _, _)| self.copy_problem(key, arguments))
                .collect();
            if problems.iter().all(Option::is_none) {
                break;
            }
            let mut kept = Vec::new();
            for (entry, problem) in pending.into_iter().zip(problems) {
                match problem {
                    Some(problem) => self.error(
                        "T0052",
                        format!("`{}` can't be `Copy`: {problem}", entry.0.name),
                        entry.3,
                    ),
                    None => kept.push(entry),
                }
            }
            pending = kept;
        }
        // `where Pair<T>: Copy`.
        self.declarations.copy_types.predicates = self
            .declarations
            .where_bounds
            .values()
            .flatten()
            .filter(|(_, bound)| matches!(bound, PredicateBound::Builtin(name) if name == "Copy"))
            .map(|(ty, _)| ty.clone())
            .collect();
        self.declare_copy_associated_types();
    }

    /// The `Copy` facts as written, before `check_copy_impls` checks them,
    /// so that a parameter's mode is decided where its type is written
    /// (02 §06.01.06 "Modes"). The later passes report what is wrong in
    /// them.
    pub(crate) fn declare_copy_facts(&mut self) {
        let reported = self.output.diagnostics.len();
        self.declarations.copy_types.nominal = self.declarations.nominal_bases.clone();
        let project = self.project;
        let copy = operators::prelude_trait("Copy");
        for module in &project.modules {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(implementation) = &declaration.kind else {
                    continue;
                };
                let Some(trait_ref) = &implementation.trait_ref else {
                    continue;
                };
                let names_copy = matches!(
                    self.references.get(&module.key(trait_ref.id)),
                    Some(ReferenceTarget::Global(key)) if *key == copy
                );
                if !names_copy {
                    continue;
                }
                let Type::Named(key, arguments) =
                    self.impl_target_type(module, &implementation.target)
                else {
                    continue;
                };
                let parameters: Vec<NodeKey> = implementation
                    .type_parameters
                    .iter()
                    .map(|parameter| module.key(parameter.id))
                    .collect();
                self.declare_copy_impl(&key, &arguments, &parameters);
            }
        }
        for (declaration, predicates) in &project.where_predicates {
            let Some(module) = project
                .modules
                .iter()
                .find(|module| module.id == declaration.module)
            else {
                continue;
            };
            for predicate in predicates {
                let names_copy = predicate
                    .bounds
                    .iter()
                    .any(|bound| bound.path == ["Copy"] && bound.arguments.is_empty());
                if names_copy {
                    let ty = self.type_from_expression(module, &predicate.ty);
                    self.declarations.copy_types.predicates.push(ty);
                }
            }
        }
        self.declare_copy_associated_types();
        self.output.diagnostics.truncate(reported);
    }

    /// Records one `impl Copy` for `key` and its variants.
    fn declare_copy_impl(&mut self, key: &SymbolKey, arguments: &[Type], parameters: &[NodeKey]) {
        let rule = (!parameters.is_empty()).then(|| CopyRule {
            arguments: arguments.to_vec(),
            parameters: parameters.to_vec(),
            copied: parameters
                .iter()
                .copied()
                .filter(|parameter| {
                    self.project
                        .type_parameters
                        .get(parameter)
                        .is_some_and(|info| info.bounds.iter().any(|bound| bound == "Copy"))
                })
                .collect(),
        });
        for key in self.with_variants(key) {
            match &rule {
                Some(rule) => {
                    self.declarations
                        .copy_types
                        .generic
                        .insert(key, rule.clone());
                }
                None => {
                    self.declarations.copy_types.keys.insert(key);
                }
            }
        }
    }

    /// `type Item: Copy;`.
    fn declare_copy_associated_types(&mut self) {
        self.declarations.copy_types.associated = self
            .declarations
            .trait_definitions
            .iter()
            .flat_map(|(key, (_, trait_decl))| {
                trait_decl
                    .associated_types
                    .iter()
                    .filter(|associated| {
                        associated
                            .bounds
                            .iter()
                            .any(|bound| bound.path == ["Copy"] && bound.arguments.is_empty())
                    })
                    .map(move |associated| (key.clone(), associated.name.clone()))
            })
            .collect();
    }

    /// `key`, and the keys of its variants when it is a union.
    fn with_variants(&self, key: &SymbolKey) -> Vec<SymbolKey> {
        let mut keys = vec![key.clone()];
        if let Some((_, declaration)) = self.declarations.type_definitions.get(key) {
            if let TypeDefinition::Union(variants) = &declaration.definition {
                keys.extend(
                    variants
                        .iter()
                        .map(|variant| key.member(&variant.name, SymbolKind::Variant)),
                );
            }
        }
        keys
    }

    /// Why the type `key` can't be `Copy`: a `drop`, or the first field
    /// that is not `Copy`.
    /// A generic impl's target arguments stand for the type's parameters
    /// (`T` in `impl<T: Copy> Copy for Wrap<T>`), so a field of type `T` is
    /// `Copy` exactly when the impl bounds `T` by it.
    fn copy_problem(&mut self, key: &SymbolKey, arguments: &[Type]) -> Option<String> {
        let drop = SymbolKey {
            module: key.module.clone(),
            name: format!("{}.drop", key.name),
            kind: SymbolKind::Method,
        };
        if self.declarations.method_receivers.contains_key(&drop) {
            return Some("it has a `drop`, and a copied value would be dropped twice".to_owned());
        }
        let (module_index, declaration) = self.declarations.type_definitions.get(key)?.clone();
        let fields: Vec<(Option<String>, usize, FieldDeclaration)> = match &declaration.definition {
            TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => fields
                .iter()
                .map(|field| (None, module_index, field.clone()))
                .collect(),
            // Not a type definition: the checker keeps aliases apart.
            TypeDefinition::Alias(_) => Vec::new(),
            TypeDefinition::Nominal(base) => vec![(
                None,
                module_index,
                FieldDeclaration {
                    name: NOMINAL_FIELD.to_owned(),
                    ty: base.clone(),
                    span: declaration.span,
                    is_pub: false,
                    flatten: false,
                },
            )],
            TypeDefinition::Union(variants) => variants
                .iter()
                .flat_map(|variant| {
                    let (declared_in, fields) = self.variant_fields(variant).unwrap_or_default();
                    fields
                        .into_iter()
                        .map(move |field| (Some(variant.name.clone()), declared_in, field))
                        .collect::<Vec<_>>()
                })
                .collect(),
        };
        fields
            .into_iter()
            .find_map(|(variant, declared_in, field)| {
                let ty = substitute(
                    &self.declared_type(declared_in, &field.ty),
                    &self.type_substitution(key, arguments),
                );
                (!is_copy_type(&ty, &self.declarations.copy_types)).then(|| {
                    let place = match variant {
                        Some(variant) => format!("variant `{variant}`'s field `{}`", field.name),
                        None => format!("field `{}`", field.name),
                    };
                    format!(
                        "its {place} is `{}`, which is not `Copy`",
                        display_type(&ty)
                    )
                })
            })
    }
}
