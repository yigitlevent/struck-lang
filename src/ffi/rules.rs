use super::*;
use bodies::{push_abi, push_record};

pub(super) fn check_data_type(
    module: &ResolvedModule,
    name: &String,
    span: Span,
    ty: &Type,
    records: &BTreeMap<SymbolKey, RecordEntry>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match ty {
        Type::Error
        | Type::Variable(_)
        | Type::Parameter { .. }
        | Type::Projection { .. }
        | Type::Length(_)
        | Type::Bool
        | Type::Char
        | Type::Integer { .. }
        | Type::Isize
        | Type::Usize
        | Type::Float { .. } => {}
        Type::Unit => {
            push_abi(module, span, "foreign data cannot be `()`", diagnostics);
        }
        Type::Never => {
            push_abi(module, span, "foreign data cannot be `never`", diagnostics);
        }
        Type::Str => {
            push_abi(
                module,
                span,
                format!("foreign data `{name}` cannot be `str`"),
                diagnostics,
            );
        }
        Type::Reference { .. } => {
            push_abi(
                module,
                span,
                format!("foreign data `{name}` cannot be a reference"),
                diagnostics,
            );
        }
        Type::Named(key, arguments) => {
            let Some(entry) = records.get(key).filter(|_| arguments.is_empty()) else {
                push_abi(
                    module,
                    span,
                    format!(
                        "foreign data `{name}` must be a plain record, not `{}`",
                        type_name(ty)
                    ),
                    diagnostics,
                );
                return;
            };
            if let Some(code) = record_crossing_code(entry, records) {
                push_record(
                    module,
                    span,
                    code,
                    format!("foreign data record `{name}` cannot cross the C ABI"),
                    diagnostics,
                );
            }
        }
        Type::DynamicTrait { .. } => push_abi(
            module,
            span,
            format!("foreign data `{name}` cannot be a `dyn` trait type"),
            diagnostics,
        ),
        Type::Tuple(_) => push_abi(
            module,
            span,
            format!("foreign data `{name}` cannot be a tuple"),
            diagnostics,
        ),
        Type::Function(..) | Type::Closure { .. } | Type::DynamicFunction { .. } => {
            push_abi(
                module,
                span,
                format!("foreign data `{name}` cannot be a function type"),
                diagnostics,
            );
        }
    }
}

/// The diagnostic code for a record that cannot cross the C ABI: `B0001`
/// when the `@repr(C)` guarantee is missing, `A0001` for field types with no
/// C mapping. Recurses through nested records; a record that holds itself
/// has no size, so no layout: `B0001`.
pub(super) fn record_crossing_code(
    entry: &RecordEntry,
    records: &BTreeMap<SymbolKey, RecordEntry>,
) -> Option<&'static str> {
    crossing_code(entry, records, &mut Vec::new())
}

fn crossing_code<'r>(
    entry: &'r RecordEntry,
    records: &'r BTreeMap<SymbolKey, RecordEntry>,
    visiting: &mut Vec<&'r SymbolKey>,
) -> Option<&'static str> {
    if !has_repr_c(&entry.attributes) {
        return Some("B0001");
    }
    for (_name, ty) in &entry.fields {
        match ty {
            Type::Bool
            | Type::Char
            | Type::Integer { .. }
            | Type::Isize
            | Type::Usize
            | Type::Float { .. } => {}
            Type::Str => return Some("A0001"),
            Type::Named(key, arguments) if arguments.is_empty() => {
                let Some((key, nested)) = records.get_key_value(key) else {
                    return Some("A0001");
                };
                if visiting.contains(&key) {
                    return Some("B0001");
                }
                visiting.push(key);
                let code = crossing_code(nested, records, visiting);
                visiting.pop();
                if code.is_some() {
                    return code;
                }
            }
            _ => return Some("A0001"),
        }
    }
    None
}

pub(super) fn has_repr_c(attributes: &[crate::ast::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.name == "repr"
            && attribute.arguments.iter().any(|argument| {
                matches!(
                    argument,
                    crate::ast::AttributeArgument::Identifier(name) if name.as_str() == "C"
                )
            })
    })
}

pub(super) fn check_export_function(
    module: &ResolvedModule,
    function: &ExternFunction,
    declared: &Type,
    records: &BTreeMap<SymbolKey, RecordEntry>,
    checked: &TypeCheckOutput,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let _ = records;
    let Some(source) = module.ast.declarations.iter().find_map(|declaration| {
        let DeclarationKind::Function(source) = &declaration.kind else {
            return None;
        };
        (source.name == function.name).then_some(source)
    }) else {
        diagnostics.push(Diagnostic::error(
            "R0005",
            format!(
                "`export` item `{}` requires a function of the same name in this module",
                function.name
            ),
            module.source.range(function.span),
        ));
        return;
    };
    let key = SymbolKey {
        module: module.module_path.clone(),
        name: source.name.clone(),
        kind: SymbolKind::Function,
    };
    let Some(source_ty) = checked.symbol_types.get(&key) else {
        return;
    };
    if crate::typecheck::crossing_base(source_ty, &checked.copy_types) != *declared {
        diagnostics.push(Diagnostic::error(
            "T0002",
            format!(
                "`export` item `{}` does not match the Struck signature of `{}`",
                function.name, source.name
            ),
            module.source.range(function.span),
        ));
    }
}

pub(super) fn check_export_data(
    module: &ResolvedModule,
    data: &ExternData,
    declared: &Type,
    checked: &TypeCheckOutput,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(binding) = module.ast.declarations.iter().find_map(|declaration| {
        let DeclarationKind::Binding(binding) = &declaration.kind else {
            return None;
        };
        (binding.name == data.name).then_some(binding)
    }) else {
        diagnostics.push(Diagnostic::error(
            "R0005",
            format!(
                "`export` item `{}` requires a module value of the same name",
                data.name
            ),
            module.source.range(data.span),
        ));
        return;
    };
    let key = SymbolKey {
        module: module.module_path.clone(),
        name: binding.name.clone(),
        kind: SymbolKind::Value,
    };
    let Some(source_ty) = checked.symbol_types.get(&key) else {
        return;
    };
    if crate::typecheck::crossing_base(source_ty, &checked.copy_types) != *declared {
        diagnostics.push(Diagnostic::error(
            "T0002",
            format!(
                "`export` item `{}` does not match the Struck type of `{}`",
                data.name, binding.name
            ),
            module.source.range(data.span),
        ));
    }
    if data.mutable && !binding.mutable {
        diagnostics.push(Diagnostic::error(
            "T0013",
            format!(
                "`export mut` item `{name}` requires a `mut` module value, and `{binding}` is immutable",
                name = data.name,
                binding = binding.name
            ),
            module.source.range(data.span),
        ));
    }
}

/// Resolves a type expression the way the type checker does: the path
/// reference gives the base symbol, each reference marker wraps it.
pub(super) fn resolve_type_expr(
    module: &ResolvedModule,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    aliases: &BTreeMap<NodeKey, Type>,
    expr: &TypeExpression,
) -> Type {
    // `(A, B)` names no symbol: its elements are its arguments.
    if expr.tuple {
        let elements = expr
            .arguments
            .iter()
            .map(|argument| resolve_type_expr(module, references, aliases, argument))
            .collect();
        return with_references(Type::Tuple(elements), expr);
    }
    // `dyn Fn(A) -> R` names no symbol either.
    if let Some(callable) = &expr.callable {
        let resolve = |argument| resolve_type_expr(module, references, aliases, argument);
        let function = Type::DynamicFunction {
            parameters: callable.parameters.iter().map(resolve).collect(),
            result: Box::new(resolve(&callable.result)),
            effects: callable.effects,
            capabilities: expr.capabilities,
        };
        return with_references(function, expr);
    }
    let Some(ReferenceTarget::Global(key)) = references.get(&module.key(expr.id)) else {
        return Type::Error;
    };
    // An alias is the type it names (01 §05.08).
    let base = if let Some(named) = aliases.get(&module.key(expr.id)) {
        named.clone()
    } else if key.module == ["builtin"] {
        primitive_type(&key.name).unwrap_or(Type::Error)
    } else {
        let arguments = expr
            .arguments
            .iter()
            .map(|argument| resolve_type_expr(module, references, aliases, argument))
            .collect();
        Type::Named(key.clone(), arguments)
    };
    with_references(base, expr)
}

/// `ty` behind each reference marker `expr` writes.
fn with_references(mut ty: Type, expr: &TypeExpression) -> Type {
    for reference in expr.references.iter().rev() {
        ty = Type::Reference {
            mutable: *reference == crate::ast::ReferenceKind::Mutable,
            target: Box::new(ty),
        };
    }
    ty
}
