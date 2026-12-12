//! `module.imports`: what a module imports and exports, and the modules
//! it reaches and that reach it through imports (05 §13.04 "Symbol
//! graph"). Built from the resolver's module table.

use super::*;
use crate::ast::DeclarationKind;
use crate::resolver::ResolvedProject;
use crate::source::SourceRange;
use std::collections::VecDeque;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleImportsParams {
    pub module: String,
    /// How far `reaches` and `dependents` follow imports; every module
    /// reached when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleImportsResult {
    pub module: String,
    /// The module's `import` declarations, by position.
    pub imports: Vec<ModuleImport>,
    /// The module's exported declarations, by name.
    pub exports: Vec<SymbolRef>,
    /// The modules its imports reach, by depth, then path.
    pub reaches: Vec<ReachedModule>,
    /// The modules whose imports reach it, by depth, then path.
    pub dependents: Vec<ReachedModule>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleImport {
    pub module: String,
    /// The whole declaration.
    pub range: SourceRange,
    pub names: Vec<ImportedName>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedName {
    pub name: String,
    pub alias: Option<String>,
    pub range: SourceRange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReachedModule {
    pub module: String,
    /// 1 for a direct import.
    pub depth: u32,
}

pub(crate) fn module_imports(
    session: &Session,
    params: ModuleImportsParams,
) -> Result<ModuleImportsResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    if !super::helpers::module_exists(&checked.model, &params.module) {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "module.not_found",
            "module",
            params.module,
        )));
    }
    let edges = import_edges(&checked.resolved);
    let imports = edges
        .iter()
        .filter(|edge| edge.from == params.module)
        .map(|edge| edge.import.clone())
        .collect::<Vec<_>>();
    let mut exports = checked
        .model
        .symbols
        .iter()
        .filter(|info| info.exported && info.symbol.module == params.module)
        .map(|info| info.symbol.clone())
        .collect::<Vec<_>>();
    exports.sort_by(|a, b| (&a.name, a.kind).cmp(&(&b.name, b.kind)));
    exports.dedup();
    let pairs = edges
        .iter()
        .map(|edge| (edge.from.as_str(), edge.import.module.as_str()))
        .collect::<Vec<_>>();
    let reaches = closure(&params.module, &pairs, params.depth, false);
    let dependents = closure(&params.module, &pairs, params.depth, true);
    let data = json!({
        "module": params.module,
        "imports": imports,
        "exports": exports,
        "reaches": reaches,
        "dependents": dependents,
    });
    super::helpers::output_options(
        "module.imports",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

/// One `import` declaration of a project module.
#[derive(Clone, Debug)]
pub(crate) struct ImportEdge {
    pub(crate) from: String,
    pub(crate) import: ModuleImport,
}

/// Every `import` of the project's own modules, by path and position.
pub(crate) fn import_edges(resolved: &ResolvedProject) -> Vec<ImportEdge> {
    let mut edges = Vec::new();
    for module in &resolved.modules {
        // The prelude is the compiler's, not the project's.
        if module.source_path.starts_with('<') {
            continue;
        }
        let from = module.module_path.join(":");
        for declaration in &module.ast.declarations {
            let DeclarationKind::Import(import) = &declaration.kind else {
                continue;
            };
            let names = import
                .items
                .iter()
                .map(|item| ImportedName {
                    name: item.name.clone(),
                    alias: item.alias.clone(),
                    range: module.source.range(item.span),
                })
                .collect();
            edges.push(ImportEdge {
                from: from.clone(),
                import: ModuleImport {
                    module: import.module.join(":"),
                    range: module.source.range(import.span),
                    names,
                },
            });
        }
    }
    edges.sort_by(|a, b| {
        (&a.import.range.path, a.import.range.start_byte)
            .cmp(&(&b.import.range.path, b.import.range.start_byte))
    });
    edges
}

/// The modules `start` reaches through `edges` (`(importer, imported)`),
/// or that reach it when `reverse`, each at its shortest depth, up to
/// `limit`.
fn closure(
    start: &str,
    edges: &[(&str, &str)],
    limit: Option<u32>,
    reverse: bool,
) -> Vec<ReachedModule> {
    let mut depths = BTreeMap::<&str, u32>::new();
    let mut queue = VecDeque::from([(start, 0u32)]);
    while let Some((module, depth)) = queue.pop_front() {
        if limit.is_some_and(|limit| depth >= limit) {
            continue;
        }
        for &(from, to) in edges {
            let (here, next) = if reverse { (to, from) } else { (from, to) };
            if here != module || next == start || depths.contains_key(next) {
                continue;
            }
            depths.insert(next, depth + 1);
            queue.push_back((next, depth + 1));
        }
    }
    let mut reached = depths
        .into_iter()
        .map(|(module, depth)| ReachedModule {
            module: module.to_owned(),
            depth,
        })
        .collect::<Vec<_>>();
    reached.sort_by(|a, b| (a.depth, &a.module).cmp(&(b.depth, &b.module)));
    reached
}
