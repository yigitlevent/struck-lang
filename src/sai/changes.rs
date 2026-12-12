//! `change.analyze`: what a change means, symbol by symbol, between a base
//! state of the project and the current one (05 §13.07).

use std::collections::{BTreeMap, BTreeSet};

use super::graph::{enclosing_declarations, innermost, project_sites, EdgeKind, GraphNode, Site};
use super::*;
use crate::diagnostic::Severity;
use crate::driver::CheckedProject;
use crate::safety::SafetyOperation;
use crate::semantic::{
    PassingMode, SemanticSymbolKind, SymbolInfo, TypeDefinitionKind, TypeExpr, TypeInfo,
};
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeAnalyzeParams {
    /// The state the current project is compared with; with none, only
    /// `symbols`' impact is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ChangeBase>,
    /// Symbols whose impact is wanted as if they changed, besides the
    /// changed ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<SymbolRef>>,
    /// Text that replaces the current project's files on disk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    /// The target whose layouts are compared; the default target when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the current project is in this
    /// state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

/// The base state: the project at `root` (the session's root when absent)
/// with `sources` in place of its files.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeBase {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Visibility,
    Signature,
    Ownership,
    Effects,
    Allocations,
    Definition,
    Fields,
    Variants,
    Traits,
    DerivedImpls,
    Layout,
}

/// One change of one symbol, `before` and `after` in the forms
/// `symbol.inspect`, `type.inspect` and `layout.inspect` give.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolChange {
    pub symbol: SymbolRef,
    pub change: ChangeKind,
    pub before: Value,
    pub after: Value,
    /// Whether code of another package that compiled against the base may
    /// break (05 §13.07 "Compatibility").
    pub breaking: bool,
    /// The rule of 05 §13.07's table that decides `breaking`.
    pub rule: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeAnalyzeResult {
    /// The base's errors: what they hide is not compared.
    pub base_diagnostics: Vec<Diagnostic>,
    /// The current project's errors.
    pub diagnostics: Vec<Diagnostic>,
    /// Whether no change breaks: every page gives the whole answer.
    pub api_compatible: bool,
    /// Sorted by module, name, symbol kind, then change kind.
    pub changes: Vec<SymbolChange>,
    /// What depends on each changed symbol and each of `symbols`, sorted
    /// by module, name and symbol kind.
    pub impact: Vec<SymbolImpact>,
    pub meta: ResultMeta,
}

/// What depends on one symbol, through the edges of `symbol.graph`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolImpact {
    pub symbol: SymbolRef,
    /// The places outside its declaration that name it, as
    /// `symbol.references` finds them.
    pub call_sites: Vec<SourceRange>,
    /// The symbols that depend on it, directly or through others.
    pub symbols: Vec<SymbolRef>,
    /// The tests that reach it.
    pub tests: Vec<TestRef>,
    /// The modules of `symbols` and `tests`.
    pub modules: Vec<String>,
    /// The exported symbols of `symbols` whose signature, fields or
    /// variants name it or a type of `symbols`.
    pub interfaces: Vec<SymbolRef>,
    /// Its instantiations, as written: `first<i32>`.
    pub instantiations: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestRef {
    pub module: String,
    pub name: String,
}

pub(crate) fn change_analyze(
    session: &Session,
    params: ChangeAnalyzeParams,
) -> Result<ChangeAnalyzeResult, SaiCallError> {
    let target_name = params
        .target
        .clone()
        .unwrap_or_else(|| crate::layout::default_target().triple.to_owned());
    let Some(target) = crate::layout::target(&target_name) else {
        return Err(SaiCallError::Operation(SaiError::new(
            "abi.target",
            json!({
                "target": target_name,
                "supported_targets": crate::layout::supported_triples(),
            }),
        )));
    };
    if params.base.is_none() && params.symbols.is_none() {
        return Err(SaiCallError::InvalidParams(
            "give `base`, `symbols` or both".to_owned(),
        ));
    }
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (current, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let mut wanted = wanted_symbols(&current, params.symbols.iter().flatten())?;
    let Some(base_params) = &params.base else {
        let impact = impacts(&current, None, &wanted);
        return page(
            session,
            &params,
            &snapshot,
            Vec::new(),
            &current,
            Vec::new(),
            impact,
        );
    };
    let base = load_base(session, base_params)?;
    let before = facts(&base, target);
    let after = facts(&current, target);
    let changes = compare(&before, &after);
    for change in &changes {
        wanted.insert(key(&change.symbol), change.symbol.clone());
    }
    let impact = impacts(&current, Some(&base), &wanted);
    page(
        session,
        &params,
        &snapshot,
        errors(&base),
        &current,
        changes,
        impact,
    )
}

/// `symbols`, each of which `current` must declare, by key.
pub(super) fn wanted_symbols<'s>(
    current: &CheckedProject,
    symbols: impl Iterator<Item = &'s SymbolRef>,
) -> Result<BTreeMap<Key, SymbolRef>, SaiCallError> {
    let mut wanted = BTreeMap::new();
    for symbol in symbols {
        if !declared(current, symbol) {
            return Err(SaiCallError::Operation(SaiError::new(
                "symbol.not_found",
                json!({ "module": symbol.module, "name": symbol.name }),
            )));
        }
        wanted.insert(key(symbol), symbol.clone());
    }
    Ok(wanted)
}

/// The base state, checked.
pub(super) fn load_base(
    session: &Session,
    base: &ChangeBase,
) -> Result<std::sync::Arc<CheckedProject>, SaiCallError> {
    let mut project = match &base.root {
        Some(root) => {
            let root = super::helpers::session_root(root)?;
            crate::project::load_project(&root)
                .map_err(super::helpers::project_error)
                .map_err(SaiCallError::Operation)?
        }
        None => session.load_project()?,
    };
    if let Some(overlays) = base.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    Ok(session.check_unrecorded(project, None)?.0)
}

/// The symbols of `current` that changed from `base` on the default target,
/// each once, sorted by key.
pub(super) fn changed_symbols(current: &CheckedProject, base: &CheckedProject) -> Vec<SymbolRef> {
    let target = crate::layout::default_target();
    let mut found: BTreeMap<Key, SymbolRef> = BTreeMap::new();
    for change in compare(&facts(base, target), &facts(current, target)) {
        if change.change != ChangeKind::Removed {
            found.insert(key(&change.symbol), change.symbol);
        }
    }
    found.into_values().collect()
}

/// The tests that reach each of `wanted` or a symbol that changed from
/// `base`, as `(module, name)`.
pub(super) fn reaching_tests(
    current: &CheckedProject,
    base: Option<&CheckedProject>,
    mut wanted: BTreeMap<Key, SymbolRef>,
) -> BTreeSet<(String, String)> {
    if let Some(base) = base {
        let target = crate::layout::default_target();
        for change in compare(&facts(base, target), &facts(current, target)) {
            wanted.insert(key(&change.symbol), change.symbol);
        }
    }
    impacts(current, base, &wanted)
        .into_iter()
        .flat_map(|impact| impact.tests)
        .map(|test| (test.module, test.name))
        .collect()
}

/// The result, paged.
fn page(
    session: &Session,
    params: &ChangeAnalyzeParams,
    snapshot: &str,
    base_diagnostics: Vec<Diagnostic>,
    current: &CheckedProject,
    changes: Vec<SymbolChange>,
    impact: Vec<SymbolImpact>,
) -> Result<ChangeAnalyzeResult, SaiCallError> {
    let original = serde_json::to_value(params).map_err(super::helpers::internal_error)?;
    let data = json!({
        "api_compatible": changes.iter().all(|change| !change.breaking),
        "base_diagnostics": base_diagnostics,
        "diagnostics": errors(current),
        "changes": changes,
        "impact": impact,
    });
    super::helpers::output_options(
        "change.analyze",
        &original,
        &session.query(
            params.output_budget.clone(),
            params.continuation.clone(),
            Some(snapshot),
        ),
        data,
    )
}

/// Whether `symbol` is declared in `checked`'s model.
fn declared(checked: &CheckedProject, symbol: &SymbolRef) -> bool {
    checked
        .model
        .symbols
        .iter()
        .any(|info| info.symbol == *symbol)
        || checked.model.types.iter().any(|info| {
            info.r#type.module == symbol.module
                && info.r#type.name == symbol.name
                && matches!(
                    symbol.kind,
                    SemanticSymbolKind::Type | SemanticSymbolKind::Trait
                )
        })
}

/// The impact of each of `wanted`: in the current project, or in the base
/// for a symbol the current project removed.
fn impacts(
    current: &CheckedProject,
    base: Option<&CheckedProject>,
    wanted: &BTreeMap<Key, SymbolRef>,
) -> Vec<SymbolImpact> {
    let current_sites = project_sites(current);
    let mut base_sites = None;
    let mut found = Vec::new();
    for symbol in wanted.values() {
        if declared(current, symbol) {
            found.push(impact(current, &current_sites, symbol));
        } else if let Some(base) = base {
            let sites = base_sites.get_or_insert_with(|| project_sites(base));
            found.push(impact(base, sites, symbol));
        }
    }
    found
}

fn impact(checked: &CheckedProject, sites: &[Site], symbol: &SymbolRef) -> SymbolImpact {
    let target = GraphNode::Symbol {
        symbol: symbol.clone(),
    };
    let target_key = target.key();
    let mut into: BTreeMap<String, Vec<&Site>> = BTreeMap::new();
    for site in sites {
        if !matches!(site.kind, EdgeKind::Import | EdgeKind::Instantiation) {
            into.entry(site.to.key()).or_default().push(site);
        }
    }
    let declares = |site: &Site| {
        site.kind == EdgeKind::Variant
            && matches!(&site.from, GraphNode::Symbol { symbol } if symbol.kind == SemanticSymbolKind::Type)
    };
    let mut call_sites: Vec<SourceRange> = into
        .get(&target_key)
        .into_iter()
        .flatten()
        .filter(|site| site.kind != EdgeKind::Field && !declares(site))
        .filter_map(|site| site.range.clone())
        .collect();
    call_sites
        .sort_by(|left, right| (&left.path, left.start_byte).cmp(&(&right.path, right.start_byte)));
    call_sites.dedup();
    // Every node with a path of edges into the symbol.
    let mut reached: BTreeMap<String, &GraphNode> = BTreeMap::new();
    let mut queue = vec![target_key.clone()];
    while let Some(node) = queue.pop() {
        for site in into.get(&node).into_iter().flatten() {
            let from = site.from.key();
            if from != target_key && !reached.contains_key(&from) {
                reached.insert(from.clone(), &site.from);
                queue.push(from);
            }
        }
    }
    let mut symbols = Vec::new();
    let mut tests = Vec::new();
    let mut modules = BTreeSet::new();
    for node in reached.values() {
        match node {
            GraphNode::Symbol { symbol } => symbols.push(symbol.clone()),
            GraphNode::Test { module, name } => tests.push(TestRef {
                module: module.clone(),
                name: name.clone(),
            }),
            _ => continue,
        }
        modules.insert(node.module().to_owned());
    }
    let mentioned: Vec<&SymbolRef> = std::iter::once(symbol)
        .chain(symbols.iter().filter(|symbol| {
            matches!(
                symbol.kind,
                SemanticSymbolKind::Type | SemanticSymbolKind::Trait
            )
        }))
        .collect();
    let interfaces = symbols
        .iter()
        .filter(|dependent| exported(checked, dependent))
        .filter(|dependent| names_any(&interface(checked, dependent), &mentioned))
        .cloned()
        .collect();
    let mut instantiations: Vec<String> = sites
        .iter()
        .filter(|site| site.kind == EdgeKind::Instantiation && site.from.key() == target_key)
        .filter_map(|site| match &site.to {
            GraphNode::Instantiation { written, .. } => Some(written.clone()),
            _ => None,
        })
        .collect();
    instantiations.sort();
    instantiations.dedup();
    SymbolImpact {
        symbol: symbol.clone(),
        call_sites,
        symbols,
        tests,
        modules: modules.into_iter().collect(),
        interfaces,
        instantiations,
    }
}

fn exported(checked: &CheckedProject, symbol: &SymbolRef) -> bool {
    checked
        .model
        .symbols
        .iter()
        .any(|info| info.symbol == *symbol && info.exported)
}

/// What a caller sees of `symbol`: its type and signature, and a type's
/// fields, variants, base and traits.
fn interface(checked: &CheckedProject, symbol: &SymbolRef) -> Value {
    let info = checked
        .model
        .symbols
        .iter()
        .find(|info| info.symbol == *symbol);
    let ty = checked
        .model
        .types
        .iter()
        .find(|info| info.r#type.module == symbol.module && info.r#type.name == symbol.name);
    json!([
        info.map(|info| (&info.type_expr, &info.signature)),
        ty.map(|ty| (&ty.fields, &ty.variants, &ty.base, &ty.traits)),
    ])
}

/// Whether `value` names one of `symbols` as a type.
fn names_any(value: &Value, symbols: &[&SymbolRef]) -> bool {
    match value {
        Value::Object(object) => {
            let named = |symbol: &&SymbolRef| {
                object.get("module").and_then(Value::as_str) == Some(symbol.module.as_str())
                    && object.get("name").and_then(Value::as_str) == Some(symbol.name.as_str())
            };
            symbols.iter().any(named) || object.values().any(|inner| names_any(inner, symbols))
        }
        Value::Array(items) => items.iter().any(|inner| names_any(inner, symbols)),
        _ => false,
    }
}

fn errors(checked: &CheckedProject) -> Vec<Diagnostic> {
    checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .cloned()
        .collect()
}

/// A symbol's key, in the order changes are sorted by.
pub(super) type Key = (String, String, u8);

fn key(symbol: &SymbolRef) -> Key {
    (
        symbol.module.clone(),
        symbol.name.clone(),
        symbol.kind as u8,
    )
}

/// What one state says of one symbol.
#[derive(Default)]
struct Facts<'c> {
    symbol: Option<&'c SymbolInfo>,
    ty: Option<&'c TypeInfo>,
    allocations: usize,
    layout: Option<Value>,
    /// The type's fields and variants in the order they are written, which
    /// derived `Ord` and `show` follow (01 §05.04.07).
    fields: Vec<crate::semantic::FieldInfo>,
    variants: Vec<crate::semantic::VariantInfo>,
    /// Part of the package's interface: an exported function or value, or
    /// a type, trait, variant or method outside the tests (06 §15.12).
    public: bool,
    /// For a trait's method, whether it has a default body.
    default_body: Option<bool>,
}

/// The facts of each project symbol of `checked`, the prelude's left out.
fn facts<'c>(
    checked: &'c CheckedProject,
    target: &'static crate::layout::Target,
) -> BTreeMap<Key, (SymbolRef, Facts<'c>)> {
    let model = &checked.model;
    let own: BTreeSet<&str> = model
        .modules
        .iter()
        .filter(|module| !module.source_path.starts_with('<'))
        .map(|module| module.module.as_str())
        .collect();
    let mut found: BTreeMap<Key, (SymbolRef, Facts)> = BTreeMap::new();
    for info in &model.symbols {
        if own.contains(info.symbol.module.as_str()) {
            found
                .entry(key(&info.symbol))
                .or_insert_with(|| (info.symbol.clone(), Facts::default()))
                .1
                .symbol = Some(info);
        }
    }
    let written = written_order(checked);
    let table = crate::layout::TypeTable {
        target,
        ..crate::layout::type_table(&checked.resolved, &checked.analysis.types)
    };
    for info in &model.types {
        if !own.contains(info.r#type.module.as_str()) {
            continue;
        }
        let symbol = SymbolRef {
            module: info.r#type.module.clone(),
            name: info.r#type.name.clone(),
            kind: match info.kind {
                TypeDefinitionKind::Trait => SemanticSymbolKind::Trait,
                _ => SemanticSymbolKind::Type,
            },
        };
        let entry = &mut found
            .entry(key(&symbol))
            .or_insert_with(|| (symbol.clone(), Facts::default()))
            .1;
        entry.ty = Some(info);
        entry.layout = layout(checked, &table, info);
        let (fields, variants) = written
            .get(&(info.r#type.module.clone(), info.r#type.name.clone()))
            .cloned()
            .unwrap_or_default();
        entry.fields = in_order(&info.fields, &fields, |field| &field.name);
        entry.variants = in_order(&info.variants, &variants, |variant| &variant.name);
    }
    // A trait's methods are no symbols of the model, so the trait's
    // declaration gives them.
    for (method, default) in trait_methods(checked) {
        if !own.contains(method.module.as_str()) {
            continue;
        }
        found
            .entry(key(&method))
            .or_insert_with(|| (method.clone(), Facts::default()))
            .1
            .default_body = Some(default);
    }
    for (symbol, facts) in found.values_mut() {
        facts.public = !symbol.module.starts_with("test:")
            && match symbol.kind {
                SemanticSymbolKind::Function | SemanticSymbolKind::Value => {
                    facts.symbol.is_some_and(|info| info.exported)
                }
                _ => true,
            };
    }
    for (symbol, count) in allocations(checked) {
        if let Some((_, facts)) = found.get_mut(&symbol) {
            facts.allocations = count;
        }
    }
    found
}

/// Each trait method, and whether it has a default body.
fn trait_methods(checked: &CheckedProject) -> Vec<(SymbolRef, bool)> {
    let mut found = Vec::new();
    for module in &checked.resolved.modules {
        for declaration in &module.ast.declarations {
            let crate::ast::DeclarationKind::Trait(declared) = &declaration.kind else {
                continue;
            };
            let owner = SymbolKey {
                module: module.module_path.clone(),
                name: declared.name.clone(),
                kind: crate::resolver::SymbolKind::Trait,
            };
            for method in &declared.methods {
                let member = owner.member(&method.name, crate::resolver::SymbolKind::Method);
                found.push((
                    SymbolRef {
                        module: member.module.join(":"),
                        name: member.name,
                        kind: SemanticSymbolKind::Method,
                    },
                    method.body.is_some(),
                ));
            }
        }
    }
    found
}

/// The names of each type's fields and variants, by module and name, in
/// the order its declaration writes them.
fn written_order(
    checked: &CheckedProject,
) -> BTreeMap<(String, String), (Vec<String>, Vec<String>)> {
    use crate::ast::{DeclarationKind, TypeDefinition};
    let mut found = BTreeMap::new();
    for module in &checked.resolved.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Type(declared) = &declaration.kind else {
                continue;
            };
            let names = |fields: &[crate::ast::FieldDeclaration]| {
                fields.iter().map(|field| field.name.clone()).collect()
            };
            let order = match &declared.definition {
                TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                    (names(fields), Vec::new())
                }
                TypeDefinition::Union(variants) => (
                    Vec::new(),
                    variants
                        .iter()
                        .map(|variant| variant.name.clone())
                        .collect(),
                ),
                TypeDefinition::Nominal(_) | TypeDefinition::Alias(_) => continue,
            };
            found.insert((module.module_path.join(":"), declared.name.clone()), order);
        }
    }
    found
}

/// `items` in the order of `names`; an item `names` lacks goes last.
fn in_order<T: Clone>(items: &[T], names: &[String], name: impl Fn(&T) -> &String) -> Vec<T> {
    let mut ordered = items.to_vec();
    ordered.sort_by_key(|item| {
        names
            .iter()
            .position(|written| written == name(item))
            .unwrap_or(names.len())
    });
    ordered
}

/// The layout of a type with no parameters, as `layout.inspect` gives it.
fn layout(
    checked: &CheckedProject,
    table: &crate::layout::TypeTable,
    info: &TypeInfo,
) -> Option<Value> {
    if !info.type_parameters.is_empty()
        || !matches!(
            info.kind,
            TypeDefinitionKind::Record | TypeDefinitionKind::Union | TypeDefinitionKind::Nominal
        )
    {
        return None;
    }
    let expression = crate::parser::parse_type_text(&info.r#type.name)?;
    let ty = super::handlers::type_of_text(checked, &info.r#type.module, &expression).ok()?;
    let facts = crate::layout::type_layout(&ty, table).ok()?;
    Some(json!({
        "representation": facts.representation,
        "size": facts.size,
        "alignment": facts.alignment,
        "fields": facts.fields,
        "padding": facts.padding,
    }))
}

/// How many allocation sites each function's body holds.
fn allocations(checked: &CheckedProject) -> BTreeMap<Key, usize> {
    let mut counts = BTreeMap::new();
    for module in &checked.resolved.modules {
        if module.source_path.starts_with('<') {
            continue;
        }
        let enclosing = enclosing_declarations(checked, module);
        for fact in &checked.model.safety_facts {
            if fact.operation != SafetyOperation::Allocate || fact.range.path != module.source_path
            {
                continue;
            }
            if let Some(GraphNode::Symbol { symbol }) =
                innermost(&enclosing, fact.range.start_byte as usize)
            {
                *counts.entry(key(symbol)).or_insert(0) += 1;
            }
        }
    }
    counts
}

fn compare(
    before: &BTreeMap<Key, (SymbolRef, Facts)>,
    after: &BTreeMap<Key, (SymbolRef, Facts)>,
) -> Vec<SymbolChange> {
    let mut changes = Vec::new();
    let keys: BTreeSet<&Key> = before.keys().chain(after.keys()).collect();
    for key in keys {
        let old_facts = before.get(key).map(|(_, facts)| facts);
        let new_facts = after.get(key).map(|(_, facts)| facts);
        let mut push = |symbol: &SymbolRef, change, old: Value, new: Value| {
            let (breaking, rule) = classify(symbol, change, old_facts, new_facts, &old, &new);
            changes.push(SymbolChange {
                symbol: symbol.clone(),
                change,
                before: old,
                after: new,
                breaking,
                rule: rule.to_owned(),
            })
        };
        match (before.get(key), after.get(key)) {
            (Some((symbol, old)), None) => {
                push(symbol, ChangeKind::Removed, presence(old), Value::Null)
            }
            (None, Some((symbol, new))) => {
                push(symbol, ChangeKind::Added, Value::Null, presence(new))
            }
            (Some((symbol, old)), Some((_, new))) => {
                for (change, old, new) in differences(old, new) {
                    push(symbol, change, old, new);
                }
            }
            (None, None) => {}
        }
    }
    changes
}

/// Whether a change breaks, and the rule of 05 §13.07 "Compatibility" that
/// says so.
fn classify(
    symbol: &SymbolRef,
    change: ChangeKind,
    old: Option<&Facts>,
    new: Option<&Facts>,
    before: &Value,
    after: &Value,
) -> (bool, &'static str) {
    if change == ChangeKind::Visibility {
        return match (before.as_bool(), after.as_bool()) {
            (Some(true), Some(false)) => (true, "export_removed"),
            (_, Some(true)) => (false, "export_added"),
            _ => (false, "private"),
        };
    }
    if !old.is_some_and(|facts| facts.public) && !new.is_some_and(|facts| facts.public) {
        return (false, "private");
    }
    let names = |value: &Value, list: &str| -> BTreeSet<String> {
        value[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item.as_str().or_else(|| item["name"].as_str()))
            .map(str::to_owned)
            .collect()
    };
    let items = |value: &Value| -> Vec<Value> { value.as_array().cloned().unwrap_or_default() };
    let item_names = |value: &Value| -> Vec<String> {
        items(value)
            .iter()
            .filter_map(|item| item.as_str().or_else(|| item["name"].as_str()))
            .map(str::to_owned)
            .collect()
    };
    match change {
        ChangeKind::Visibility => (false, "private"),
        ChangeKind::Added if new.and_then(|facts| facts.default_body) == Some(false) => {
            (true, "trait_method_added")
        }
        ChangeKind::Added if symbol.kind == SemanticSymbolKind::Variant => (true, "variant_added"),
        ChangeKind::Added => (false, "export_added"),
        ChangeKind::Removed => (true, "export_removed"),
        ChangeKind::Signature => {
            let key =
                |facts: Option<&Facts>| facts.and_then(|facts| facts.symbol).map(signature_key);
            let (old_key, new_key) = (key(old), key(new));
            let part = |key: &Option<Value>, part: &str| key.as_ref().map(|key| key[part].clone());
            if part(&old_key, "parameters") != part(&new_key, "parameters") {
                (true, "parameter_changed")
            } else if part(&old_key, "result") != part(&new_key, "result") {
                (true, "result_changed")
            } else {
                (true, "signature_changed")
            }
        }
        ChangeKind::Ownership => (true, "ownership_changed"),
        ChangeKind::Effects => {
            let added = !names(after, "names").is_subset(&names(before, "names"))
                || (after["status"] == "unknown" && before["status"] != "unknown");
            if added {
                (true, "effect_added")
            } else {
                (false, "effect_removed")
            }
        }
        ChangeKind::Allocations => (false, "body_changed"),
        ChangeKind::Definition => (true, "definition_changed"),
        ChangeKind::Fields => {
            let mut old_fields = items(before);
            let mut new_fields = items(after);
            let by_name =
                |left: &Value, right: &Value| left["name"].as_str().cmp(&right["name"].as_str());
            old_fields.sort_by(by_name);
            new_fields.sort_by(by_name);
            if old_fields != new_fields {
                return (true, "field_changed");
            }
            let derives_order = old.and_then(|facts| facts.ty).is_some_and(|ty| {
                derived(ty)
                    .iter()
                    .any(|name| *name == "Ord" || *name == "Show")
            });
            if derives_order {
                (true, "derived_order_changed")
            } else {
                (false, "fields_reordered")
            }
        }
        ChangeKind::Variants => {
            let old_names: BTreeSet<String> = item_names(before).into_iter().collect();
            let new_names: BTreeSet<String> = item_names(after).into_iter().collect();
            if !new_names.is_subset(&old_names) {
                (true, "variant_added")
            } else {
                (true, "variant_changed")
            }
        }
        ChangeKind::Traits => {
            if items(before).iter().all(|item| items(after).contains(item)) {
                (false, "impl_added")
            } else {
                (true, "impl_removed")
            }
        }
        ChangeKind::DerivedImpls => {
            if item_names(before)
                .iter()
                .all(|name| item_names(after).contains(name))
            {
                (false, "derived_impl_added")
            } else {
                (true, "derived_impl_lost")
            }
        }
        ChangeKind::Layout => {
            if before["representation"] == "c" || after["representation"] == "c" {
                (true, "repr_c_layout_changed")
            } else {
                (false, "layout_changed")
            }
        }
    }
}

/// A symbol's declaration and visibility, for `added` and `removed`.
fn presence(facts: &Facts) -> Value {
    json!({
        "declaration": facts.symbol.and_then(|info| info.declaration.clone()),
        "exported": facts.symbol.is_some_and(|info| info.exported),
    })
}

/// Each way `old` and `new` differ, with the two sides.
fn differences(old: &Facts, new: &Facts) -> Vec<(ChangeKind, Value, Value)> {
    let mut found = Vec::new();
    let mut differ = |change, old: Value, new: Value, same: bool| {
        if !same {
            found.push((change, old, new));
        }
    };
    if let (Some(old), Some(new)) = (old.symbol, new.symbol) {
        differ(
            ChangeKind::Visibility,
            json!(old.exported),
            json!(new.exported),
            old.exported == new.exported,
        );
        differ(
            ChangeKind::Signature,
            signature(old),
            signature(new),
            signature_key(old) == signature_key(new),
        );
        differ(
            ChangeKind::Ownership,
            ownership(old),
            ownership(new),
            ownership_key(old) == ownership_key(new),
        );
        differ(
            ChangeKind::Effects,
            json!(old.effects),
            json!(new.effects),
            effects_key(old) == effects_key(new),
        );
    }
    differ(
        ChangeKind::Allocations,
        json!(old.allocations),
        json!(new.allocations),
        old.allocations == new.allocations,
    );
    if let (Some(old_type), Some(new_type)) = (old.ty, new.ty) {
        let definition = |info: &TypeInfo| json!({ "kind": info.kind, "type_parameters": info.type_parameters, "base": info.base });
        differ(
            ChangeKind::Definition,
            definition(old_type),
            definition(new_type),
            definition(old_type) == definition(new_type),
        );
        differ(
            ChangeKind::Fields,
            json!(old.fields),
            json!(new.fields),
            old.fields == new.fields,
        );
        differ(
            ChangeKind::Variants,
            json!(old.variants),
            json!(new.variants),
            old.variants == new.variants,
        );
        differ(
            ChangeKind::Traits,
            json!(old_type.traits),
            json!(new_type.traits),
            old_type.traits == new_type.traits,
        );
        differ(
            ChangeKind::DerivedImpls,
            json!(derived(old_type)),
            json!(derived(new_type)),
            derived(old_type) == derived(new_type),
        );
        differ(
            ChangeKind::Layout,
            json!(old.layout),
            json!(new.layout),
            old.layout == new.layout,
        );
    }
    found
}

/// A symbol's signature, as `symbol.inspect` gives it, with its type and
/// its bounds.
fn signature(info: &SymbolInfo) -> Value {
    json!({
        "type": info.type_expr,
        "parameters": info.signature.as_ref().map(|signature| {
            signature
                .parameters
                .iter()
                .map(|parameter| json!({ "name": parameter.name, "type": parameter.r#type }))
                .collect::<Vec<_>>()
        }),
        "result": info.signature.as_ref().map(|signature| &signature.result),
        "constraints": info.constraints,
    })
}

/// What a caller sees of a signature: names are left out, so renaming a
/// parameter changes nothing, and so is how a parameter is passed, which
/// `ownership` compares.
fn signature_key(info: &SymbolInfo) -> Value {
    let Some(signature) = &info.signature else {
        return json!({ "type": info.type_expr, "constraints": info.constraints });
    };
    let written = |parameter: &crate::semantic::SignatureParameter| match (
        parameter.passing,
        &parameter.r#type,
    ) {
        (PassingMode::Value, ty) => ty.clone(),
        (_, TypeExpr::Reference { target, .. }) => (**target).clone(),
        (_, ty) => ty.clone(),
    };
    json!({
        "parameters": signature.parameters.iter().map(written).collect::<Vec<_>>(),
        "result": signature.result,
        "constraints": info.constraints,
    })
}

/// How each parameter is passed, what the result is, and which parameters a
/// returned view views.
fn ownership(info: &SymbolInfo) -> Value {
    json!({
        "parameters": info.signature.as_ref().map(|signature| {
            signature
                .parameters
                .iter()
                .map(|parameter| json!({
                    "name": parameter.name,
                    "passing": parameter.passing,
                    "mode": parameter.mode,
                }))
                .collect::<Vec<_>>()
        }),
        "result_mode": info.ownership.result_mode,
        "views": info.signature.as_ref().map(|signature| &signature.views),
    })
}

/// `ownership` with each name replaced by its parameter's position.
fn ownership_key(info: &SymbolInfo) -> Value {
    let Some(signature) = &info.signature else {
        return json!({ "result_mode": info.ownership.result_mode });
    };
    let position = |name: &String| {
        signature
            .parameters
            .iter()
            .position(|parameter| parameter.name == *name)
    };
    json!({
        "parameters": signature
            .parameters
            .iter()
            .map(|parameter| json!([parameter.passing, parameter.mode]))
            .collect::<Vec<_>>(),
        "result_mode": info.ownership.result_mode,
        "views": signature.views.iter().map(position).collect::<Vec<_>>(),
    })
}

fn effects_key(info: &SymbolInfo) -> Value {
    let names: BTreeSet<&String> = info.effects.names.iter().collect();
    json!([info.effects.status, names])
}

/// The traits a type derives.
fn derived(info: &TypeInfo) -> Vec<&str> {
    info.derived_traits
        .iter()
        .filter(|derived| derived.derived)
        .map(|derived| derived.r#trait.as_str())
        .collect()
}
