use super::*;
use crate::ast::ParameterMode;
use crate::resolver::{InheritedMethod, ResolvedModule};

/// The function each symbol names: the one it declares, else the trait
/// default an impl inherits. Built once, so each symbol's info is a lookup.
pub(super) struct FunctionIndex<'a> {
    resolved: &'a ResolvedProject,
    written: BTreeMap<SymbolKey, &'a Function>,
    inherited: BTreeMap<SymbolKey, InheritedMethod<'a>>,
    /// [`signature_from`] for each method it names.
    signature_from: BTreeMap<SymbolKey, SymbolKey>,
    generics: BTreeMap<SymbolKey, Generics<'a>>,
}

impl<'a> FunctionIndex<'a> {
    pub(super) fn new(resolved: &'a ResolvedProject) -> Self {
        let mut written = BTreeMap::new();
        let mut signature_from = BTreeMap::new();
        for module in &resolved.modules {
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Function(function) => {
                        let key = SymbolKey {
                            module: module.module_path.clone(),
                            name: function.name.clone(),
                            kind: SymbolKind::Function,
                        };
                        written.entry(key).or_insert(function);
                    }
                    DeclarationKind::Impl(implementation) => {
                        let target = resolved
                            .reference_index
                            .get(&module.key(implementation.target.id));
                        let Some(ReferenceTarget::Global(target)) = target else {
                            continue;
                        };
                        let derived_from = implementation
                            .trait_ref
                            .as_ref()
                            .filter(|_| implementation.section)
                            .and_then(|trait_ref| {
                                resolved.reference_index.get(&module.key(trait_ref.id))
                            });
                        for method in &implementation.methods {
                            let key = target.member(&method.name, SymbolKind::Method);
                            if let Some(ReferenceTarget::Global(trait_key)) = derived_from {
                                if method.signature.as_ref().is_some_and(|site| site.derived) {
                                    signature_from
                                        .entry(key.clone())
                                        .or_insert_with(|| trait_key.clone());
                                }
                            }
                            written.entry(key).or_insert(method);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut inherited = BTreeMap::new();
        for method in resolved.inherited_methods() {
            inherited.entry(method.key(resolved)).or_insert(method);
        }
        FunctionIndex {
            resolved,
            written,
            inherited,
            signature_from,
            generics: generics_by_symbol(resolved),
        }
    }
}

pub(super) fn symbol_info(
    functions: &FunctionIndex<'_>,
    analysis: Checked<'_>,
    symbol: &Symbol,
) -> SymbolInfo {
    let checked = analysis.types;
    let effects = analysis.effects;
    let symbol_type = checked.symbol_types.get(&symbol.key);
    let resolved = functions.resolved;
    // A method an impl inherits has the trait's default as its function.
    let written = functions.written.get(&symbol.key).copied();
    let inherited = written
        .is_none()
        .then(|| functions.inherited.get(&symbol.key))
        .flatten();
    let function = written.or(inherited.map(|inherited| inherited.method));
    let mut signature =
        function.and_then(|function| signature_for_function(checked, function, symbol_type?));
    if let (Some(signature), Some(function), Some(sources)) = (
        signature.as_mut(),
        function,
        analysis.result_sources.get(&symbol.key),
    ) {
        signature.views = sources
            .iter()
            .filter_map(|index| function.parameters.get(*index))
            .map(|parameter| parameter.name.clone())
            .collect();
    }
    let parameters = signature
        .as_ref()
        .map(|signature| {
            signature
                .parameters
                .iter()
                .map(|parameter| OwnershipParameter {
                    name: parameter.name.clone(),
                    mode: parameter.passing,
                    on_a_thread: checked
                        .thread_parameters
                        .contains(&(symbol.key.clone(), parameter.name.clone())),
                })
                .collect()
        })
        .unwrap_or_default();
    let result_mode = match signature.as_ref() {
        Some(signature) if !signature.views.is_empty() => ResultMode::Borrowed,
        Some(Signature {
            result: TypeExpr::Primitive { name },
            ..
        }) if name == "unit" => ResultMode::Unit,
        Some(Signature {
            result: TypeExpr::Reference { .. },
            ..
        }) => ResultMode::Borrowed,
        Some(_) => ResultMode::Owned,
        None => ResultMode::Unknown,
    };

    SymbolInfo {
        symbol: SymbolRef {
            module: symbol.key.module.join(":"),
            name: symbol.key.name.clone(),
            kind: symbol_kind(symbol.key.kind),
        },
        exported: symbol.exported,
        type_expr: symbol_type.and_then(|ty| type_expr_from_type(checked, ty)),
        signature,
        ownership: OwnershipInfo {
            parameters,
            result_mode,
            receiver_fields: analysis.method_fields.get(&symbol.key).map(|uses| {
                let (reads, writes) = crate::ownership::field_names(uses);
                ReceiverFields {
                    reads: reads.into_iter().collect(),
                    writes: writes.into_iter().collect(),
                    whole: uses.whole.clone(),
                }
            }),
        },
        // Known only where the effect analysis computed the set, so an
        // unknown set is never reported as "pure".
        effects: match effects.get(&symbol.key) {
            Some(names) => EffectInfo {
                status: EffectStatus::Known,
                names: names.names(),
                causes: analysis
                    .effect_causes
                    .get(&symbol.key)
                    .into_iter()
                    .flatten()
                    .map(|cause| EffectCauseInfo {
                        effect: cause.effect.to_string(),
                        what: cause.what.clone(),
                        range: cause.range.clone(),
                    })
                    .collect(),
            },
            None => EffectInfo {
                status: EffectStatus::Unknown,
                names: Vec::new(),
                causes: Vec::new(),
            },
        },
        effects_computed: analysis.computed_effects.contains(&symbol.key),
        constraints: constraints_for(resolved, &functions.generics, &symbol.key),
        declaration: symbol.declaration.clone(),
        inherited_from: inherited.map(|inherited| SymbolRef {
            module: inherited.trait_key.module.join(":"),
            name: inherited.trait_key.name.clone(),
            kind: symbol_kind(inherited.trait_key.kind),
        }),
        signature_from: functions
            .signature_from
            .get(&symbol.key)
            .map(|trait_key| SymbolRef {
                module: trait_key.module.join(":"),
                name: trait_key.name.clone(),
                kind: symbol_kind(trait_key.kind),
            }),
    }
}

/// A generic declaration's bounds, one per parameter and bound in written
/// order: `S: Sequence<Item = E>`, `E: Copy`. A
/// function's, a type's and a trait's, and a method's: its impl's, then
/// its own.
fn constraints_for(
    resolved: &ResolvedProject,
    generics: &BTreeMap<SymbolKey, Generics<'_>>,
    key: &SymbolKey,
) -> Vec<String> {
    let Some(generics) = generics.get(key) else {
        return Vec::new();
    };
    let mut constraints = generics
        .implementation
        .map(|parameters| bounds_text(resolved, generics.module, parameters, &[]))
        .unwrap_or_default();
    constraints.extend(bounds_text(
        resolved,
        generics.module,
        generics.parameters,
        generics.where_clause,
    ));
    constraints
}

/// Where a symbol's bounds are written: its own parameters and `where`,
/// and for a method its impl's parameters.
pub(super) struct Generics<'a> {
    module: &'a ResolvedModule,
    implementation: Option<&'a [crate::ast::TypeParameter]>,
    parameters: &'a [crate::ast::TypeParameter],
    where_clause: &'a [crate::ast::WherePredicate],
}

/// The declaration whose bounds each symbol shows, the first in module
/// order. A method's impl may be in another module than its type.
fn generics_by_symbol(resolved: &ResolvedProject) -> BTreeMap<SymbolKey, Generics<'_>> {
    let mut generics = BTreeMap::new();
    for module in &resolved.modules {
        let own = |name: &str, kind| SymbolKey {
            module: module.module_path.clone(),
            name: name.to_owned(),
            kind,
        };
        for declaration in &module.ast.declarations {
            let (key, found) = match &declaration.kind {
                DeclarationKind::Function(function) => (
                    own(&function.name, SymbolKind::Function),
                    Generics {
                        module,
                        implementation: None,
                        parameters: &function.type_parameters,
                        where_clause: &function.where_clause,
                    },
                ),
                DeclarationKind::Type(declaration) => (
                    own(&declaration.name, SymbolKind::Type),
                    Generics {
                        module,
                        implementation: None,
                        parameters: &declaration.type_parameters,
                        where_clause: &[],
                    },
                ),
                DeclarationKind::Trait(declaration) => (
                    own(&declaration.name, SymbolKind::Trait),
                    Generics {
                        module,
                        implementation: None,
                        parameters: &declaration.type_parameters,
                        where_clause: &[],
                    },
                ),
                DeclarationKind::Impl(implementation) => {
                    // The impl's target as resolved; a builtin type, which
                    // resolves to nothing, by its written name.
                    let owner = match resolved
                        .reference_index
                        .get(&module.key(implementation.target.id))
                    {
                        Some(ReferenceTarget::Global(target)) => target.clone(),
                        Some(_) => continue,
                        None => own(&implementation.target.written(), SymbolKind::Type),
                    };
                    for function in &implementation.methods {
                        generics
                            .entry(owner.member(&function.name, SymbolKind::Method))
                            .or_insert(Generics {
                                module,
                                implementation: Some(&implementation.type_parameters),
                                parameters: &function.type_parameters,
                                where_clause: &function.where_clause,
                            });
                    }
                    continue;
                }
                _ => continue,
            };
            generics.entry(key).or_insert(found);
        }
    }
    generics
}

/// The bounds of `parameters` and the `where` predicates, as written.
fn bounds_text(
    resolved: &ResolvedProject,
    module: &crate::resolver::ResolvedModule,
    parameters: &[crate::ast::TypeParameter],
    where_clause: &[crate::ast::WherePredicate],
) -> Vec<String> {
    let mut constraints = Vec::new();
    for parameter in parameters {
        let Some(info) = resolved.type_parameters.get(&module.key(parameter.id)) else {
            continue;
        };
        // Written order: the parameter's list, then `where`.
        let mut written: Vec<String> = parameter
            .bounds
            .iter()
            .chain(
                where_clause
                    .iter()
                    .filter(|predicate| predicate.ty.path == [parameter.name.clone()])
                    .flat_map(|predicate| &predicate.bounds),
            )
            .map(crate::ast::TypeExpression::written)
            .filter(|bound| info.bounds.contains(bound))
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        written.retain(|bound| seen.insert(bound.clone()));
        constraints.extend(
            written
                .into_iter()
                .map(|bound| format!("{}: {bound}", info.name)),
        );
    }
    // Predicates on other types (`Pair<T>: Show`), in written order.
    for predicate in where_clause {
        let bare = parameters
            .iter()
            .any(|parameter| predicate.ty.path == [parameter.name.clone()]);
        if bare || predicate.bounds.is_empty() {
            continue;
        }
        let bounds: Vec<String> = predicate
            .bounds
            .iter()
            .map(crate::ast::TypeExpression::written)
            .collect();
        constraints.push(format!(
            "{}: {}",
            predicate.ty.written(),
            bounds.join(" + ")
        ));
    }
    constraints
}

pub(super) fn signature_for_function(
    checked: &TypeCheckOutput,
    function: &Function,
    ty: &Type,
) -> Option<Signature> {
    let Type::Function(parameter_types, result_type) = ty else {
        return None;
    };
    let skip_receiver = usize::from(function.declared_receiver().is_some());
    let expected_params = function.parameters.len().saturating_sub(skip_receiver);
    if parameter_types.len() != expected_params {
        return None;
    }
    let parameters = function
        .parameters
        .iter()
        .skip(skip_receiver)
        .zip(parameter_types)
        .map(|(parameter, ty)| {
            let passing = match parameter.mode {
                ParameterMode::Read => PassingMode::SharedBorrow,
                ParameterMode::Mut => PassingMode::MutableBorrow,
                ParameterMode::Move => PassingMode::Value,
            };
            Some(SignatureParameter {
                name: parameter.name.clone(),
                r#type: type_expr_from_type(checked, ty)?,
                passing,
                mode: Some(parameter.mode.into()),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Signature {
        parameters,
        result: type_expr_from_type(checked, result_type)?,
        views: Vec::new(),
    })
}

pub(crate) fn function_for_symbol<'a>(
    resolved: &'a ResolvedProject,
    key: &SymbolKey,
) -> Option<&'a Function> {
    for module in &resolved.modules {
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function)
                    if key.kind == SymbolKind::Function
                        && module.module_path == key.module
                        && key.name == function.name =>
                {
                    return Some(function);
                }
                DeclarationKind::Impl(implementation) => {
                    let target = resolved
                        .reference_index
                        .get(&module.key(implementation.target.id));
                    let Some(ReferenceTarget::Global(target)) = target else {
                        continue;
                    };
                    for method in &implementation.methods {
                        if key.kind == SymbolKind::Method
                            && target.module == key.module
                            && SymbolKey::member_name(&target.name, &method.name) == key.name
                        {
                            return Some(method);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// The trait a method's signature comes from, when a `when` section's
/// `.srd` doesn't write it (01 §05.04.06).
pub(crate) fn signature_from(resolved: &ResolvedProject, key: &SymbolKey) -> Option<SymbolKey> {
    if key.kind != SymbolKind::Method {
        return None;
    }
    for module in &resolved.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let Some(trait_ref) = implementation
                .trait_ref
                .as_ref()
                .filter(|_| implementation.section)
            else {
                continue;
            };
            let Some(ReferenceTarget::Global(target)) = resolved
                .reference_index
                .get(&module.key(implementation.target.id))
            else {
                continue;
            };
            let derived = implementation.methods.iter().any(|method| {
                target.module == key.module
                    && SymbolKey::member_name(&target.name, &method.name) == key.name
                    && method.signature.as_ref().is_some_and(|site| site.derived)
            });
            if !derived {
                continue;
            }
            if let Some(ReferenceTarget::Global(trait_key)) =
                resolved.reference_index.get(&module.key(trait_ref.id))
            {
                return Some(trait_key.clone());
            }
        }
    }
    None
}

pub(crate) fn symbol_kind(kind: SymbolKind) -> SemanticSymbolKind {
    match kind {
        SymbolKind::Type => SemanticSymbolKind::Type,
        SymbolKind::Function => SemanticSymbolKind::Function,
        SymbolKind::Value => SemanticSymbolKind::Value,
        SymbolKind::Method => SemanticSymbolKind::Method,
        SymbolKind::Variant => SemanticSymbolKind::Variant,
        SymbolKind::Trait => SemanticSymbolKind::Trait,
    }
}

/// `ty` as the semantic model writes it; `None` for an unknown or an error.
/// `checked` gives each closure's lambda its range.
pub(super) fn type_expr_from_type(checked: &TypeCheckOutput, ty: &Type) -> Option<TypeExpr> {
    let convert = |ty: &Type| type_expr_from_type(checked, ty);
    Some(match ty {
        Type::Unit => TypeExpr::Primitive {
            name: "unit".to_owned(),
        },
        Type::Never => TypeExpr::Primitive {
            name: "never".to_owned(),
        },
        Type::Bool => TypeExpr::Primitive {
            name: "bool".to_owned(),
        },
        Type::Char => TypeExpr::Primitive {
            name: "char".to_owned(),
        },
        Type::Str => TypeExpr::Primitive {
            name: "str".to_owned(),
        },
        // A length stands only as `Array`'s argument, written there.
        Type::Length(_) => return None,
        Type::Integer { signed, bits } => TypeExpr::Primitive {
            name: format!("{}{bits}", if *signed { "i" } else { "u" }),
        },
        Type::Isize => TypeExpr::Primitive {
            name: "isize".to_owned(),
        },
        Type::Usize => TypeExpr::Primitive {
            name: "usize".to_owned(),
        },
        Type::Float { bits } => TypeExpr::Primitive {
            name: format!("f{bits}"),
        },
        Type::Named(key, arguments) => {
            let mut named = type_expr_from_key(key);
            if let TypeExpr::Named {
                arguments: named_arguments,
                ..
            } = &mut named
            {
                *named_arguments = arguments
                    .iter()
                    .map(|argument| match argument {
                        Type::Length(length) => Some(TypeArgument::IntegerConstant {
                            integer_constant: length.to_string(),
                        }),
                        argument => convert(argument).map(TypeArgument::Type),
                    })
                    .collect::<Option<Vec<_>>>()?;
            }
            named
        }
        Type::Parameter { name, .. } => TypeExpr::Parameter { name: name.clone() },
        Type::Projection {
            base,
            trait_key,
            arguments,
            associated,
        } => TypeExpr::Projection {
            base: Box::new(convert(base)?),
            module: trait_key.module.join(":"),
            name: trait_key.name.clone(),
            arguments: arguments
                .iter()
                .map(|argument| convert(argument).map(TypeArgument::Type))
                .collect::<Option<Vec<_>>>()?,
            associated: associated.clone(),
        },
        Type::Reference { mutable, target } => TypeExpr::Reference {
            mutable: *mutable,
            target: Box::new(convert(target)?),
        },
        Type::Closure {
            lambda,
            parameters,
            result,
            ..
        } => TypeExpr::Closure {
            lambda: checked
                .expressions
                .iter()
                .find(|expression| expression.node == *lambda)?
                .range
                .clone(),
            parameters: parameters.iter().map(convert).collect::<Option<Vec<_>>>()?,
            result: Box::new(convert(result)?),
        },
        Type::Tuple(elements) => TypeExpr::Tuple {
            elements: elements.iter().map(convert).collect::<Option<Vec<_>>>()?,
        },
        Type::Function(parameters, result) => TypeExpr::Function {
            parameters: parameters.iter().map(convert).collect::<Option<Vec<_>>>()?,
            result: Box::new(convert(result)?),
        },
        Type::DynamicFunction {
            parameters,
            result,
            effects,
            capabilities,
        } => TypeExpr::DynamicFunction {
            parameters: parameters.iter().map(convert).collect::<Option<Vec<_>>>()?,
            result: Box::new(convert(result)?),
            effects: effects.names(),
            capabilities: capabilities
                .names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        },
        Type::DynamicTrait {
            trait_key,
            arguments,
            associated,
            effects,
            capabilities,
        } => TypeExpr::DynamicTrait {
            module: trait_key.module.join(":"),
            name: trait_key.name.clone(),
            arguments: arguments
                .iter()
                .map(|argument| convert(argument).map(TypeArgument::Type))
                .collect::<Option<Vec<_>>>()?,
            associated: associated
                .iter()
                .map(|(name, ty)| Some((name.clone(), convert(ty)?)))
                .collect::<Option<_>>()?,
            effects: effects.names(),
            capabilities: capabilities
                .names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        },
        Type::Variable(_) | Type::Error => return None,
    })
}

pub(super) fn type_expr_from_key(key: &SymbolKey) -> TypeExpr {
    if key.module == ["builtin"] {
        TypeExpr::Primitive {
            name: key.name.clone(),
        }
    } else {
        TypeExpr::Named {
            module: key.module.join(":"),
            name: key.name.clone(),
            arguments: Vec::new(),
        }
    }
}

pub(super) fn type_infos_for_module(
    resolved: &ResolvedProject,
    module: &crate::resolver::ResolvedModule,
) -> Vec<TypeInfo> {
    if resolved.diagnostics.iter().any(|diagnostic| {
        diagnostic.primary.path == module.source_path && diagnostic.severity == Severity::Error
    }) {
        return Vec::new();
    }
    module
        .ast
        .declarations
        .iter()
        .filter_map(|declaration| {
            if let DeclarationKind::Trait(trait_decl) = &declaration.kind {
                return Some(TypeInfo {
                    r#type: TypeRef {
                        module: module.module_path.join(":"),
                        name: trait_decl.name.clone(),
                    },
                    type_parameters: trait_decl
                        .type_parameters
                        .iter()
                        .map(|parameter| parameter.name.clone())
                        .collect(),
                    kind: TypeDefinitionKind::Trait,
                    fields: Vec::new(),
                    variants: Vec::new(),
                    thread_safety: None,
                    derived_traits: Vec::new(),
                    base: None,
                    associated_types: trait_decl
                        .associated_types
                        .iter()
                        .map(|associated| associated.name.clone())
                        .collect(),
                    traits: Vec::new(),
                    table: None,
                });
            }
            let DeclarationKind::Type(type_declaration) = &declaration.kind else {
                return None;
            };
            let (kind, fields, variants) = match &type_declaration.definition {
                TypeDefinition::Record(fields) => (
                    TypeDefinitionKind::Record,
                    field_infos(resolved, module, fields),
                    Vec::new(),
                ),
                TypeDefinition::Union(variants) => {
                    let variants = variants
                        .iter()
                        .map(|variant| {
                            let literal_value =
                                variant.constant.as_ref().and_then(literal_value_from_ast);
                            let (payload_kind, fields) = if literal_value.is_some() {
                                (PayloadKind::Literal, Vec::new())
                            } else if let Some(fields) = &variant.fields {
                                (PayloadKind::Struct, field_infos(resolved, module, fields))
                            } else if let Some(record_fields) =
                                record_fields_for_variant(module, &variant.name)
                            {
                                (
                                    PayloadKind::Record,
                                    field_infos(resolved, module, record_fields),
                                )
                            } else {
                                (PayloadKind::Unit, Vec::new())
                            };
                            VariantInfo {
                                name: variant.name.clone(),
                                payload_kind,
                                fields,
                                literal_value,
                                code: None,
                            }
                        })
                        .collect::<Vec<_>>();
                    (TypeDefinitionKind::Union, Vec::new(), variants)
                }
                TypeDefinition::Schema(fields) => (
                    TypeDefinitionKind::Schema,
                    field_infos(resolved, module, fields),
                    Vec::new(),
                ),
                TypeDefinition::Nominal(_) => (TypeDefinitionKind::Nominal, Vec::new(), Vec::new()),
                TypeDefinition::Alias(_) => (TypeDefinitionKind::Alias, Vec::new(), Vec::new()),
            };
            let base = match &type_declaration.definition {
                TypeDefinition::Nominal(base) | TypeDefinition::Alias(base) => {
                    type_expr_for_expression(resolved, module, base)
                }
                _ => None,
            };
            let mut fields = fields;
            fields.sort_by(|left, right| left.name.cmp(&right.name));
            let mut variants = variants;
            variants.sort_by(|left, right| left.name.cmp(&right.name));
            for variant in &mut variants {
                variant
                    .fields
                    .sort_by(|left, right| left.name.cmp(&right.name));
            }
            Some(TypeInfo {
                r#type: TypeRef {
                    module: module.module_path.join(":"),
                    name: type_declaration.name.clone(),
                },
                type_parameters: type_declaration
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.clone())
                    .collect(),
                kind,
                fields,
                variants,
                associated_types: Vec::new(),
                traits: Vec::new(),
                table: type_declaration.table.as_ref().map(|options| TableInfo {
                    handles: options.handles,
                    storage: (kind == TypeDefinitionKind::Union)
                        .then(|| "soa-per-variant".to_owned()),
                    sorted: options
                        .sorted
                        .iter()
                        .map(|column| column.name.clone())
                        .collect(),
                }),
                thread_safety: None,
                derived_traits: Vec::new(),
                base,
            })
        })
        .collect()
}

pub(super) fn field_infos(
    resolved: &ResolvedProject,
    module: &crate::resolver::ResolvedModule,
    fields: &[crate::ast::FieldDeclaration],
) -> Vec<FieldInfo> {
    fields
        .iter()
        .map(|field| FieldInfo {
            name: field.name.clone(),
            r#type: type_expr_for_expression(resolved, module, &field.ty),
            flatten: field.flatten,
        })
        .collect()
}

/// The `+ Send + Sync` a written `dyn` type states (03 §10.01).
fn written_capabilities(expression: &crate::ast::TypeExpression) -> Vec<String> {
    expression
        .capabilities
        .names()
        .into_iter()
        .map(str::to_owned)
        .collect()
}

pub(super) fn type_expr_for_expression(
    resolved: &ResolvedProject,
    module: &crate::resolver::ResolvedModule,
    expression: &crate::ast::TypeExpression,
) -> Option<TypeExpr> {
    let base = if let Some(callable) = &expression.callable {
        let effects = callable.effects.names();
        TypeExpr::DynamicFunction {
            parameters: callable
                .parameters
                .iter()
                .map(|parameter| type_expr_for_expression(resolved, module, parameter))
                .collect::<Option<_>>()?,
            result: Box::new(type_expr_for_expression(
                resolved,
                module,
                &callable.result,
            )?),
            effects,
            capabilities: written_capabilities(expression),
        }
    } else if expression.tuple {
        TypeExpr::Tuple {
            elements: expression
                .arguments
                .iter()
                .map(|element| type_expr_for_expression(resolved, module, element))
                .collect::<Option<_>>()?,
        }
    } else {
        let target = resolved.reference_index.get(&module.key(expression.id))?;
        match target {
            ReferenceTarget::Global(key) if expression.dynamic => TypeExpr::DynamicTrait {
                module: key.module.join(":"),
                name: key.name.clone(),
                arguments: expression
                    .arguments
                    .iter()
                    .map(|argument| {
                        type_expr_for_expression(resolved, module, argument).map(TypeArgument::Type)
                    })
                    .collect::<Option<_>>()?,
                associated: expression
                    .associated
                    .iter()
                    .map(|argument| {
                        Some((
                            argument.name.clone(),
                            type_expr_for_expression(resolved, module, &argument.ty)?,
                        ))
                    })
                    .collect::<Option<_>>()?,
                effects: expression.effects.names(),
                capabilities: written_capabilities(expression),
            },
            ReferenceTarget::Global(key) => match type_expr_from_key(key) {
                TypeExpr::Named {
                    module: path, name, ..
                } => TypeExpr::Named {
                    module: path,
                    name,
                    arguments: expression
                        .arguments
                        .iter()
                        .map(|argument| match argument.constant {
                            Some(length) => Some(TypeArgument::IntegerConstant {
                                integer_constant: length.to_string(),
                            }),
                            None => type_expr_for_expression(resolved, module, argument)
                                .map(TypeArgument::Type),
                        })
                        .collect::<Option<_>>()?,
                },
                primitive => primitive,
            },
            ReferenceTarget::Local { node, .. } => {
                let base = TypeExpr::Parameter {
                    name: resolved.type_parameters.get(node)?.name.clone(),
                };
                match resolved.projections.get(&module.key(expression.id)) {
                    Some((parameter, associated)) => {
                        projection_expr(resolved, base, *parameter, associated)?
                    }
                    None => base,
                }
            }
            ReferenceTarget::GlobalVariant(_, _) => return None,
        }
    };
    // `&mut &T`: the first marker is the outermost reference.
    Some(
        expression
            .references
            .iter()
            .rev()
            .fold(base, |target, reference| TypeExpr::Reference {
                mutable: *reference == crate::ast::ReferenceKind::Mutable,
                target: Box::new(target),
            }),
    )
}

/// `S.Item` as written: the first bound of `S` whose trait declares
/// `Item`, with the bound's arguments (01 §05.06). `None` when no bound
/// declares it (T0074).
fn projection_expr(
    resolved: &ResolvedProject,
    base: TypeExpr,
    parameter: crate::resolver::NodeKey,
    associated: &str,
) -> Option<TypeExpr> {
    let module = resolved
        .modules
        .iter()
        .find(|module| module.id == parameter.module)?;
    resolved
        .trait_bounds
        .get(&parameter)?
        .iter()
        .find_map(|bound| {
            let Some(ReferenceTarget::Global(key)) =
                resolved.reference_index.get(&module.key(bound.id))
            else {
                return None;
            };
            let declares = resolved.modules.iter().any(|candidate| {
                candidate.module_path == key.module
                    && candidate.ast.declarations.iter().any(|declaration| {
                        matches!(&declaration.kind, DeclarationKind::Trait(declared)
                            if declared.name == key.name
                                && declared.associated_types.iter().any(|item| item.name == associated))
                    })
            });
            declares.then(|| {
                Some(TypeExpr::Projection {
                    base: Box::new(base.clone()),
                    module: key.module.join(":"),
                    name: key.name.clone(),
                    arguments: bound
                        .arguments
                        .iter()
                        .map(|argument| {
                            type_expr_for_expression(resolved, module, argument)
                                .map(TypeArgument::Type)
                        })
                        .collect::<Option<_>>()?,
                    associated: associated.to_owned(),
                })
            })?
        })
}

pub(super) fn record_fields_for_variant<'a>(
    module: &'a crate::resolver::ResolvedModule,
    variant_name: &str,
) -> Option<&'a [crate::ast::FieldDeclaration]> {
    module.ast.declarations.iter().find_map(|declaration| {
        let DeclarationKind::Type(type_declaration) = &declaration.kind else {
            return None;
        };
        if type_declaration.name != variant_name {
            return None;
        }
        let TypeDefinition::Record(fields) = &type_declaration.definition else {
            return None;
        };
        Some(fields.as_slice())
    })
}

/// A variant constant's value; `None` for `()`, which no constant is.
pub(super) fn literal_value_from_ast(literal: &Literal) -> Option<LiteralValue> {
    Some(match literal {
        Literal::Integer(raw) => {
            let (value, suffix) = split_numeric_suffix(raw, integer_suffix(raw));
            LiteralValue::Integer { value, suffix }
        }
        Literal::Float(raw) => {
            let (value, suffix) = split_numeric_suffix(raw, float_suffix(raw));
            LiteralValue::Float { value, suffix }
        }
        Literal::String(value) => LiteralValue::String {
            value: value.clone(),
        },
        Literal::Character(value) => LiteralValue::Character {
            value: value.clone(),
        },
        Literal::Boolean(value) => LiteralValue::Boolean { value: *value },
        Literal::Unit => return None,
    })
}

pub(super) fn split_numeric_suffix(raw: &str, suffix: Option<&str>) -> (String, Option<String>) {
    match suffix {
        Some(suffix) => (
            raw[..raw.len() - suffix.len()].to_owned(),
            Some(suffix.to_owned()),
        ),
        None => (raw.to_owned(), None),
    }
}

pub(super) fn integer_suffix(raw: &str) -> Option<&str> {
    [
        "isize", "usize", "i128", "u128", "i64", "u64", "i32", "u32", "i16", "u16", "i8", "u8",
    ]
    .into_iter()
    .find(|suffix| raw.ends_with(suffix))
}

pub(super) fn float_suffix(raw: &str) -> Option<&str> {
    ["f32", "f64"]
        .into_iter()
        .find(|suffix| raw.ends_with(suffix))
}
