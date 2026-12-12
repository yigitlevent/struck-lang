use crate::diagnostic::Diagnostic;
use crate::resolver::{ResolvedModule, SymbolKey, SymbolKind};
use std::collections::BTreeMap;

use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn collect_type_definitions(&mut self) {
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                if let DeclarationKind::Type(type_decl) = &declaration.kind {
                    let key = SymbolKey {
                        module: module.module_path.clone(),
                        name: type_decl.name.clone(),
                        kind: SymbolKind::Type,
                    };
                    // An alias names another type and has no shape of its
                    // own (01 §05.08).
                    let definitions = if matches!(type_decl.definition, TypeDefinition::Alias(_)) {
                        &mut self.declarations.aliases
                    } else {
                        &mut self.declarations.type_definitions
                    };
                    definitions.insert(key, (module_index, type_decl.clone()));
                }
            }
        }
        self.validate_type_declarations();
        self.collect_union_codes();
        self.check_infinite_size();
        self.check_field_types();
    }

    /// Converts every field type once, so a field type that is wrong on
    /// its own (a `dyn Fn` by value, T0034; a wrong generic argument count,
    /// T0035) is reported once, even if no code uses the field.
    fn check_field_types(&mut self) {
        let definitions: Vec<_> = self
            .declarations
            .type_definitions
            .iter()
            .map(|(key, (module_index, declaration))| {
                (key.clone(), *module_index, declaration.clone())
            })
            .collect();
        let mut adopted = Vec::new();
        for (key, module_index, declaration) in definitions {
            // The fields are the type's generic body: `Pair<T>` in
            // `Wrap<T>` is instantiated with each `Wrap`'s argument.
            let generic = self.enter_generic(
                Generic::Symbol(key.clone()),
                module_index,
                &declaration.type_parameters,
                false,
            );
            let convert = |this: &mut Self, fields: &[FieldDeclaration]| {
                fields
                    .iter()
                    .map(|field| super::ShapeField {
                        name: field.name.clone(),
                        ty: this.declared_type(module_index, &field.ty),
                        flatten: field.flatten,
                    })
                    .collect::<Vec<_>>()
            };
            let body = match &declaration.definition {
                TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                    super::ShapeBody::Record(convert(self, fields))
                }
                TypeDefinition::Alias(_) => super::ShapeBody::Record(Vec::new()),
                // After the check, a nominal value is a record of one
                // field, its base (01 §05.07): its layout is the base's.
                TypeDefinition::Nominal(base) => {
                    let base = self.declared_type(module_index, base);
                    let module = &self.project.modules[module_index];
                    let parameters = declaration
                        .type_parameters
                        .iter()
                        .map(|parameter| module.key(parameter.id))
                        .collect();
                    self.declarations
                        .nominal_bases
                        .insert(key.clone(), (parameters, base.clone()));
                    super::ShapeBody::Record(vec![super::ShapeField {
                        name: super::NOMINAL_FIELD.to_owned(),
                        ty: base,
                        flatten: false,
                    }])
                }
                TypeDefinition::Union(variants) => super::ShapeBody::Union(
                    variants
                        .iter()
                        .map(|variant| {
                            let fields = match &variant.fields {
                                Some(fields) => Some(fields.clone()),
                                // `| Rectangle` adopts a schema's fields,
                                // filled in below from the schema's shape.
                                None if variant.is_named() && variant.constant.is_none() => {
                                    let schema = SymbolKey {
                                        module: key.module.clone(),
                                        name: variant.name.clone(),
                                        kind: SymbolKind::Type,
                                    };
                                    if self.declarations.type_definitions.contains_key(&schema) {
                                        adopted.push((key.clone(), variant.name.clone(), schema));
                                        return (variant.name.clone(), Some(Vec::new()));
                                    }
                                    None
                                }
                                None => None,
                            };
                            (
                                variant.name.clone(),
                                fields.map(|fields| convert(self, &fields)),
                            )
                        })
                        .collect(),
                ),
            };
            self.leave_generic(generic);
            let module = &self.project.modules[module_index];
            let parameters = declaration
                .type_parameters
                .iter()
                .map(|parameter| module.key(parameter.id))
                .collect();
            self.declarations
                .declared_shapes
                .insert(key, super::DeclaredShape { parameters, body });
        }
        for (union, variant, schema) in adopted {
            let fields = match self
                .declarations
                .declared_shapes
                .get(&schema)
                .map(|shape| &shape.body)
            {
                Some(super::ShapeBody::Record(fields)) => fields.clone(),
                _ => continue,
            };
            if let Some(super::ShapeBody::Union(variants)) = self
                .declarations
                .declared_shapes
                .get_mut(&union)
                .map(|shape| &mut shape.body)
            {
                for (name, payload) in variants.iter_mut() {
                    if *name == variant {
                        *payload = Some(fields.clone());
                    }
                }
            }
        }
    }

    /// Reports every type that contains itself by value (T0030).
    ///
    /// Fields and variant payloads stored by value are edges; a field behind a
    /// reference has a fixed size and is not an edge. A type is infinitely sized
    /// when it can reach itself, and its diagnostic points at its own fields that
    /// lead back into the cycle.
    pub(crate) fn check_infinite_size(&mut self) {
        let mut edges: BTreeMap<SymbolKey, Vec<(SymbolKey, Span)>> = BTreeMap::new();
        for (key, (module_index, declaration)) in &self.declarations.type_definitions {
            let module = &self.project.modules[*module_index];
            let fields: Vec<(&TypeExpression, Span)> = match &declaration.definition {
                TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                    fields.iter().map(|field| (&field.ty, field.span)).collect()
                }
                TypeDefinition::Union(variants) => variants
                    .iter()
                    .filter_map(|variant| variant.fields.as_ref())
                    .flatten()
                    .map(|field| (&field.ty, field.span))
                    .collect(),
                TypeDefinition::Nominal(base) => vec![(base, declaration.span)],
                TypeDefinition::Alias(_) => Vec::new(),
            };
            let targets = fields
                .into_iter()
                .filter(|(ty, _)| ty.references.is_empty())
                .filter_map(|(ty, span)| {
                    let target = self
                        .references
                        .get(&module.key(ty.id))
                        .and_then(global_reference)?;
                    self.declarations
                        .type_definitions
                        .contains_key(target)
                        .then(|| (target.clone(), span))
                })
                .collect();
            edges.insert(key.clone(), targets);
        }

        let reachable = |start: &SymbolKey| -> BTreeSet<SymbolKey> {
            let mut seen = BTreeSet::new();
            let mut stack: Vec<&SymbolKey> =
                edges[start].iter().map(|(target, _)| target).collect();
            while let Some(next) = stack.pop() {
                if seen.insert(next.clone()) {
                    stack.extend(edges[next].iter().map(|(target, _)| target));
                }
            }
            seen
        };
        let reach: BTreeMap<&SymbolKey, BTreeSet<SymbolKey>> =
            edges.keys().map(|key| (key, reachable(key))).collect();

        for (key, (module_index, declaration)) in &self.declarations.type_definitions {
            if !reach[key].contains(key) {
                continue;
            }
            let module = &self.project.modules[*module_index];
            let mut diagnostic = Diagnostic::error(
                "T0030",
                format!(
                    "type `{}` contains itself by value, so it has no finite size",
                    declaration.name
                ),
                module.source.range(declaration.span),
            );
            for (target, span) in &edges[key] {
                if reach[target].contains(key) {
                    diagnostic.related.push(crate::diagnostic::RelatedLocation {
                        message: format!("this field stores `{}` by value", target.name),
                        range: module.source.range(*span),
                    });
                }
            }
            self.output.diagnostics.push(diagnostic);
        }
    }

    pub(crate) fn validate_type_declarations(&mut self) {
        let definitions = self
            .declarations
            .type_definitions
            .values()
            .map(|(module_index, declaration)| (*module_index, declaration.clone()))
            .collect::<Vec<_>>();
        for (module_index, declaration) in definitions {
            let module = &self.project.modules[module_index];
            match &declaration.definition {
                TypeDefinition::Record(fields) => {
                    self.validate_field_declarations(module, fields);
                }
                TypeDefinition::Union(variants) => {
                    self.reject_duplicate_variants(module, variants);
                    for variant in variants {
                        if let Some(fields) = &variant.fields {
                            self.validate_field_declarations(module, fields);
                        }
                        if variant.is_named()
                            && variant
                                .constant
                                .as_ref()
                                .is_some_and(|literal| !matches!(literal, Literal::Integer(_)))
                        {
                            self.error(
                                "T0017",
                                format!(
                                    "constant variant `{}` must have an integer literal value",
                                    variant.name
                                ),
                                module.source.range(variant.span),
                            );
                        }
                    }
                }
                TypeDefinition::Schema(fields) => {
                    self.validate_field_declarations(module, fields);
                }
                TypeDefinition::Nominal(_) | TypeDefinition::Alias(_) => {}
            }
        }
    }

    /// Reports a variant that can't be told apart from an earlier one: two
    /// anonymous record variants with the same field names, two literal
    /// variants with the same value, or two named variants with the same
    /// numeric code (`| A = 1 | B = 0x1`). A pattern, or a code read back from
    /// C, must select exactly one.
    fn reject_duplicate_variants(
        &mut self,
        module: &ResolvedModule,
        variants: &[VariantDeclaration],
    ) {
        // Keyed by (kind, value or sorted field names).
        let mut seen = BTreeMap::new();
        for variant in variants {
            let identity = match variant.form {
                // Codes are checked with the union's other codes.
                VariantForm::Named => continue,
                // `| 1 | 0x1` are the same value.
                VariantForm::Literal => match &variant.constant {
                    Some(Literal::Integer(raw)) => match super::codes::literal_code(raw) {
                        Some(code) => (1, vec![code.to_string()]),
                        None => (1, vec![variant.name.clone()]),
                    },
                    _ => (1, vec![variant.name.clone()]),
                },
                VariantForm::AnonymousRecord => {
                    let mut names: Vec<String> = variant
                        .fields
                        .iter()
                        .flatten()
                        .map(|field| field.name.clone())
                        .collect();
                    names.sort();
                    (0, names)
                }
            };
            if let Some(first) = seen.insert(identity, variant.span) {
                let message = match variant.form {
                    VariantForm::Named => unreachable!("named variants are skipped"),
                    VariantForm::Literal => {
                        format!("duplicate literal variant: `{}`", variant.name)
                    }
                    VariantForm::AnonymousRecord => format!(
                        "duplicate anonymous record variant with these field names: `{}`",
                        variant.name
                    ),
                };
                let mut diagnostic =
                    Diagnostic::error("T0032", message, module.source.range(variant.span));
                diagnostic.related.push(crate::diagnostic::RelatedLocation {
                    message: "first declared here".to_owned(),
                    range: module.source.range(first),
                });
                self.output.diagnostics.push(diagnostic);
            }
        }
    }

    pub(crate) fn validate_field_declarations(
        &mut self,
        module: &ResolvedModule,
        fields: &[FieldDeclaration],
    ) {
        let mut names = BTreeMap::new();
        for field in fields {
            if names.insert(field.name.as_str(), field.span).is_some() {
                self.error(
                    "T0016",
                    format!("field `{}` is declared more than once", field.name),
                    module.source.range(field.span),
                );
            }
            // The prelude's guards hold the borrow they were made from
            // (02 §06.04); they are views, as `Row` is.
            let prelude = module.module_path == [crate::project::PRELUDE_MODULE];
            if !field.ty.references.is_empty() && !prelude {
                self.error(
                    "T0024",
                    "a record field or a table column cannot hold a view; only a local, a result and a container hold one (02 §06.01.07)",
                    module.source.range(field.ty.span),
                );
            }
        }
    }
}
