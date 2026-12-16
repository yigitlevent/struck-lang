use super::*;
use crate::diagnostic::{RepairCertainty, TextEdit};
use crate::sai::helpers::{
    canonical, internal_error, module_exists, output_options, output_page, project_error,
    session_root, validate_project_root, value_without_options,
};

pub(crate) fn decode_params<T: for<'de> Deserialize<'de>>(
    params: Value,
) -> Result<T, SaiCallError> {
    serde_json::from_value(params).map_err(|error| SaiCallError::InvalidParams(error.to_string()))
}

pub(crate) fn decode_result<T: for<'de> Deserialize<'de>>(
    result: Value,
) -> Result<T, SaiCallError> {
    serde_json::from_value(result).map_err(|error| SaiCallError::Internal(error.to_string()))
}

pub(crate) fn initialize(params: InitializeParams) -> Result<InitializeResult, SaiCallError> {
    // The highest version both sides support, whatever the client's order.
    let Some(schema_version) = SUPPORTED_SCHEMA_VERSIONS.iter().find(|version| {
        params
            .supported_schema_versions
            .iter()
            .any(|client| client == *version)
    }) else {
        return Err(SaiCallError::Operation(SaiError::new(
            "sai.unsupported_version",
            json!({
                "supported_schema_versions": SUPPORTED_SCHEMA_VERSIONS
            }),
        )));
    };
    decode_result(json!({
        "schema_version": schema_version,
        "compiler_version": crate::VERSION,
        "methods": METHODS,
        "limits": {
            "default_output_budget": OutputBudget::DEFAULT,
            "maximum_output_budget": OutputBudget::MAXIMUM
        },
        "meta": { "truncated": false, "continuation": Value::Null }
    }))
}

/// The canonical JSON form of a request's parameters, which continuation
/// fingerprints are computed from.
fn request_value(params: &impl Serialize) -> Result<Value, SaiCallError> {
    serde_json::to_value(params).map_err(internal_error)
}

pub(crate) fn symbol_resolve(
    session: &Session,
    params: SymbolResolveParams,
) -> Result<SymbolResolveResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let (checked, snapshot) = session.load(params.expected_snapshot.as_deref())?;
    if !module_exists(&checked.model, &params.module) {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "module.not_found",
            "module",
            params.module,
        )));
    }
    let mut candidates = checked
        .model
        .symbols
        .iter()
        .filter(|info| info.symbol.module == params.module && info.symbol.name == params.name)
        .map(|info| info.symbol.clone())
        .collect::<Vec<_>>();
    candidates.sort_by(|left, right| {
        (&left.module, &left.name, left.kind).cmp(&(&right.module, &right.name, right.kind))
    });
    match candidates.as_slice() {
        [] => Err(SaiCallError::Operation(SaiError::new(
            "symbol.not_found",
            json!({ "module": params.module, "name": params.name }),
        ))),
        [symbol] => {
            let declaration = checked
                .model
                .symbols
                .iter()
                .find(|info| info.symbol == *symbol)
                .and_then(|info| info.declaration.clone());
            output_options(
                "symbol.resolve",
                original_params,
                &session.query(params.output_budget, params.continuation, Some(&snapshot)),
                json!({ "symbol": symbol, "declaration": declaration }),
            )
        }
        _ => Err(SaiCallError::Operation(SaiError::new(
            "symbol.ambiguous",
            json!({ "module": params.module, "name": params.name, "candidates": candidates }),
        ))),
    }
}

/// A signature as the negotiated schema states it: modes and the
/// parameters a result views arrive in 1.20.0.
fn signature_at(
    session: &Session,
    signature: Option<crate::semantic::Signature>,
) -> Option<crate::semantic::Signature> {
    let mut signature = signature?;
    if !session.at_least("1.20.0") {
        signature.views.clear();
        for parameter in &mut signature.parameters {
            parameter.mode = None;
        }
    }
    Some(signature)
}

pub(crate) fn symbol_inspect(
    session: &Session,
    params: SymbolInspectParams,
) -> Result<SymbolInspectResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let (checked, snapshot) = session.load(params.expected_snapshot.as_deref())?;
    if !module_exists(&checked.model, &params.symbol.module) {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "module.not_found",
            "module",
            params.symbol.module,
        )));
    }
    let Some(info) = checked
        .model
        .symbols
        .iter()
        .find(|info| info.symbol == params.symbol)
    else {
        return Err(SaiCallError::Operation(SaiError::new(
            "symbol.not_found",
            json!({ "module": params.symbol.module, "name": params.symbol.name }),
        )));
    };
    let closures = info
        .declaration
        .as_ref()
        .map(|declaration| {
            let table = layout::type_table(&checked.resolved, &checked.analysis.types);
            crate::semantic::closure_facts(
                &checked.analysis.types,
                &table,
                &checked.analysis.closure_effects,
                declaration,
            )
        })
        .unwrap_or_default();
    let mut result = json!({
        "symbol": info.symbol,
        "type": info.type_expr,
        "signature": signature_at(session, info.signature.clone()),
        "ownership": info.ownership,
        "effects": info.effects,
        "constraints": info.constraints,
        "declaration": info.declaration
    });
    // From 1.46.0 a computed set gives the cause of each effect.
    if !session.at_least("1.46.0") {
        if let Some(effects) = result["effects"].as_object_mut() {
            effects.remove("causes");
        }
    }
    // From 1.45.0 a method lists the fields of `this` it uses.
    if !session.at_least("1.45.0") {
        if let Some(ownership) = result["ownership"].as_object_mut() {
            ownership.remove("receiver_fields");
        }
    }
    // From 1.44.0 a parameter says when it runs on another thread.
    if !session.at_least("1.44.0") {
        for parameter in result["ownership"]["parameters"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if let Some(parameter) = parameter.as_object_mut() {
                parameter.remove("on_a_thread");
            }
        }
    }
    if !closures.is_empty() {
        result["closures"] = json!(closures);
        // From 1.43.0 an environment field's type is a `TypeExpr` too.
        if session.at_least("1.43.0") {
            for (shown, closure) in result["closures"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .zip(&closures)
            {
                if let Some(environment) = &closure.environment {
                    let fields = &mut shown["environment"]["fields"];
                    let types = environment
                        .fields
                        .iter()
                        .map(|field| field.field_type.as_ref());
                    write_field_types(fields, types, &checked);
                }
            }
        }
    }
    if info.effects.status == crate::semantic::EffectStatus::Known && session.at_least("1.21.0") {
        result["effects_declared"] = json!(!info.effects_computed);
    }
    if let Some(inherited_from) = info
        .inherited_from
        .as_ref()
        .filter(|_| session.at_least("1.9.0"))
    {
        result["inherited_from"] = json!(inherited_from);
    }
    if let Some(signature_from) = info
        .signature_from
        .as_ref()
        .filter(|_| session.at_least("1.22.0"))
    {
        result["signature_from"] = json!(signature_from);
    }
    let method_calls = info
        .declaration
        .as_ref()
        .map(|declaration| crate::semantic::method_call_facts(&checked.analysis.types, declaration))
        .unwrap_or_default();
    if !method_calls.is_empty() {
        result["method_calls"] = json!(method_calls);
    }
    let allocations = info
        .declaration
        .as_ref()
        .map(|declaration| crate::semantic::allocation_facts(&checked.analysis.types, declaration))
        .unwrap_or_default();
    if !allocations.is_empty() {
        result["allocations"] = json!(allocations);
    }
    let assets = info
        .declaration
        .as_ref()
        .filter(|_| session.at_least("1.41.0"))
        .map(|declaration| {
            crate::semantic::asset_facts(
                &checked.analysis.types,
                checked.resolved.manifest.as_ref(),
                &checked.project.root,
                declaration,
            )
        })
        .unwrap_or_default();
    if !assets.is_empty() {
        result["assets"] = json!(assets);
    }
    let pipelines = info
        .declaration
        .as_ref()
        .map(|declaration| {
            crate::semantic::pipeline_facts(&checked.analysis.pipelines, declaration)
        })
        .unwrap_or_default();
    if !pipelines.is_empty() {
        result["pipelines"] = json!(pipelines);
    }
    if let Some(declaration) = &info.declaration {
        for (field, site) in [
            ("spawns", crate::project::ThreadSite::Spawn),
            ("locks", crate::project::ThreadSite::Lock),
        ] {
            let sites = crate::semantic::thread_site_facts(
                &checked.analysis.thread_sites,
                declaration,
                site,
            );
            if !sites.is_empty() {
                result[field] = json!(sites);
            }
        }
        let loops =
            crate::semantic::parallel_loop_facts(&checked.analysis.parallel_loops, declaration);
        if !loops.is_empty() {
            result["parallel_loops"] = json!(loops);
        }
    }
    // The index-disjointness prototype: a fact for each
    // O0004 between two index projections; it never removes the O0004.
    if session.at_least("1.7.0") {
        let disjointness = info
            .declaration
            .as_ref()
            .map(|declaration| crate::disjoint::index_disjointness(&checked, declaration))
            .unwrap_or_default();
        if !disjointness.is_empty() {
            result["index_disjointness"] = json!(disjointness);
        }
    }
    if params.examples {
        let usage = super::usage::usages(&checked, &[info]).remove(0);
        result["usage"] = json!(usage);
    }
    output_options(
        "symbol.inspect",
        original_params,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        result,
    )
}

pub(crate) fn type_inspect(
    session: &Session,
    params: TypeInspectParams,
) -> Result<TypeInspectResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let (checked, snapshot) = session.load(params.expected_snapshot.as_deref())?;
    if !module_exists(&checked.model, &params.r#type.module) {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "module.not_found",
            "module",
            params.r#type.module,
        )));
    }
    let Some(info) = checked
        .model
        .types
        .iter()
        .find(|info| info.r#type == params.r#type)
    else {
        return Err(SaiCallError::Operation(SaiError::new(
            "type.not_found",
            json!({ "type": params.r#type }),
        )));
    };
    // An alias is a type from 1.42.0 (01 §05.08).
    if !session.at_least("1.42.0") && info.kind == crate::semantic::TypeDefinitionKind::Alias {
        return Err(SaiCallError::Operation(SaiError::new(
            "type.not_found",
            json!({ "type": params.r#type }),
        )));
    }
    let mut info = info.clone();
    if !session.at_least("1.24.0") {
        info.derived_traits.clear();
    }
    if !session.at_least("1.25.0") {
        if let Some(table) = info.table.as_mut() {
            table.sorted.clear();
        }
    }
    if !session.at_least("1.28.0") && info.kind == crate::semantic::TypeDefinitionKind::Nominal {
        info.kind = crate::semantic::TypeDefinitionKind::Record;
        info.base = None;
    }
    output_options(
        "type.inspect",
        original_params,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        serde_json::to_value(&info).map_err(internal_error)?,
    )
}

pub(crate) fn layout_inspect(
    session: &Session,
    params: LayoutInspectParams,
) -> Result<LayoutInspectResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let (checked, snapshot) = session.load(params.expected_snapshot.as_deref())?;
    if !module_exists(&checked.model, &params.r#type.module) {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "module.not_found",
            "module",
            params.r#type.module,
        )));
    }
    let Some(target) = layout::target(&params.target) else {
        return Err(SaiCallError::Operation(SaiError::new(
            "abi.target",
            json!({
                "target": params.target,
                "supported_targets": layout::supported_triples(),
                "type": params.r#type,
            }),
        )));
    };
    let not_found = || {
        SaiCallError::Operation(SaiError::new(
            "type.not_found",
            json!({ "type": params.r#type }),
        ))
    };
    // `name` is any type text: `Point`, `Pair<i32, f64>`, `(u8, i64)`,
    // `Option<&i32>`.
    let ty = if params.r#type.module == "builtin" {
        layout::primitive_type(&params.r#type.name).ok_or_else(not_found)?
    } else {
        let expression =
            crate::parser::parse_type_text(&params.r#type.name).ok_or_else(not_found)?;
        match type_of_text(&checked, &params.r#type.module, &expression) {
            Ok(ty) => ty,
            Err(TextType::NotFound) => return Err(not_found()),
            Err(TextType::Unresolved(reason)) => {
                return Err(SaiCallError::Operation(SaiError::new(
                    "type.unresolved",
                    json!({ "type": params.r#type, "reason": reason }),
                )));
            }
        }
    };
    let table = layout::TypeTable {
        target,
        ..layout::type_table(&checked.resolved, &checked.analysis.types)
    };
    let facts = match layout::type_layout(&ty, &table) {
        Ok(facts) => facts,
        Err(error) => {
            return Err(SaiCallError::Operation(SaiError::new(
                if error.code == "B0002" {
                    "layout.invalid_alignment"
                } else {
                    "layout.unsupported_type"
                },
                json!({
                    "code": error.code,
                    "type": params.r#type,
                    "target": params.target,
                    "reason": error.reason,
                }),
            )));
        }
    };
    let mut fields = json!(facts.fields);
    // From 1.5.0 a field's type is a `TypeExpr`, not a type name.
    if session.at_least("1.5.0") {
        let types = facts.fields.iter().map(|field| field.field_type.as_ref());
        write_field_types(&mut fields, types, &checked);
    }
    let mut result = json!({
        // An instantiation is named with its arguments: `Pair<i32, f64>`.
        "type": { "module": params.r#type.module, "name": layout::type_name(&ty) },
        "target": params.target,
        "representation": facts.representation,
        "size": facts.size,
        "alignment": facts.alignment,
        "fields": fields,
        "padding": facts.padding,
    });
    if session.at_least("1.6.0") {
        if let Some(union) = &facts.union {
            result["union"] = json!(union);
        }
        // A table of a union's facts are new in 1.11.0.
        if let Some(table) = facts
            .table
            .as_ref()
            .filter(|table| table.variants.is_empty() || session.at_least("1.11.0"))
        {
            result["table"] = json!(table);
        }
    }
    // What C sees of a table (04 §12.06).
    if let Some((crate::typecheck::TableCrossing::Table, row)) =
        crate::typecheck::crossing_table(&ty).filter(|_| session.at_least("1.23.0"))
    {
        if let Ok(c_table) = layout::c_table(row, &table) {
            result["c_declaration"] = json!(c_table.declaration());
        }
    }
    output_options(
        "layout.inspect",
        original_params,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        result,
    )
}

pub(crate) enum TextType {
    NotFound,
    Unresolved(String),
}

/// The type `expression` names, its names looked up first in `module` and
/// then anywhere (types are global within a package), its omitted
/// trailing type arguments filled with their defaults.
pub(crate) fn type_of_text(
    checked: &crate::driver::CheckedProject,
    module: &str,
    expression: &crate::ast::TypeExpression,
) -> Result<crate::typecheck::Type, TextType> {
    use crate::typecheck::Type;
    let unresolved = |reason: &str| Err(TextType::Unresolved(reason.to_owned()));
    if expression.callable.is_some() || expression.dynamic {
        return unresolved("a `dyn` type has no size of its own");
    }
    let mut ty = if expression.tuple {
        Type::Tuple(
            expression
                .arguments
                .iter()
                .map(|element| type_of_text(checked, module, element))
                .collect::<Result<_, _>>()?,
        )
    } else if let Some(length) = expression.constant {
        Type::Length(length)
    } else {
        let [name] = expression.path.as_slice() else {
            return Err(TextType::NotFound);
        };
        match layout::primitive_type(name) {
            Some(primitive) if expression.arguments.is_empty() => primitive,
            Some(_) => return unresolved("a primitive type takes no type arguments"),
            None => {
                let declaration = checked
                    .resolved
                    .modules
                    .iter()
                    .filter(|candidate| candidate.module_path.join(":") == module)
                    .chain(checked.resolved.modules.iter())
                    .find_map(|candidate| {
                        candidate
                            .ast
                            .declarations
                            .iter()
                            .find_map(|declaration| match &declaration.kind {
                                crate::ast::DeclarationKind::Type(decl) if decl.name == *name => {
                                    Some((candidate, decl))
                                }
                                _ => None,
                            })
                    });
                let Some((declaring, decl)) = declaration else {
                    return Err(TextType::NotFound);
                };
                let mut arguments: Vec<Type> = expression
                    .arguments
                    .iter()
                    .map(|argument| type_of_text(checked, module, argument))
                    .collect::<Result<_, _>>()?;
                // A bare generic name stays without arguments: layout
                // reports that it needs them.
                if !arguments.is_empty() {
                    for parameter in decl.type_parameters.iter().skip(arguments.len()) {
                        let Some(default) = &parameter.default else {
                            return unresolved(&format!(
                                "`{name}` takes {} type arguments",
                                decl.type_parameters.len()
                            ));
                        };
                        arguments.push(type_of_text(
                            checked,
                            &declaring.module_path.join(":"),
                            default,
                        )?);
                    }
                }
                Type::Named(
                    SymbolKey {
                        module: declaring.module_path.clone(),
                        name: name.clone(),
                        kind: SymbolKind::Type,
                    },
                    arguments,
                )
            }
        }
    };
    for reference in &expression.references {
        ty = Type::Reference {
            mutable: *reference == crate::ast::ReferenceKind::Mutable,
            target: Box::new(ty),
        };
    }
    Ok(ty)
}

pub(crate) fn code_check(
    session: &Session,
    params: CodeCheckParams,
) -> Result<CodeCheckResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let project_root = session.root();
    check_requested_root(project_root, params.project_root.as_deref())?;
    validate_project_root(project_root).map_err(SaiCallError::Operation)?;
    let mut project = load_project(project_root)
        .map_err(project_error)
        .map_err(SaiCallError::Operation)?;
    if let Some(overlays) = params.sources {
        apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) = session.check(project, params.expected_snapshot.as_deref())?;
    // A base forgotten between two pages changes every page, so whether it
    // was remembered is part of the request a continuation must repeat.
    let base = params
        .since_snapshot
        .as_deref()
        .map(|since| session.diagnostics_at(since));
    let mut original_params = original_params.clone();
    if let Some(base) = &base {
        original_params["since_remembered"] = json!(base.is_some());
    }
    let original_params = &original_params;
    let mut checked_files = checked
        .project
        .modules
        .iter()
        .map(|module| module.source_path.clone())
        .chain(
            checked
                .project
                .manifest
                .as_ref()
                .map(|file| file.path().to_owned()),
        )
        .collect::<Vec<_>>();
    checked_files.sort();
    // Every page of a result reads the same JSON: encoding the safety facts
    // for each page made following the continuations quadratic in them.
    let key = format!("{snapshot}\n{}", value_without_options(original_params));
    let data = session.page_source(key, || {
        let mut result = json!({
            "diagnostics": checked.model.diagnostics,
            "safety_facts": checked.model.safety_facts,
            "extern_items": checked.model.extern_items,
            "checked_files": checked_files
        });
        if checked.tests_left > 0 {
            result["tests_left"] = json!(checked.tests_left);
        }
        if let Some(base) = base {
            let (new, fixed) = changed_since(base.unwrap_or_default(), &checked.model.diagnostics);
            result["diagnostics"] = json!(new);
            result["fixed"] = json!(fixed);
        }
        result
    });
    output_page(
        "code.check",
        original_params,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        &data,
    )
}

/// The diagnostics of `now` that `then` doesn't have, and those of `then`
/// that `now` doesn't. A diagnostic is the same when its code, message and
/// file are, so one that an edit above it moved is not new.
fn changed_since(then: Vec<Diagnostic>, now: &[Diagnostic]) -> (Vec<Diagnostic>, Vec<Diagnostic>) {
    let same = |left: &Diagnostic, right: &Diagnostic| {
        left.code == right.code
            && left.message == right.message
            && left.primary.path == right.primary.path
    };
    let mut gone = then;
    let mut new = Vec::new();
    for diagnostic in now {
        match gone.iter().position(|old| same(old, diagnostic)) {
            Some(index) => {
                gone.remove(index);
            }
            None => new.push(diagnostic.clone()),
        }
    }
    (new, gone)
}

/// A request's `project_root`, when given, must name the session root.
pub(crate) fn check_requested_root(
    project_root: &Path,
    requested: Option<&str>,
) -> Result<(), SaiCallError> {
    let Some(requested) = requested else {
        return Ok(());
    };
    let requested = session_root(requested)?;
    if requested != canonical(project_root) {
        return Err(SaiCallError::Operation(SaiError::new(
            "project.root_mismatch",
            json!({
                "session_root": project_root.to_string_lossy(),
                "requested": requested.to_string_lossy()
            }),
        )));
    }
    Ok(())
}

/// Applies the one proven repair of each current diagnostic and writes the
/// changed files. A diagnostic with several proven repairs is a choice, and
/// one whose edits overlap an earlier diagnostic's would apply against text
/// that has changed, so both are left for the next check.
pub(crate) fn code_fix(
    session: &Session,
    params: CodeFixParams,
) -> Result<CodeFixResult, SaiCallError> {
    let project_root = session.root();
    check_requested_root(project_root, params.project_root.as_deref())?;
    let (checked, snapshot) = session.load(params.expected_snapshot.as_deref())?;
    let texts = checked
        .project
        .modules
        .iter()
        .map(|module| (module.source_path.as_str(), module.source.text()))
        .collect::<BTreeMap<_, _>>();
    let mut edits: Vec<TextEdit> = Vec::new();
    let mut fixed = Vec::new();
    let mut changed = BTreeMap::<&str, String>::new();
    for diagnostic in &checked.model.diagnostics {
        let [repair] = diagnostic
            .repairs
            .iter()
            .filter(|repair| repair.certainty == RepairCertainty::Proven)
            .collect::<Vec<_>>()[..]
        else {
            continue;
        };
        let fits = |edit: &TextEdit| {
            texts.get(edit.range.path.as_str()).is_some_and(|text| {
                text.get(edit.range.start_byte as usize..edit.range.end_byte as usize)
                    .is_some()
            })
        };
        let clashes = |edit: &TextEdit| {
            edits
                .iter()
                .any(|taken| taken != edit && overlaps(taken, edit))
        };
        // Edits of one repair must not clash with each other either.
        let own_clash = repair.edits.iter().enumerate().any(|(index, edit)| {
            repair.edits[..index]
                .iter()
                .any(|earlier| earlier != edit && overlaps(earlier, edit))
        });
        if repair.edits.is_empty()
            || own_clash
            || !repair.edits.iter().all(|edit| fits(edit) && !clashes(edit))
        {
            continue;
        }
        for edit in &repair.edits {
            if !edits.contains(edit) {
                edits.push(edit.clone());
            }
        }
        fixed.push(diagnostic.clone());
    }
    edits.sort_by(|left, right| {
        (&left.range.path, left.range.start_byte).cmp(&(&right.range.path, right.range.start_byte))
    });
    for edit in edits.iter().rev() {
        let text = changed
            .entry(edit.range.path.as_str())
            .or_insert_with(|| texts[edit.range.path.as_str()].to_owned());
        text.replace_range(
            edit.range.start_byte as usize..edit.range.end_byte as usize,
            &edit.replacement,
        );
    }
    for (path, text) in &changed {
        fs::write(project_root.join(path), text).map_err(|_| {
            SaiCallError::Operation(SaiError::new(
                "io.failure",
                json!({ "operation": "write source", "path": path }),
            ))
        })?;
    }
    let (after, snapshot) = if changed.is_empty() {
        (checked, snapshot)
    } else {
        session.load(None)?
    };
    // The result describes the project after the fix.
    Ok(CodeFixResult {
        edits,
        fixed,
        diagnostics: after.model.diagnostics.clone(),
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
        snapshot,
    })
}

/// Whether two edits of one file overlap or insert at the same point, so
/// applying both would depend on their order.
fn overlaps(left: &TextEdit, right: &TextEdit) -> bool {
    left.range.path == right.range.path
        && (left.range.start_byte == right.range.start_byte
            || (left.range.start_byte < right.range.end_byte
                && right.range.start_byte < left.range.end_byte))
}

pub(crate) fn code_explain(
    session: &Session,
    params: ExplainParams,
) -> Result<CodeExplainResult, SaiCallError> {
    let original_params = &request_value(&params)?;
    let snapshot = session.current(params.expected_snapshot.as_deref())?;
    if let Some(context) = &params.context {
        normalize_source_path(&context.range.path).map_err(|error| {
            SaiCallError::InvalidParams(format!("invalid context source path: {error}"))
        })?;
        let source =
            SourceFile::new(context.range.path.clone(), context.source.clone()).map_err(|_| {
                SaiCallError::InvalidParams("context source exceeds the source range limit".into())
            })?;
        if source
            .slice(
                crate::source::Span::new(context.range.start_byte, context.range.end_byte)
                    .ok_or_else(|| {
                        SaiCallError::InvalidParams("context range has reversed offsets".into())
                    })?,
            )
            .is_none()
        {
            return Err(SaiCallError::InvalidParams(
                "context range is outside the supplied source".to_owned(),
            ));
        }
    }
    let explanation = explain_diagnostic_code(&params.diagnostic_code).ok_or_else(|| {
        SaiCallError::Operation(SaiError::new(
            "diagnostic.not_found",
            json!({ "diagnostic_code": params.diagnostic_code }),
        ))
    })?;
    output_options(
        "code.explain",
        original_params,
        &session.query(
            params.output_budget,
            params.continuation,
            snapshot.as_deref(),
        ),
        serde_json::to_value(explanation).map_err(internal_error)?,
    )
}

/// Replaces the project's files with the overlays' text, as `code.check`
/// and `symbol.at` take it. An overlay at a prelude path replaces that
/// prelude file.
pub(crate) fn apply_overlays(
    project: &mut crate::project::Project,
    overlays: Vec<SourceOverlay>,
) -> Result<(), SaiCallError> {
    let mut seen = BTreeSet::new();
    let mut replacements = BTreeMap::new();
    for overlay in overlays {
        // The prelude's own text, at its virtual path (05 §14.01).
        let prelude = match overlay.path.as_str() {
            crate::project::PRELUDE_PATH => Some(&mut project.prelude.schema),
            crate::project::PRELUDE_CODE_PATH => Some(&mut project.prelude.code),
            _ => None,
        };
        if let Some(text) = prelude {
            if !seen.insert(overlay.path.clone()) {
                return Err(SaiCallError::InvalidParams(format!(
                    "duplicate overlay path `{}`",
                    overlay.path
                )));
            }
            *text = Some(overlay.source);
            continue;
        }
        // The module's kind and path follow from its location, exactly as
        // for a file loaded from disk.
        let module = ModuleSource::new(&overlay.path, overlay.source)
            .map_err(|error| SaiCallError::Operation(project_error(error)))?;
        if !seen.insert(module.source_path.clone()) {
            return Err(SaiCallError::InvalidParams(format!(
                "duplicate overlay path `{}`",
                module.source_path
            )));
        }
        replacements.insert(module.source_path.clone(), module);
    }
    project
        .modules
        .retain(|module| !replacements.contains_key(&module.source_path));
    project.modules.extend(replacements.into_values());
    project
        .modules
        .sort_by(|left, right| left.source_path.cmp(&right.source_path));
    Ok(())
}

/// Writes each layout field's type in `shown` as a `TypeExpr` (11.03.12
/// `LayoutField`); a type the model can't write keeps its name.
fn write_field_types<'t>(
    shown: &mut Value,
    types: impl Iterator<Item = Option<&'t crate::typecheck::Type>>,
    checked: &crate::driver::CheckedProject,
) {
    for (field, ty) in shown.as_array_mut().into_iter().flatten().zip(types) {
        let ty = ty.and_then(|ty| crate::semantic::type_expr(&checked.analysis.types, ty));
        if let Some(ty) = ty {
            field["type"] = json!(ty);
        }
    }
}
