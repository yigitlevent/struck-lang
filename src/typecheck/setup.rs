use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::resolver::{ResolvedModule, SymbolKey, SymbolKind};
use crate::source::Span;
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
        let mut not_schemas = Vec::new();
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
                                    if let Some((adoptee_module, adoptee)) =
                                        self.declarations.type_definitions.get(&schema)
                                    {
                                        if !matches!(adoptee.definition, TypeDefinition::Schema(_))
                                        {
                                            // An ordinary record can become a schema.
                                            let record = matches!(
                                                adoptee.definition,
                                                TypeDefinition::Record(_)
                                            )
                                            .then_some((*adoptee_module, adoptee.span));
                                            not_schemas.push((
                                                module_index,
                                                variant.span,
                                                variant.name.clone(),
                                                record,
                                            ));
                                        }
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
        // Only a `type schema` is adopted (06 §15.05.01 "Adopted schema
        // variants"): an ordinary record is wrapped as a payload.
        for (module_index, span, name, record) in not_schemas {
            let module = &self.project.modules[module_index];
            let mut diagnostic = Diagnostic::error(
                "T0100",
                format!(
                    "`{name}` is not a `type schema`, so no union adopts it: declare `type schema {name}`, or wrap it as a payload, `| {name} {{ value: {name} }}`"
                ),
                module.source.range(span),
            );
            // Suggested: the record's other uses as a bare type would then
            // be T0018.
            if let Some((record_module, record_span)) = record {
                let source = &self.project.modules[record_module].source;
                let at = record_span.start as usize;
                if source.text()[at..].starts_with("type ") {
                    let after = Span {
                        start: record_span.start + 5,
                        end: record_span.start + 5,
                    };
                    diagnostic.repairs.push(Repair {
                        label: format!("declare `type schema {name}`"),
                        certainty: RepairCertainty::Suggested,
                        edits: vec![TextEdit {
                            range: source.range(after),
                            replacement: "schema ".to_owned(),
                        }],
                    });
                }
            }
            self.output.diagnostics.push(diagnostic);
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
        // The type parameters each generic type stores by value, by
        // position: `Option<T>` stores `T`, `Box<T>` doesn't. `Array` and
        // `RawCell` declare no fields and hold their element inline.
        let mut holds: BTreeMap<SymbolKey, BTreeSet<usize>> = BTreeMap::new();
        for key in self.declarations.type_definitions.keys() {
            let inline = key.module == [crate::project::PRELUDE_MODULE]
                && matches!(key.name.as_str(), "Array" | "RawCell");
            if inline {
                holds.insert(key.clone(), BTreeSet::from([0]));
            }
        }
        loop {
            let mut changed = false;
            for (key, (module_index, declaration)) in &self.declarations.type_definitions {
                if declaration.type_parameters.is_empty() {
                    continue;
                }
                let module = &self.project.modules[*module_index];
                let mut held = holds.get(key).cloned().unwrap_or_default();
                for (ty, _) in fields_of(declaration) {
                    for name in self.by_value_names(module, ty, &holds) {
                        if let Some(index) = declaration
                            .type_parameters
                            .iter()
                            .position(|parameter| parameter.name == name)
                        {
                            held.insert(index);
                        }
                    }
                }
                if holds.get(key).map_or(!held.is_empty(), |old| *old != held) {
                    holds.insert(key.clone(), held);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let mut edges: BTreeMap<SymbolKey, Vec<(SymbolKey, Span)>> = BTreeMap::new();
        for (key, (module_index, declaration)) in &self.declarations.type_definitions {
            let module = &self.project.modules[*module_index];
            let mut targets = Vec::new();
            for (ty, span) in fields_of(declaration) {
                for target in self.by_value_types(module, ty, &holds) {
                    targets.push((target, span));
                }
            }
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

    /// The declared types `ty` stores by value: itself, an element of a
    /// tuple, and each argument its type holds by value (`L` in
    /// `Option<L>`). Nothing behind a reference.
    fn by_value_types(
        &self,
        module: &ResolvedModule,
        ty: &TypeExpression,
        holds: &BTreeMap<SymbolKey, BTreeSet<usize>>,
    ) -> Vec<SymbolKey> {
        if !ty.references.is_empty() || ty.callable.is_some() {
            return Vec::new();
        }
        if ty.tuple {
            return ty
                .arguments
                .iter()
                .flat_map(|element| self.by_value_types(module, element, holds))
                .collect();
        }
        let Some(target) = self
            .references
            .get(&module.key(ty.id))
            .and_then(global_reference)
            .filter(|target| self.declarations.type_definitions.contains_key(*target))
        else {
            return Vec::new();
        };
        let mut found = vec![target.clone()];
        for index in holds.get(target).into_iter().flatten() {
            if let Some(argument) = ty.arguments.get(*index) {
                found.extend(self.by_value_types(module, argument, holds));
            }
        }
        found
    }

    /// The names `ty` stores by value that may be type parameters: `T` in
    /// `T`, `(T, i32)` and `Option<T>`.
    fn by_value_names<'t>(
        &self,
        module: &ResolvedModule,
        ty: &'t TypeExpression,
        holds: &BTreeMap<SymbolKey, BTreeSet<usize>>,
    ) -> Vec<&'t str> {
        if !ty.references.is_empty() || ty.callable.is_some() {
            return Vec::new();
        }
        if ty.tuple {
            return ty
                .arguments
                .iter()
                .flat_map(|element| self.by_value_names(module, element, holds))
                .collect();
        }
        if let [name] = ty.path.as_slice() {
            if ty.arguments.is_empty() {
                return vec![name.as_str()];
            }
        }
        let Some(target) = self
            .references
            .get(&module.key(ty.id))
            .and_then(global_reference)
        else {
            return Vec::new();
        };
        holds
            .get(target)
            .into_iter()
            .flatten()
            .filter_map(|index| ty.arguments.get(*index))
            .flat_map(|argument| self.by_value_names(module, argument, holds))
            .collect()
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

/// The types a declaration stores: its fields, its variants' fields, or
/// its base.
fn fields_of(declaration: &TypeDeclaration) -> Vec<(&TypeExpression, Span)> {
    match &declaration.definition {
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
    }
}
