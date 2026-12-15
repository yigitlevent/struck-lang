//! `project.describe`: the project in one answer, its package facts, its
//! modules with their files and exports, and its entry points (05 §13.04
//! "Project context").

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::diagnostic::Severity;
use crate::project::manifest::{Manifest, ProjectKind};
use crate::semantic::SemanticSymbolKind;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDescribeParams {
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

/// A dependency of the manifest: its name and its requirement's fields
/// (05 §14.01.09 "Requirements").
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PackageDependency {
    pub name: String,
    /// The version, the commit or the path, as written.
    pub requirement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// What `struck.json` states (05 §14.01).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PackageFacts {
    pub name: String,
    pub version: String,
    /// `binary` or `library`.
    pub kind: String,
    pub target: String,
    /// The standard-library layers on, `core` first (02 §08.02).
    pub stl: Vec<String>,
    pub dependencies: Vec<PackageDependency>,
    pub dev_dependencies: Vec<PackageDependency>,
}

/// One module: its files and how many declarations of each kind it exports.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleSummary {
    pub module: String,
    /// Sorted.
    pub files: Vec<String>,
    pub types: usize,
    pub functions: usize,
    pub traits: usize,
    pub values: usize,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDescribeResult {
    /// `null` when the project has no manifest.
    pub package: Option<PackageFacts>,
    /// The errors of the check.
    pub diagnostics: Vec<Diagnostic>,
    /// A binary's `main` functions.
    pub entry_points: Vec<SymbolRef>,
    /// Sorted by module path.
    pub modules: Vec<ModuleSummary>,
    pub meta: ResultMeta,
}

pub(crate) fn project_describe(
    session: &Session,
    params: ProjectDescribeParams,
) -> Result<ProjectDescribeResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let manifest = checked.resolved.manifest.as_ref();
    let diagnostics: Vec<&Diagnostic> = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect();
    let modules = modules(&checked.model);
    let binary = manifest.is_none_or(|manifest| manifest.kind == ProjectKind::Binary);
    let mut entry_points: Vec<&SymbolRef> = checked
        .model
        .symbols
        .iter()
        .map(|info| &info.symbol)
        .filter(|symbol| {
            binary
                && symbol.kind == SemanticSymbolKind::Function
                && symbol.name == "main"
                && !symbol.module.starts_with("test:")
                && modules.iter().any(|module| module.module == symbol.module)
        })
        .collect();
    entry_points.sort_by(|a, b| a.module.cmp(&b.module));
    entry_points.dedup();
    let mut package_facts =
        serde_json::to_value(manifest.map(package)).map_err(super::helpers::internal_error)?;
    // From 1.47.0 a dependency gives where it comes from (05 §14.01.09).
    if !session.at_least("1.47.0") && package_facts.is_object() {
        for list in ["dependencies", "dev_dependencies"] {
            for entry in package_facts[list].as_array_mut().into_iter().flatten() {
                if let Some(entry) = entry.as_object_mut() {
                    entry.retain(|key, _| key == "name" || key == "requirement");
                }
            }
        }
    }
    let data = json!({
        "package": package_facts,
        "diagnostics": diagnostics,
        "entry_points": entry_points,
        "modules": modules,
    });
    super::helpers::output_options(
        "project.describe",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

fn package(manifest: &Manifest) -> PackageFacts {
    let dependencies = |list: &[crate::project::manifest::Dependency]| {
        use crate::project::manifest::{Pin, Source};
        list.iter()
            .map(|dependency| {
                let mut entry = PackageDependency {
                    name: dependency.name.clone(),
                    requirement: match &dependency.source {
                        Source::Path(path) => path.clone(),
                        Source::Git {
                            pin: Pin::Version(text) | Pin::Commit(text),
                            ..
                        } => text.clone(),
                    },
                    url: None,
                    folder: None,
                    version: None,
                    commit: None,
                    path: None,
                };
                match &dependency.source {
                    Source::Path(path) => entry.path = Some(path.clone()),
                    Source::Git { url, folder, pin } => {
                        entry.url = Some(url.clone());
                        entry.folder = folder.clone();
                        match pin {
                            Pin::Version(version) => entry.version = Some(version.clone()),
                            Pin::Commit(commit) => entry.commit = Some(commit.clone()),
                        }
                    }
                }
                entry
            })
            .collect()
    };
    PackageFacts {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        kind: match manifest.kind {
            ProjectKind::Binary => "binary",
            ProjectKind::Library => "library",
        }
        .to_owned(),
        target: manifest.target.clone(),
        stl: std::iter::once(crate::project::PRELUDE_MODULE)
            .chain(manifest.stl.iter().map(|layer| layer.name()))
            .map(str::to_owned)
            .collect(),
        dependencies: dependencies(&manifest.dependencies),
        dev_dependencies: dependencies(&manifest.dev_dependencies),
    }
}

/// The project's own modules, the prelude's left out.
fn modules(model: &SemanticModel) -> Vec<ModuleSummary> {
    let mut files: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for module in &model.modules {
        if !module.source_path.starts_with('<')
            && !crate::project::packages::is_package_path(&module.source_path)
        {
            files
                .entry(module.module.as_str())
                .or_default()
                .insert(module.source_path.as_str());
        }
    }
    let mut exports: BTreeMap<&str, BTreeSet<(&str, SemanticSymbolKind)>> = BTreeMap::new();
    for info in &model.symbols {
        if info.exported {
            exports
                .entry(info.symbol.module.as_str())
                .or_default()
                .insert((info.symbol.name.as_str(), info.symbol.kind));
        }
    }
    files
        .into_iter()
        .map(|(module, files)| {
            let count = |kind: SemanticSymbolKind| {
                exports
                    .get(module)
                    .map_or(0, |set| set.iter().filter(|(_, of)| *of == kind).count())
            };
            ModuleSummary {
                module: module.to_owned(),
                files: files.into_iter().map(str::to_owned).collect(),
                types: count(SemanticSymbolKind::Type),
                functions: count(SemanticSymbolKind::Function),
                traits: count(SemanticSymbolKind::Trait),
                values: count(SemanticSymbolKind::Value),
            }
        })
        .collect()
}
