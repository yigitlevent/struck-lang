use super::*;
use crate::ast::ParameterMode;
use bodies::{push_abi, push_record};
use rules::{
    check_data_type, check_export_data, check_export_function, record_crossing_code,
    resolve_type_expr,
};

pub(super) fn check_extern_declaration(
    module: &ResolvedModule,
    target: &crate::layout::Target,
    extern_decl: &crate::ast::ExternDeclaration,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    layout: &TypeTable,
    checked: &TypeCheckOutput,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let records = &layout.records;
    if !target.c_abis.contains(&extern_decl.abi.as_str()) {
        let range = module.source.range(extern_decl.span);
        let abis: Vec<String> = target
            .c_abis
            .iter()
            .map(|abi| format!("\"{abi}\""))
            .collect();
        diagnostics.push(Diagnostic::error(
            "A0002",
            format!(
                "only the {} ABI has a supported C mapping on this target; `\"{}\"` cannot be linked",
                abis.join(" or "),
                extern_decl.abi
            ),
            range,
        ));
        return;
    }

    for item in &extern_decl.items {
        match item {
            ExternItem::Function(function) => {
                check_link_name(
                    module,
                    function.link_name_span.unwrap_or(function.span),
                    function.link_name.as_deref(),
                    diagnostics,
                );
                check_function_item(module, function, references, layout, checked, diagnostics);
            }
            ExternItem::Data(data) => {
                check_link_name(
                    module,
                    data.link_name_span.unwrap_or(data.span),
                    data.link_name.as_deref(),
                    diagnostics,
                );
                check_data_item(module, data, references, records, checked, diagnostics);
            }
        }
    }
}

pub(super) fn check_link_name(
    module: &ResolvedModule,
    span: Span,
    link_name: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(link_name) = link_name else {
        return;
    };
    if !is_c_identifier(link_name) {
        diagnostics.push(Diagnostic::error(
            "A0001",
            format!("`@link_name(\"{link_name}\")` is not a valid C identifier"),
            module.source.range(span),
        ));
    }
}

pub(super) fn is_c_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let starts_ok = matches!(
        characters.next(),
        Some(first) if first.is_ascii_alphabetic() || first == '_'
    );
    starts_ok && characters.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub(super) fn check_function_item(
    module: &ResolvedModule,
    function: &ExternFunction,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    layout: &TypeTable,
    checked: &TypeCheckOutput,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let records = &layout.records;
    let mut parameter_types = Vec::with_capacity(function.parameters.len());
    let mut tables = false;
    for parameter in &function.parameters {
        let Some(ty_expr) = &parameter.ty else {
            diagnostics.push(Diagnostic::error(
                "T0001",
                format!(
                    "foreign function parameter `{}` of `{}` must declare its type",
                    parameter.name, function.name
                ),
                module.source.range(parameter.span),
            ));
            return;
        };
        // A `mut` parameter passes a pointer, a record read a pointer to a
        // constant, and a `move` parameter is refused (04 §12.05).
        // A nominal type crosses as its base (01 §05.07).
        let written = crate::typecheck::crossing_base(
            &resolve_type_expr(module, references, &checked.alias_expansions, ty_expr),
            &checked.copy_types,
        );
        // A `mut` parameter's type may be written `&mut Table<T>` already.
        let bare = match &written {
            Type::Reference { target, .. } => target.as_ref(),
            ty => ty,
        };
        if let Some((crossing, row)) = crate::typecheck::crossing_table(bare) {
            let written = bare.clone();
            if parameter.mode != ParameterMode::Move {
                tables = true;
                check_table_parameter(
                    module,
                    function,
                    parameter,
                    (crossing, row, &written),
                    layout,
                    diagnostics,
                );
                parameter_types.push(Type::Reference {
                    mutable: parameter.mode == ParameterMode::Mut,
                    target: Box::new(written),
                });
                continue;
            }
        }
        let ty = match (parameter.mode, written) {
            (ParameterMode::Move, _) => {
                diagnostics.push(Diagnostic::error(
                    "A0001",
                    format!(
                        "`move {}`: foreign code can't take ownership of a Struck value; pass it as a read or `mut` parameter",
                        parameter.name
                    ),
                    module.source.range(parameter.span),
                ));
                continue;
            }
            (ParameterMode::Mut, ty @ Type::Reference { .. }) => ty,
            (ParameterMode::Mut, ty) => Type::Reference {
                mutable: true,
                target: Box::new(ty),
            },
            // A raw pointer is itself the address (02 §06.06), and a
            // handle is a `u64` (04 §12.06).
            (ParameterMode::Read, ty)
                if crate::typecheck::crossing_raw_pointer(&ty).is_some()
                    || crate::typecheck::crossing_handle(&ty) =>
            {
                ty
            }
            (ParameterMode::Read, ty @ Type::Named(..)) => Type::Reference {
                mutable: false,
                target: Box::new(ty),
            },
            (ParameterMode::Read, ty) => ty,
        };
        let written = module
            .source
            .slice(parameter.span)
            .unwrap_or(&parameter.name);
        check_crossing_type(
            module,
            function.span,
            ("parameter", &format!("parameter `{written}`")),
            &ty,
            false,
            records,
            diagnostics,
        );
        parameter_types.push(ty);
    }
    let result = crate::typecheck::crossing_base(
        &resolve_type_expr(
            module,
            references,
            &checked.alias_expansions,
            &function.result,
        ),
        &checked.copy_types,
    );
    let written = module
        .source
        .slice(function.result.span)
        .map_or_else(|| type_name(&result), str::to_owned);
    check_crossing_type(
        module,
        function.span,
        ("result", &format!("result `{written}`")),
        &result,
        true,
        records,
        diagnostics,
    );

    // A table in an exported function is A0001 already.
    if function.direction == ExternDirection::Export && !tables {
        let declared = Type::Function(parameter_types, Box::new(result));
        check_export_function(module, function, &declared, records, checked, diagnostics);
    }
}

pub(super) fn check_data_item(
    module: &ResolvedModule,
    data: &ExternData,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    records: &BTreeMap<SymbolKey, RecordEntry>,
    checked: &TypeCheckOutput,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let ty = crate::typecheck::crossing_base(
        &resolve_type_expr(module, references, &checked.alias_expansions, &data.ty),
        &checked.copy_types,
    );
    check_data_type(module, &data.name, data.span, &ty, records, diagnostics);
    if data.direction == ExternDirection::Export {
        check_export_data(module, data, &ty, checked, diagnostics);
    }
}

/// One scalar/record/data type crossing the C boundary. `as_result` switches
/// on the str-result ban and permits `void`. `label` is `parameter` or
/// `result`, and `subject` names it as the program writes it
/// (`parameter `mut v: Vec2``), never with the `&` of its mode
/// (02 §06.01.06).
/// `str`, or a view of one.
fn is_text(ty: &Type) -> bool {
    match ty {
        Type::Str => true,
        Type::Reference { target, .. } => **target == Type::Str,
        _ => false,
    }
}

pub(super) fn check_crossing_type(
    module: &ResolvedModule,
    span: Span,
    (label, subject): (&str, &str),
    ty: &Type,
    as_result: bool,
    records: &BTreeMap<SymbolKey, RecordEntry>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match ty {
        Type::Error
        | Type::Variable(_)
        | Type::Parameter { .. }
        | Type::Projection { .. }
        | Type::Length(_) => {
            // Type checking already diagnosed this; avoid noise here.
        }
        Type::Unit if !as_result => {
            push_abi(
                module,
                span,
                format!("`{label}` type `()` cannot cross the C ABI by value"),
                diagnostics,
            );
        }
        Type::Unit => {} // void result
        // An `f16` crosses only as a field of a `@repr(C)` record (04 §12.05).
        Type::Float { bits: 16 } => {
            push_abi(
                module,
                span,
                format!(
                    "{subject} crosses the C ABI only as a field of a `@repr(C)` record"
                ),
                diagnostics,
            );
        }
        // A C function that doesn't return (`_Noreturn`).
        Type::Never if as_result => {}
        Type::Never => {
            push_abi(
                module,
                span,
                format!("`{label}` type `never` has no values to pass"),
                diagnostics,
            );
        }
        Type::Bool
        | Type::Char
        | Type::Integer { .. }
        | Type::Isize
        | Type::Usize
        | Type::Float { .. } => {}
        // `&str` crosses as a pointer plus a `usize` byte length, and no
        // foreign function returns either (04 §12.05).
        Type::Str | Type::Reference { .. }
            if as_result && is_text(ty) =>
        {
            push_abi(
                module,
                span,
                "a foreign function cannot return `str`",
                diagnostics,
            );
        }
        // A `str` parameter is typecheck's when bare (T0061).
        Type::Str => {}
        Type::Reference { target, .. } if **target == Type::Str => {}
        Type::Reference { target, .. } => match target.as_ref() {
            Type::Bool
            | Type::Char
            | Type::Integer { .. }
            | Type::Isize
            | Type::Usize
            | Type::Float { .. } => {}
            Type::Named(key, arguments) if arguments.is_empty() => {
                let Some(entry) = records.get(key) else {
                    push_abi(
                        module,
                        span,
                        format!("{subject} must be a `@repr(C)` record"),
                        diagnostics,
                    );
                    return;
                };
                if let Some(code) = record_crossing_code(entry, records) {
                    push_record(
                        module,
                        span,
                        code,
                        format!("{subject} requires a deterministic C layout"),
                        diagnostics,
                    );
                }
            }
            _ => push_abi(
                module,
                span,
                format!("{subject} cannot cross the C ABI"),
                diagnostics,
            ),
        },
        Type::Named(..) if crate::typecheck::crossing_handle(ty) => {}
        Type::Named(..) if crate::typecheck::crossing_table(ty).is_some() => push_abi(
            module,
            span,
            format!(
                "a foreign function can't give `{}`: C can't make a table or a row view (04 §12.06)",
                type_name(ty)
            ),
            diagnostics,
        ),
        Type::Named(..) if crate::typecheck::crossing_raw_pointer(ty).is_some() => {
            if let Some((_, target)) = crate::typecheck::crossing_raw_pointer(ty) {
                check_pointee(module, span, label, ty, target, records, diagnostics);
            }
        }
        Type::Named(..) => push_abi(
            module,
            span,
            format!(
                "{label} record `{}` must cross the C ABI by reference, not by value",
                type_name(ty)
            ),
            diagnostics,
        ),
        Type::DynamicTrait { .. } => push_abi(
            module,
            span,
            format!("`dyn` trait types cannot cross the C ABI in a {label}"),
            diagnostics,
        ),
        Type::Tuple(_) => push_abi(
            module,
            span,
            format!("tuple types cannot cross the C ABI in a {label}"),
            diagnostics,
        ),
        Type::Function(..) | Type::Closure { .. } | Type::DynamicFunction { .. } => {
            push_abi(
                module,
                span,
                format!("function types cannot cross the C ABI in a {label}"),
                diagnostics,
            );
        }
    }
}

/// What a raw pointer crossing to C points at: a scalar, or a `@repr(C)`
/// record (02 §06.06).
fn check_pointee(
    module: &ResolvedModule,
    span: Span,
    label: &str,
    ty: &Type,
    target: &Type,
    records: &BTreeMap<SymbolKey, RecordEntry>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match target {
        Type::Error | Type::Variable(_) | Type::Parameter { .. } | Type::Projection { .. } => {}
        Type::Bool
        | Type::Char
        | Type::Integer { .. }
        | Type::Isize
        | Type::Usize
        | Type::Float { .. } => {}
        Type::Named(key, arguments) if arguments.is_empty() && records.contains_key(key) => {
            if let Some(code) = records
                .get(key)
                .and_then(|entry| record_crossing_code(entry, records))
            {
                push_record(
                    module,
                    span,
                    code,
                    format!(
                        "{label} `{}` requires a deterministic C layout",
                        type_name(ty)
                    ),
                    diagnostics,
                );
            }
        }
        _ => push_abi(
            module,
            span,
            format!(
                "{label} `{}` points at `{}`, which has no C mapping",
                type_name(ty),
                type_name(target)
            ),
            diagnostics,
        ),
    }
}

/// A table or row view parameter (04 §12.06): read or `mut` in an
/// imported function, a row view read only, and at least one column that
/// crosses. Each column left out of the record gets a note (A0003).
fn check_table_parameter(
    module: &ResolvedModule,
    function: &ExternFunction,
    parameter: &crate::ast::Parameter,
    (crossing, row, written): (crate::typecheck::TableCrossing, &Type, &Type),
    layout: &TypeTable,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let span = parameter.span;
    if function.direction == ExternDirection::Export {
        push_abi(
            module,
            span,
            format!(
                "exported `{}` can't take `{}`: C can't make a table or a row view (04 §12.06)",
                function.name,
                type_name(written)
            ),
            diagnostics,
        );
        return;
    }
    if crossing != crate::typecheck::TableCrossing::Table && parameter.mode == ParameterMode::Mut {
        push_abi(
            module,
            span,
            format!(
                "`mut {}`: a row view crosses as a read parameter; a `RowMut` already lets C write the row",
                parameter.name
            ),
            diagnostics,
        );
        return;
    }
    let table = match crate::layout::c_table(row, layout) {
        Ok(table) => table,
        Err(error) => {
            push_abi(
                module,
                span,
                format!(
                    "`{}` has no C mapping: {}",
                    type_name(written),
                    error.reason
                ),
                diagnostics,
            );
            return;
        }
    };
    let columns = table.columns();
    if columns.iter().all(|column| column.c_type.is_none()) {
        push_abi(
            module,
            span,
            format!(
                "`{}` has no column C can read: each is a type with no C mapping",
                type_name(written)
            ),
            diagnostics,
        );
        return;
    }
    for column in columns.iter().filter(|column| column.c_type.is_none()) {
        let mut note = Diagnostic::error(
            "A0003",
            format!(
                "column `{}` of `{}` has no C mapping, so `{}` leaves it out",
                column.name,
                type_name(row),
                table.name()
            ),
            module.source.range(span),
        );
        note.severity = crate::diagnostic::Severity::Note;
        diagnostics.push(note);
    }
}
