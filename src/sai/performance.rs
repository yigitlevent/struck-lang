//! `performance.inspect`: the performance report of a native build of an
//! entry function (04 §11.04), in its four sections.

use super::*;
use crate::diagnostic::Severity;
use crate::native::Fact;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceInspectParams {
    /// The entry function; `main` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// `-O0` (the default) or `-O2`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<OptimizationLevel>,
    /// Only the facts of the functions this names: a symbol (`_S.main.main`),
    /// a path (`main.Square.area`) or its end (`Square.area`, `main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum OptimizationLevel {
    #[serde(rename = "-O0")]
    O0,
    #[serde(rename = "-O2")]
    O2,
}

impl OptimizationLevel {
    pub fn flag(self) -> &'static str {
        match self {
            OptimizationLevel::O0 => "-O0",
            OptimizationLevel::O2 => "-O2",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PerformanceInspectResult {
    pub entry: String,
    pub level: String,
    /// The errors that kept the project from building; the sections are
    /// empty when there are any.
    pub diagnostics: Vec<Diagnostic>,
    /// Facts the compiler guarantees for this input and level.
    pub guaranteed: Vec<Fact>,
    /// The compiler's estimates.
    pub estimates: Vec<Fact>,
    /// The optimizer's remarks.
    pub optimizer: Vec<Fact>,
    /// What the report can't say, and why.
    pub unavailable: Vec<String>,
    pub meta: ResultMeta,
}

pub(crate) fn performance_inspect(
    session: &Session,
    params: PerformanceInspectParams,
) -> Result<PerformanceInspectResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let entry = params.entry.clone().unwrap_or_else(|| "main".to_owned());
    let level = params.level.unwrap_or(OptimizationLevel::O0).flag();
    let errors: Vec<Diagnostic> = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .cloned()
        .collect();
    let mut report = crate::native::PerformanceReport {
        entry: entry.clone(),
        level: level.to_owned(),
        ..crate::native::PerformanceReport::default()
    };
    if errors.is_empty() {
        report = crate::native::performance(&checked, &entry, level).map_err(|error| {
            SaiCallError::Operation(SaiError::new(
                "build.failed",
                json!({ "message": error.located(session.root()) }),
            ))
        })?;
    }
    if let Some(function) = &params.function {
        for section in [
            &mut report.guaranteed,
            &mut report.estimates,
            &mut report.optimizer,
        ] {
            section.retain(|fact| names(&fact.function, function));
        }
    }
    let data = json!({
        "entry": report.entry,
        "level": report.level,
        "diagnostics": errors,
        "guaranteed": report.guaranteed,
        "estimates": report.estimates,
        "optimizer": report.optimizer,
        "unavailable": report.unavailable,
    });
    super::helpers::output_options(
        "performance.inspect",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

/// Whether the function `symbol` is the one `filter` names: the symbol
/// itself, or its path without `_S.`, whole or as its last segments.
fn names(symbol: &str, filter: &str) -> bool {
    let path = symbol.strip_prefix("_S.").unwrap_or(symbol);
    symbol == filter
        || path == filter
        || path
            .strip_suffix(filter)
            .is_some_and(|start| start.ends_with('.'))
}
