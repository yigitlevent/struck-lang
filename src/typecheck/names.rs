use crate::resolver::{ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::source::Span;

use super::*;

/// The message for a part's decimals on a value that is not a float (06
/// §15.09.05): the parser writes them as `toFixed` with the part's range,
/// braces included, so the range's text starts with `{`.
fn part_decimals_message(
    module: &ResolvedModule,
    ty: &Type,
    name: &str,
    span: Span,
) -> Option<String> {
    (name == "toFixed" && module.source.slice(span)?.starts_with('{')).then(|| {
        format!(
            "decimals in a part apply only to a float, and this part is `{}`",
            display_type(ty)
        )
    })
}

impl<'a> TypeChecker<'a> {
    pub(crate) fn field_type(
        &mut self,
        module_index: usize,
        receiver: &Type,
        name: &str,
        span: Span,
        type_qualifier: bool,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let resolved = unwrap_pointer_type(self.resolve_type(receiver), &|key| {
            self.has_field(key, name)
        });
        if matches!(resolved, Type::Variable(_)) {
            let result = self.fresh_variable();
            self.deferred.field_constraints.push(FieldConstraint {
                module_index,
                receiver: receiver.clone(),
                result: result.clone(),
                name: name.to_owned(),
                span,
                type_qualifier,
                call: None,
                stage: None,
            });
            return result;
        }
        if type_qualifier {
            if let Type::Named(key, arguments) = &resolved {
                if key.kind == SymbolKind::Type {
                    if let Some((_, declaration)) = self.declarations.type_definitions.get(key) {
                        if let TypeDefinition::Union(variants) = &declaration.definition {
                            if variants.iter().any(|variant| variant.name == name) {
                                let variant_key = key.member(name, SymbolKind::Variant);
                                if self
                                    .fields_for_type(&Type::Named(variant_key.clone(), Vec::new()))
                                    .is_some()
                                {
                                    self.error(
                                        "T0023",
                                        format!(
                                            "variant `{}.{name}` requires a record payload",
                                            key.name
                                        ),
                                        module.source.range(span),
                                    );
                                    return Type::Error;
                                }
                                return Type::Named(variant_key, arguments.clone());
                            }
                        }
                    }
                }
            }
            if self.member_of_layer_left_out(&resolved, name, module.source.range(span)) {
                return Type::Error;
            }
            self.error(
                "T0006",
                format!(
                    "type `{}` has no qualified variant or method `{name}`{}",
                    display_type(&resolved),
                    self.derived_method_note(&resolved, name)
                ),
                module.source.range(span),
            );
            return Type::Error;
        }
        // A table's column, or a row view's field (02 §07.02). In the
        // prelude, a table's fields are its header.
        let header = module.module_path == [crate::project::PRELUDE_MODULE]
            && matches!(
                crate::typecheck::tables::table_view(&resolved),
                Some((crate::typecheck::tables::TableView::Table, _))
            );
        if let Some(ty) = (!header)
            .then(|| self.table_field_type(&resolved, name))
            .flatten()
        {
            if ty == Type::Error {
                self.error(
                    "T0006",
                    format!("type `{}` has no field `{name}`", display_type(&resolved)),
                    module.source.range(span),
                );
            }
            return ty;
        }
        let Some(fields) = self.fields_for_type(&resolved) else {
            if !matches!(resolved, Type::Variable(_) | Type::Error) {
                let message =
                    part_decimals_message(module, &resolved, name, span).unwrap_or_else(|| {
                        format!("type `{}` has no field `{name}`", display_type(&resolved))
                    });
                self.error("T0006", message, module.source.range(span));
            }
            return Type::Error;
        };
        if let Some(field) = fields.iter().find(|field| field.name == name) {
            self.type_from_expression_for_field(&resolved, field)
        } else {
            if self.member_of_layer_left_out(&resolved, name, module.source.range(span)) {
                return Type::Error;
            }
            let note = self.derived_method_note(&resolved, name);
            let message =
                part_decimals_message(module, &resolved, name, span).unwrap_or_else(|| {
                    format!(
                        "type `{}` has no field `{name}`{note}",
                        display_type(&resolved)
                    )
                });
            self.error("T0006", message, module.source.range(span));
            Type::Error
        }
    }

    /// M0007 in place of T0006 when `name` is a method of the prelude type
    /// `resolved` that a layer the manifest leaves out declares, so the
    /// error names the layer to add (02 §08.02.01). `false` otherwise.
    fn member_of_layer_left_out(
        &mut self,
        resolved: &Type,
        name: &str,
        range: crate::source::SourceRange,
    ) -> bool {
        let Some(manifest) = &self.project.manifest else {
            return false;
        };
        let owner = match resolved {
            Type::Named(key, _) if key.module == [crate::project::PRELUDE_MODULE] => {
                key.name.clone()
            }
            other => display_type(other),
        };
        let Some(layer) = crate::project::member_layer(&owner, name) else {
            return false;
        };
        if manifest.stl.contains(&layer) {
            return false;
        }
        let message = crate::project::layer_message(&SymbolKey::member_name(&owner, name), layer);
        self.error("M0007", message, range);
        true
    }

    /// The type of `field` of `owner_type`, with the owner's type arguments
    /// in place of its type parameters.
    pub(crate) fn type_from_expression_for_field(
        &mut self,
        owner_type: &Type,
        field: &FieldDeclaration,
    ) -> Type {
        let Type::Named(key, arguments) = owner_type else {
            return Type::Error;
        };
        // A schema and its mirrored code module share a module path, so the
        // declaring module is found through the type definition, not the path.
        let Some((module_index, _)) = self.type_generics(key) else {
            return Type::Error;
        };
        let ty = self.declared_type(module_index, &field.ty);
        let map = self.type_substitution(key, arguments);
        generics::substitute(&ty, &map)
    }

    pub(crate) fn fields_for_type(&self, ty: &Type) -> Option<Vec<FieldDeclaration>> {
        let Type::Named(key, _) = ty else {
            return None;
        };
        if key.kind == SymbolKind::Type {
            let (_, declaration) = self.declarations.type_definitions.get(key)?;
            return match &declaration.definition {
                TypeDefinition::Record(fields) => Some(fields.clone()),
                TypeDefinition::Schema(fields) => Some(fields.clone()),
                TypeDefinition::Union(_)
                | TypeDefinition::Nominal(_)
                | TypeDefinition::Alias(_) => None,
            };
        }
        if key.kind == SymbolKind::Variant {
            let (parent, variant) = key.split_member()?;
            let parent_key = SymbolKey {
                module: key.module.clone(),
                name: parent.to_owned(),
                kind: SymbolKind::Type,
            };
            let (module_index, declaration) =
                self.declarations.type_definitions.get(&parent_key)?;
            let TypeDefinition::Union(variants) = &declaration.definition else {
                return None;
            };
            let variant_decl = variants
                .iter()
                .find(|candidate| candidate.name == variant)?;
            let variant_fields = variant_decl.fields.clone();
            if variant_fields.is_some() {
                return variant_fields;
            }
            if variant_decl.constant.is_some() {
                return None;
            }
            let module = &self.project.modules[*module_index];
            return module.ast.declarations.iter().find_map(|declaration| {
                match &declaration.kind {
                    DeclarationKind::Type(record)
                        if record.name == variant
                            && (matches!(record.definition, TypeDefinition::Record(_))
                                || matches!(record.definition, TypeDefinition::Schema(_))) =>
                    {
                        match &record.definition {
                            TypeDefinition::Record(fields) => Some(fields.clone()),
                            TypeDefinition::Schema(fields) => Some(fields.clone()),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            });
        }
        None
    }

    /// Returns `true` if a named type is a variant payload type—either a schema
    /// that can only be referenced from unions, or a non-schema record that is
    /// used as a bare-variant in a union.
    pub(crate) fn is_variant_payload_type(&self, key: &SymbolKey) -> bool {
        if key.kind != SymbolKind::Type {
            return false;
        }
        let Some((_module_index, declaration)) = self.declarations.type_definitions.get(key) else {
            return false;
        };
        // Schema types are always restricted to union use only.
        if matches!(declaration.definition, TypeDefinition::Schema(_)) {
            return true;
        }
        // Non-schema records are restricted only when used as bare variants.
        if !matches!(declaration.definition, TypeDefinition::Record(_)) {
            return false;
        }
        self.declarations
            .type_definitions
            .values()
            .any(|(owner_index, owner)| {
                owner_index == _module_index
                    && matches!(
                        &owner.definition,
                        TypeDefinition::Union(variants)
                            if variants.iter().any(|variant| {
                                variant.name == key.name
                                    && variant.fields.is_none()
                                    && variant.constant.is_none()
                            })
                    )
            })
    }

    pub(crate) fn is_record_backed_type(&self, key: &SymbolKey) -> bool {
        self.is_variant_payload_type(key)
    }

    /// Where the method `name` of a concrete type comes from: one trait's
    /// impl, with the trait as written, or the type's own impl. `None` when
    /// several traits' impls give the name: which one is the call's choice.
    /// A type has one method namespace (R0009), so a trait method never
    /// shares its name with an inherent one.
    pub(crate) fn concrete_method(
        &self,
        receiver: &Type,
        name: &str,
    ) -> Option<(MethodVia, String)> {
        let key = method_owner_for(
            &unwrap_reference_type(self.resolve_type(receiver)),
            name,
            &|key, name| self.has_method(key, name),
        )?;
        let method_key = key.into_member(name, SymbolKind::Method);
        self.declarations.global_types.get(&method_key)?;
        match self
            .declarations
            .method_overloads
            .get(&method_key)
            .map(Vec::as_slice)
        {
            Some([(origin, _, _, _)]) => Some((MethodVia::Impl, origin.clone())),
            Some([]) | None => Some((MethodVia::Inherent, String::new())),
            Some(_) => None,
        }
    }

    /// An impl's target as a type: it may be unsized (`impl<T> Slice<T>`),
    /// and its defaulted arguments are filled (`impl String` is
    /// `String<Global>`).
    pub(crate) fn impl_target_type(
        &mut self,
        module: &ResolvedModule,
        target: &TypeExpression,
    ) -> Type {
        let outer = std::mem::replace(&mut self.state.names_unsized, true);
        let ty = self.type_from_expression(module, target);
        self.state.names_unsized = outer;
        ty
    }

    /// T0061: an unsized type used as a value (02 §07.03).
    fn report_unsized(&mut self, module: &ResolvedModule, expression: &TypeExpression, name: &str) {
        self.error(
            "T0061",
            format!("`{name}` has no size of its own; it is a value only as a view (02 §07.03)"),
            module.source.range(expression.span),
        );
    }

    pub(crate) fn method_type(&self, receiver: &Type, name: &str) -> Option<Type> {
        let resolved = unwrap_pointer_type(self.resolve_type(receiver), &|key| {
            self.has_method(key, name)
        });
        let key = method_owner_for(&resolved, name, &|key, name| self.has_method(key, name))?;
        let method_key = key.into_member(name, SymbolKind::Method);
        self.declarations.global_types.get(&method_key).cloned()
    }

    /// Whether the type `key` declares the method `name` itself.
    pub(crate) fn has_method(&self, key: &SymbolKey, name: &str) -> bool {
        self.declarations
            .global_types
            .contains_key(&key.member(name, SymbolKind::Method))
    }

    /// Whether the record type `key` declares the field `name` itself.
    pub(crate) fn has_field(&self, key: &SymbolKey, name: &str) -> bool {
        self.fields_for_type(&Type::Named(key.clone(), Vec::new()))
            .is_some_and(|fields| fields.iter().any(|field| field.name == name))
    }

    /// Whether `expression` is the name of the prelude's `Box`.
    pub(crate) fn names_box(&self, module: &ResolvedModule, expression: &Expression) -> bool {
        matches!(expression.kind, ExpressionKind::Name(_))
            && self
                .references
                .get(&module.key(expression.id))
                .and_then(global_reference)
                .is_some_and(super::is_box)
    }

    /// Whether `expression` names `Pointer` or `PointerMut` (02 §06.06).
    pub(crate) fn names_raw_pointer(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> bool {
        matches!(expression.kind, ExpressionKind::Name(_))
            && self
                .references
                .get(&module.key(expression.id))
                .and_then(global_reference)
                .is_some_and(|key| {
                    super::is_prelude_type(key, "Pointer")
                        || super::is_prelude_type(key, "PointerMut")
                })
    }

    pub(crate) fn is_type_qualifier(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> bool {
        match &expression.kind {
            ExpressionKind::Name(_) => match self.references.get(&module.key(expression.id)) {
                Some(ReferenceTarget::Global(SymbolKey {
                    kind: SymbolKind::Type,
                    ..
                })) => true,
                Some(ReferenceTarget::Local { node, .. }) => {
                    self.project.type_parameters.contains_key(node)
                }
                _ => false,
            },
            // `Problem.Empty` names a value, not a type: a variant with no
            // payload and no adopted schema (06 §15.06).
            ExpressionKind::Field { value, name } => {
                self.is_type_qualifier(module, value)
                    && !self.names_value_variant(module, value, name)
            }
            _ => false,
        }
    }

    /// Whether `union.name` is a variant that is a value as written: one
    /// with no payload and no adopted schema (`Problem.Empty`, `Level.High`).
    fn names_value_variant(&self, module: &ResolvedModule, union: &Expression, name: &str) -> bool {
        let ExpressionKind::Name(_) = &union.kind else {
            return false;
        };
        let Some(ReferenceTarget::Global(key)) = self.references.get(&module.key(union.id)) else {
            return false;
        };
        let Some((_, declaration)) = self.declarations.type_definitions.get(key) else {
            return false;
        };
        let TypeDefinition::Union(variants) = &declaration.definition else {
            return false;
        };
        variants.iter().any(|variant| {
            variant.name == name
                && variant.fields.is_none()
                && self.adopted_schema(variant).is_none()
        })
    }

    /// The type of a name. A generic function or type is instantiated:
    /// with `explicit` type arguments (a turbofish) or fresh variables.
    pub(crate) fn name_type(
        &mut self,
        module: &ResolvedModule,
        node: NodeId,
        span: Span,
        explicit: Option<&[TypeExpression]>,
    ) -> Type {
        let range = module.source.range(span);
        let explicit = explicit.map(|arguments| (arguments, module));
        let site = module.key(node);
        match self.references.get(&site).cloned() {
            Some(ReferenceTarget::Global(key))
                if matches!(key.kind, SymbolKind::Type | SymbolKind::Variant) =>
            {
                if explicit.is_some() {
                    self.error(
                        "T0035",
                        format!(
                            "`::<…>` gives type arguments to a function; write the type `{}<…>` instead",
                            key.name
                        ),
                        range,
                    );
                    return Type::Error;
                }
                match self.declarations.global_types.get(&key).cloned() {
                    Some(Type::Named(..)) => self.instantiate_named(&key, range),
                    Some(ty) => ty,
                    None => Type::Error,
                }
            }
            Some(ReferenceTarget::Global(key)) => {
                let ty = self
                    .declarations
                    .global_types
                    .get(&key)
                    .cloned()
                    .unwrap_or(Type::Error);
                self.instantiate_function(Generic::Symbol(key), ty, explicit, range, site)
            }
            // `T` in `T.make(x)`: the type parameter.
            Some(ReferenceTarget::Local { node, .. })
                if self.project.type_parameters.contains_key(&node) =>
            {
                self.parameter_type(node)
            }
            Some(ReferenceTarget::Local { node, .. }) => {
                let ty = self
                    .state
                    .local_types
                    .get(&node)
                    .cloned()
                    .unwrap_or_else(|| self.fresh_variable());
                self.instantiate_function(Generic::Local(node), ty, explicit, range, site)
            }
            Some(ReferenceTarget::GlobalVariant(_, _)) => Type::Error,
            None => Type::Error,
        }
    }

    pub(crate) fn type_from_expression(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
    ) -> Type {
        // Only the impl target itself may be unsized, not its arguments:
        // `impl Show for Option<str>` is T0061.
        let impl_target = std::mem::replace(&mut self.state.names_unsized, false);
        // A read parameter reads a `dyn` type through `&` (02 §06.01.06
        // "Modes"), as `Box` owns one.
        if let Some(callable) = &expression.callable {
            return self.callable_type(module, expression, callable, impl_target);
        }
        if expression.dynamic {
            return self.dynamic_trait_type(module, expression, impl_target);
        }
        if expression.constant.is_some() {
            self.error(
                "T0062",
                "only `Array` takes a constant argument, its length: `Array<f32, 4>`",
                module.source.range(expression.span),
            );
            return Type::Error;
        }
        // `(A, B)`: each element is a value, so none may be unsized.
        if expression.tuple {
            let elements = expression
                .arguments
                .iter()
                .map(|element| self.type_from_expression(module, element))
                .collect();
            return self.with_references(Type::Tuple(elements), expression);
        }
        // `S.Item` through the bounds of the type parameter `S` (01 §05.06).
        if let Some((parameter, name)) = self.project.projections.get(&module.key(expression.id)) {
            let ty = self.projection_type(module, expression, *parameter, name);
            return self.with_references(ty, expression);
        }
        // `Self.Item` in `impl Trait for Type` is the type the impl binds.
        if let Some(ty) = self.associated_type_at(module.key(expression.id)) {
            return self.with_references(ty, expression);
        }
        // `Self` in `impl<T> Pair<T>` is `Pair<T>`.
        if let Some(target) = self.project.self_types.get(&module.key(expression.id)) {
            let Some((target_module, target)) = self.declarations.impl_targets.get(target).cloned()
            else {
                return Type::Error;
            };
            let target_module = &self.project.modules[target_module];
            let ty = self.impl_target_type(target_module, &target);
            if expression.references.is_empty() && !impl_target {
                if let Some(name) = unsized_name(&ty) {
                    self.report_unsized(module, expression, &name);
                    return Type::Error;
                }
            }
            return self.with_references(ty, expression);
        }
        if let Some(argument) = expression.associated.first() {
            self.error(
                "T0041",
                format!(
                    "`{} = …` pins a trait's associated type, in a bound such as `T: {}<{} = …>`; a type takes none",
                    argument.name,
                    expression.path.join("."),
                    argument.name
                ),
                module.source.range(argument.span),
            );
            return Type::Error;
        }
        let reference = self.references.get(&module.key(expression.id)).cloned();
        let key = match reference {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Trait => {
                self.error(
                    "T0043",
                    format!(
                        "`{}` is a trait, not a type; use it as a bound, as in `<T: {}>`",
                        key.name, key.name
                    ),
                    module.source.range(expression.span),
                );
                return Type::Error;
            }
            Some(ReferenceTarget::Global(key)) => key,
            // A type parameter (01 §05.05).
            Some(ReferenceTarget::Local { node, name, .. }) => {
                if !expression.arguments.is_empty() {
                    self.error(
                        "T0035",
                        format!("type parameter `{name}` takes no type arguments"),
                        module.source.range(expression.span),
                    );
                    return Type::Error;
                }
                return self.with_references(self.parameter_type(node), expression);
            }
            _ => return Type::Error,
        };
        let mut ty = if key.module.len() == 1 && key.module[0] == "builtin" {
            if key.name == "never" && self.state.result_type != Some(module.key(expression.id)) {
                self.error(
                    "T0060",
                    "`never` can only be written as a function's result type",
                    module.source.range(expression.span),
                );
                Type::Error
            } else if expression.arguments.is_empty() {
                primitive_type(&key.name).unwrap_or(Type::Error)
            } else {
                self.error(
                    "T0035",
                    format!("`{}` takes no type arguments", key.name),
                    module.source.range(expression.span),
                );
                Type::Error
            }
        } else if self.declarations.aliases.contains_key(&key) {
            self.alias_type(module, expression, &key)
        } else if self.is_record_backed_type(&key) {
            self.error(
                "T0018",
                format!(
                    "record `{}` is a union payload type; use its qualified variant type",
                    key.name
                ),
                module.source.range(expression.span),
            );
            Type::Error
        } else {
            let ty = self.named_type_from_expression(module, expression, key.clone());
            self.note_row_type(module, &key, &ty, expression);
            ty
        };
        // An unsized type is a value only behind a reference (02 §07.03).
        if expression.references.is_empty() && !impl_target {
            if let Some(name) = unsized_name(&ty) {
                self.report_unsized(module, expression, &name);
                return Type::Error;
            }
        }
        for reference in expression.references.iter().rev() {
            ty = Type::Reference {
                mutable: *reference == ReferenceKind::Mutable,
                target: Box::new(ty),
            };
        }
        ty
    }

    /// A function's or callable's written result type, which may be
    /// `never` (T0060 elsewhere).
    pub(crate) fn result_type_from_expression(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
    ) -> Type {
        let previous = self.state.result_type.replace(module.key(expression.id));
        let ty = self.type_from_expression(module, expression);
        self.state.result_type = previous;
        ty
    }

    /// `ty` behind the references `expression` writes.
    fn with_references(&self, ty: Type, expression: &TypeExpression) -> Type {
        expression
            .references
            .iter()
            .rev()
            .fold(ty, |ty, reference| Type::Reference {
                mutable: *reference == ReferenceKind::Mutable,
                target: Box::new(ty),
            })
    }

    /// `dyn Fn(A) -> R @effects(...)`, behind its references. By value it
    /// has no size, so it is T0034, except as the argument of `Box`
    /// (`by_value`).
    pub(crate) fn callable_type(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        callable: &CallableType,
        by_value: bool,
    ) -> Type {
        let parameters = self.callable_parameter_types(module, callable);
        let result = self.result_type_from_expression(module, &callable.result);
        if expression.references.is_empty() && !by_value {
            if self
                .state
                .unsized_callables
                .insert(module.key(expression.id))
            {
                self.error(
                    "T0034",
                    "a `dyn Fn` type has no size of its own; take it as a read or `mut` parameter, or own it as `Box<dyn Fn(...)>`",
                    module.source.range(expression.span),
                );
            }
            return Type::Error;
        }
        let effects = callable.effects;
        let mut ty = Type::DynamicFunction {
            parameters,
            result: Box::new(result),
            effects,
            capabilities: expression.capabilities,
        };
        for reference in expression.references.iter().rev() {
            ty = Type::Reference {
                mutable: *reference == ReferenceKind::Mutable,
                target: Box::new(ty),
            };
        }
        ty
    }

    /// `dyn Trait<A, Item = T>`, behind its references (01 §05.04). The
    /// trait must be declared `@dyn trait` (T0048) and every associated
    /// type named (T0044). By value it has no size, so it is T0049, except
    /// as the argument of `Box` (`by_value`).
    pub(crate) fn dynamic_trait_type(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        by_value: bool,
    ) -> Type {
        let range = module.source.range(expression.span);
        let written = expression.path.join(".");
        let trait_key = match self.references.get(&module.key(expression.id)).cloned() {
            Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Trait => key,
            Some(_) => {
                self.error(
                    "T0048",
                    format!(
                        "`{written}` is not a trait; `dyn` takes a trait declared `@dyn trait`"
                    ),
                    range,
                );
                return Type::Error;
            }
            None => return Type::Error,
        };
        if !self.declarations.dyn_traits.contains(&trait_key) {
            self.error(
                "T0048",
                format!(
                    "trait `{written}` is not declared `@dyn trait`, so it can't be used as `dyn {written}`; declare it `@dyn trait {written}` or take a generic `T: {written}`"
                ),
                range,
            );
            return Type::Error;
        }
        let Some((trait_module, trait_decl)) =
            self.declarations.trait_definitions.get(&trait_key).cloned()
        else {
            return Type::Error;
        };
        let written_arguments: Vec<Type> = expression
            .arguments
            .iter()
            .map(|argument| self.type_from_expression(module, argument))
            .collect();
        let Some(arguments) = self.complete_arguments(
            trait_module,
            &trait_decl.type_parameters,
            written_arguments,
            Some((
                self.project.modules[trait_module].key(trait_decl.id),
                Type::Error,
            )),
        ) else {
            self.error(
                "T0035",
                generics::generic_arity_message(
                    &trait_decl.name,
                    &trait_decl.type_parameters,
                    expression.arguments.len(),
                ),
                range,
            );
            return Type::Error;
        };
        let mut failed = false;
        let mut associated = Vec::new();
        for argument in &expression.associated {
            if trait_decl
                .associated_types
                .iter()
                .any(|declared| declared.name == argument.name)
            {
                let ty = self.type_from_expression(module, &argument.ty);
                associated.push((argument.name.clone(), ty));
            } else {
                failed = true;
                self.error(
                    "T0041",
                    format!(
                        "trait `{}` declares no associated type `{}`",
                        trait_decl.name, argument.name
                    ),
                    module.source.range(argument.span),
                );
            }
        }
        let open: Vec<String> = trait_decl
            .associated_types
            .iter()
            .filter(|declared| !associated.iter().any(|(name, _)| name == &declared.name))
            .map(|declared| format!("{} = …", declared.name))
            .collect();
        if !open.is_empty() {
            failed = true;
            let mut pins: Vec<String> = expression
                .arguments
                .iter()
                .map(TypeExpression::written)
                .chain(
                    expression
                        .associated
                        .iter()
                        .map(|argument| format!("{} = {}", argument.name, argument.ty.written())),
                )
                .collect();
            pins.extend(open.iter().cloned());
            self.error(
                "T0044",
                format!(
                    "`dyn {written}` leaves {} open; a `dyn` type names every associated type: `dyn {written}<{}>`",
                    open.iter()
                        .map(|pin| format!("`{}`", pin.trim_end_matches(" = …")))
                        .collect::<Vec<_>>()
                        .join(", "),
                    pins.join(", ")
                ),
                range.clone(),
            );
        }
        if expression.references.is_empty() && !by_value {
            if self
                .state
                .unsized_callables
                .insert(module.key(expression.id))
            {
                self.error(
                    "T0049",
                    format!(
                        "a `dyn {written}` has no size of its own; take it as a read or `mut` parameter, or own it as `Box<dyn {written}>`"
                    ),
                    range,
                );
            }
            return Type::Error;
        }
        if failed {
            return Type::Error;
        }
        associated.sort_by(|left, right| left.0.cmp(&right.0));
        let effects = expression.effects;
        self.with_references(
            Type::DynamicTrait {
                trait_key,
                arguments,
                associated,
                effects,
                capabilities: expression.capabilities,
            },
            expression,
        )
    }

    /// An unsuffixed number literal takes the expected type when it is a
    /// number of the same kind (06 §15.09): `200` is a `u8`
    /// in `let n: u8 = 200;`. Whether the value fits is checked after.
    pub(crate) fn literal_type_expecting(
        &self,
        literal: &Literal,
        expected: Option<&Type>,
    ) -> Type {
        // `let i = 0;`: the literal is the binding's literal variable.
        if let Some((variable, float)) = expected.and_then(|ty| self.pending_literal(ty)) {
            let unsuffixed = match literal {
                Literal::Integer(raw) => !float && integer_suffix(raw).is_none(),
                Literal::Float(raw) => float && float_suffix(raw).is_none(),
                _ => false,
            };
            if unsuffixed {
                return Type::Variable(variable);
            }
        }
        // A literal lent to a read of a number takes the number's type.
        let expected = expected.map(|ty| match self.written_type(ty) {
            Type::Reference {
                mutable: false,
                target,
            } if !matches!(literal, Literal::String(_)) => self.resolve_type(&target),
            ty => ty,
        });
        match (literal, expected) {
            (
                Literal::Integer(raw),
                Some(ty @ (Type::Integer { .. } | Type::Isize | Type::Usize)),
            ) if integer_suffix(raw).is_none() => {
                return ty;
            }
            (Literal::Float(raw), Some(ty)) if is_float(&ty) && float_suffix(raw).is_none() => {
                return ty;
            }
            _ => {}
        }
        match literal {
            Literal::Integer(raw) => {
                let suffix = integer_suffix(raw);
                primitive_type(suffix.unwrap_or("i32")).unwrap_or(Type::Error)
            }
            Literal::Float(raw) => {
                let suffix = float_suffix(raw);
                primitive_type(suffix.unwrap_or("f32")).unwrap_or(Type::Error)
            }
            // A string literal borrows static text (02 §07.03).
            Literal::String(_) => Type::Reference {
                mutable: false,
                target: Box::new(Type::Str),
            },
            Literal::Character(_) => Type::Char,
            Literal::Boolean(_) => Type::Bool,
            Literal::Unit => Type::Unit,
        }
    }
}

/// How a message writes `ty` if it has no size of its own and is not a
/// `dyn` type: a `Slice<T>` (02 §07.03).
pub(crate) fn unsized_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Str => Some("str".to_owned()),
        Type::Named(key, _) if super::is_prelude_type(key, "Slice") => Some("Slice<T>".to_owned()),
        _ => None,
    }
}

/// `ty` with each read parameter's view taken off: a method that reads an
/// `f32` fits where an `Fn(f32)` is wanted (03 §09.01).
fn read_parameters_by_value(ty: Type) -> Type {
    match ty {
        Type::Function(parameters, result) => Type::Function(
            parameters
                .into_iter()
                .map(|parameter| match parameter {
                    Type::Reference {
                        mutable: false,
                        target,
                    } => *target,
                    other => other,
                })
                .collect(),
            result,
        ),
        other => other,
    }
}

impl TypeChecker<'_> {
    /// The type of `Type.method` named as a value (03 §09.01): the method's
    /// function type, its receiver first in the mode the method declares.
    /// Several impls of one generic trait give one each; the expected type
    /// picks (T0045 for none, T0046 for several). `None` when `name` is no
    /// method of the type, which is then a variant or T0006.
    pub(crate) fn infer_method_value(
        &mut self,
        module_index: usize,
        expression: &Expression,
        receiver: &Type,
        name: &str,
        expected: Option<&Type>,
        explicit: Option<&[TypeExpression]>,
    ) -> Option<Type> {
        let module = &self.project.modules[module_index];
        let range = module.source.range(expression.span);
        let resolved = unwrap_pointer_type(self.resolve_type(receiver), &|key| {
            self.has_method(key, name)
        });
        let candidates = match &resolved {
            Type::Parameter { node, .. } => self.bound_methods(
                *node,
                name,
                &range,
                explicit.map(|written| (written, module)),
                module.key(expression.id),
            ),
            Type::Named(key, arguments) if key.kind == SymbolKind::Type => {
                if let Some(candidates) = self.impl_overloads(&resolved, name) {
                    candidates
                } else if let Some(methods) = self.generic_impl_methods(&resolved, name) {
                    if let Some(reason) = chain_operation(key, name) {
                        self.error(
                            "T0076",
                            format!(
                                "`{}.{name}` {reason}, so it can't be a function value; wrap it in a lambda that consumes the chain",
                                key.name
                            ),
                            range.clone(),
                        );
                    }
                    if is_prelude_type(key, "Table") {
                        self.note_table_value(module_index, expression);
                    }
                    if methods.len() == 1 {
                        let method = &methods[0];
                        self.record_impl_method_value(module_index, expression, &resolved, method);
                        let ty = self.instantiate_impl_method(
                            method,
                            &resolved,
                            explicit.map(|written| (written, module)),
                            range,
                            module.key(expression.id),
                        );
                        let ty = with_receiver(ty, &resolved, method.receiver);
                        // Type arguments, a length among them, come from the
                        // expected `Fn` type (03 §09.01 rule 7).
                        self.fill_from_expected_function(
                            &ty,
                            expected,
                            module.source.range(expression.span),
                        );
                        return Some(ty);
                    }
                    self.impl_method_candidates(&methods)
                } else if !arguments.is_empty() {
                    return None;
                } else {
                    if explicit.is_some() {
                        self.error(
                            "T0035",
                            format!(
                                "`::<…>` gives type arguments to a generic method, and `{name}` takes none"
                            ),
                            range,
                        );
                        return Some(Type::Error);
                    }
                    let ty = self.method_type(&resolved, name)?;
                    let mode = self.impl_receiver_mode(&resolved, name);
                    let ty = with_receiver(ty, &resolved, mode);
                    if let Some((via, origin)) = self.concrete_method(&resolved, name) {
                        self.record_method_call(
                            module_index,
                            expression,
                            &super::bounds::Candidate {
                                origin,
                                ty: Type::Error,
                                receiver: None,
                                via,
                                arguments: Vec::new(),
                            },
                        );
                    }
                    return Some(ty);
                }
            }
            _ => return None,
        };
        let candidates: Vec<super::bounds::Candidate> = candidates
            .into_iter()
            .map(|mut candidate| {
                candidate.ty = with_receiver(candidate.ty, &resolved, candidate.receiver);
                candidate
            })
            .collect();
        let expected = expected.map(|expected| self.expected_value_type(expected));
        let fitting: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                expected.as_ref().is_none_or(|expected| {
                    let ty = self.resolve_type(&candidate.ty);
                    super::traits::compatible(expected, &ty)
                        || super::traits::compatible(expected, &read_parameters_by_value(ty))
                })
            })
            .map(|(index, _)| index)
            .collect();
        let origins = |indices: &[usize]| {
            indices
                .iter()
                .map(|index| format!("`{}`", candidates[*index].origin))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match fitting.as_slice() {
            [] if candidates.is_empty() => None,
            [chosen] => {
                let candidate = candidates[*chosen].clone();
                self.record_method_call(module_index, expression, &candidate);
                Some(candidate.ty)
            }
            [] => {
                let all: Vec<usize> = (0..candidates.len()).collect();
                self.error(
                    "T0045",
                    format!(
                        "no `{name}` has the expected type; it comes from {}",
                        origins(&all)
                    ),
                    range,
                );
                Some(Type::Error)
            }
            several => {
                self.error(
                    "T0046",
                    format!(
                        "`{name}` from {} could each be this value; pass it where an `Fn` bound gives its type",
                        origins(several)
                    ),
                    range,
                );
                Some(Type::Error)
            }
        }
    }
}

impl TypeChecker<'_> {
    /// The type a value named where `expected` is wanted must have: a
    /// generic's `F: Fn(A) -> R` for an argument passed for `F`.
    pub(crate) fn expected_value_type(&mut self, expected: &Type) -> Type {
        match self.resolve_type(expected) {
            Type::Variable(variable) => match self.variable_fn_bound(variable) {
                Some((parameters, result)) => Type::Function(parameters, Box::new(result)),
                None => Type::Variable(variable),
            },
            other => other,
        }
    }

    /// Fills the open type arguments of the function value `ty` from the
    /// function type `expected` gives it: each parameter, the value a view
    /// parameter views, and the result (03 §09.01 rule 7).
    pub(crate) fn fill_from_expected_function(
        &mut self,
        ty: &Type,
        expected: Option<&Type>,
        range: SourceRange,
    ) {
        let Type::Function(parameters, result) = ty else {
            return;
        };
        let Some((wanted, wanted_result)) = self.expected_function(expected) else {
            return;
        };
        if wanted.len() != parameters.len() {
            return;
        }
        for (parameter, wanted) in parameters.iter().zip(wanted) {
            let parameter = match (self.resolve_type(parameter), self.resolve_type(&wanted)) {
                (Type::Reference { target, .. }, wanted)
                    if !matches!(wanted, Type::Reference { .. } | Type::Variable(_)) =>
                {
                    *target
                }
                (parameter, _) => parameter,
            };
            self.unify_if_compatible(wanted, parameter, &range);
        }
        self.unify_if_compatible(wanted_result, (**result).clone(), &range);
    }

    /// Unifies `wanted` and `have` when they can agree; a mismatch is left
    /// for the check of the argument or the bound to report.
    fn unify_if_compatible(&mut self, wanted: Type, have: Type, range: &SourceRange) {
        let (wanted, have) = (self.resolve_type(&wanted), self.resolve_type(&have));
        if wanted != have && super::traits::compatible(&wanted, &have) {
            self.unify(wanted, have, range.clone(), "the function value");
        }
    }

    /// The parameters and result of the function type `expected` gives a
    /// value, directly or through an `Fn` bound.
    pub(crate) fn expected_function(
        &mut self,
        expected: Option<&Type>,
    ) -> Option<(Vec<Type>, Type)> {
        match self.expected_value_type(expected?) {
            Type::Function(parameters, result) => Some((parameters, *result)),
            _ => None,
        }
    }
}

/// A method's type with its receiver `owner` first, in the mode the method
/// takes `this`; a method without `this` is unchanged.
pub(crate) fn with_receiver(
    ty: Type,
    owner: &Type,
    mode: Option<crate::ast::ReceiverMode>,
) -> Type {
    let (Some(mode), Type::Function(parameters, result)) = (mode, &ty) else {
        return ty;
    };
    let receiver = match mode {
        crate::ast::ReceiverMode::Consume => owner.clone(),
        mode => Type::Reference {
            mutable: mode == crate::ast::ReceiverMode::Mutable,
            target: Box::new(owner.clone()),
        },
    };
    Type::Function(
        std::iter::once(receiver)
            .chain(parameters.iter().cloned())
            .collect(),
        result.clone(),
    )
}

impl TypeChecker<'_> {
    /// Records the impl method a value `Type.method` names, as a call's
    /// callee records it.
    fn record_impl_method_value(
        &mut self,
        module_index: usize,
        expression: &Expression,
        receiver: &Type,
        method: &super::generic_impls::ImplMethod,
    ) {
        let mut bindings = HashMap::new();
        super::generic_impls::match_pattern(
            &method.self_type,
            &unwrap_reference_type(self.resolve_type(receiver)),
            &method.impl_parameters,
            &mut bindings,
        );
        let candidate = super::bounds::Candidate {
            origin: method.origin.clone(),
            ty: Type::Error,
            receiver: method.receiver,
            via: method.via(),
            arguments: method
                .trait_arguments
                .iter()
                .map(|argument| generics::substitute(argument, &bindings))
                .collect(),
        };
        self.record_method_call(module_index, expression, &candidate);
    }
}

/// Why the prelude operation `owner.name` can't be a function value: its
/// result is a chain, whose loop is built where it is consumed (03 §09.04,
/// 04 §11.02). `None` for any other operation.
fn chain_operation(owner: &SymbolKey, name: &str) -> Option<&'static str> {
    if owner.module != [crate::project::PRELUDE_MODULE] {
        return None;
    }
    match crate::project::known::chain_role(&owner.name, name) {
        crate::project::known::Chain::Source => Some("starts a chain"),
        crate::project::known::Chain::Step if owner.name == "Sequence" => {
            Some("is a step of a chain")
        }
        _ => None,
    }
}
