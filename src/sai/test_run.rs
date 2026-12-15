//! `test.run` and `test.list`: the project's tests, all of them, those
//! named, those under a path, or those that reach some symbols or a change
//! (05 §13.08). `test.run` gives `struck test --json`'s report.

use std::collections::BTreeSet;

use super::changes::{load_base, reaching_tests, wanted_symbols, ChangeBase};
use super::*;
use crate::driver::CheckedProject;
use crate::verify::run::{RunOptions, TestReport, TestResult};
use crate::verify::Test;

/// Which tests: every one when nothing is given, else those every given
/// selector keeps.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestSelection {
    /// A test file or folder, relative to the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Tests by their written names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<Vec<String>>,
    /// The tests that reach one of these symbols.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbols: Option<Vec<SymbolRef>>,
    /// The tests that reach a symbol that changed from this state, as
    /// `change.analyze` compares them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ChangeBase>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestRunParams {
    #[serde(flatten)]
    pub selection: TestSelection,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
    /// Run every selected test natively (05 §14.01.03).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// C sources or objects a native run links, relative to the root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link: Vec<String>,
    /// Libraries a native run links, such as `m` for `-lm`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<String>,
}

/// `struck test --json`'s report, with the paging meta.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TestRunResult {
    pub diagnostics: Vec<Diagnostic>,
    pub tests: Vec<TestResult>,
    pub ran: usize,
    pub failed: usize,
    pub not_run: usize,
    pub meta: ResultMeta,
}

impl TestRunResult {
    /// The report alone, as `struck test --json` prints it.
    #[must_use]
    pub fn report(self) -> TestReport {
        TestReport {
            diagnostics: self.diagnostics,
            tests: self.tests,
            ran: self.ran,
            failed: self.failed,
            not_run: self.not_run,
        }
    }
}

pub type TestListParams = TestRunParams;

/// One test, where it is written.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ListedTest {
    pub module: String,
    pub name: String,
    pub path: String,
    pub line: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TestListResult {
    /// In file order.
    pub tests: Vec<ListedTest>,
    pub meta: ResultMeta,
}

pub(crate) fn test_run(
    session: &Session,
    params: TestRunParams,
) -> Result<TestRunResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let (checked, snapshot) = checked(session, &params)?;
    let keep = selection(session, &checked, &params.selection)?;
    let options = RunOptions {
        native: params.native,
        link: crate::native::Link {
            files: params
                .link
                .iter()
                .map(|file| checked.project.root.join(file))
                .collect(),
            libraries: params.libraries.clone(),
        },
    };
    let report = TestReport::of(&checked, keep, &options);
    let data = serde_json::to_value(&report).map_err(super::helpers::internal_error)?;
    super::helpers::output_options(
        "test.run",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

pub(crate) fn test_list(
    session: &Session,
    params: TestListParams,
) -> Result<TestListResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let (checked, snapshot) = checked(session, &params)?;
    let keep = selection(session, &checked, &params.selection)?;
    let sources = checked.project.source_map().unwrap_or_default();
    let tests: Vec<ListedTest> = crate::verify::tests(&checked)
        .into_iter()
        .filter(keep)
        .map(|test| ListedTest {
            module: test.key.module.join(":"),
            line: sources
                .line_column(&test.range)
                .map_or(0, |place| place.line),
            path: test.range.path,
            name: test.name,
        })
        .collect();
    super::helpers::output_options(
        "test.list",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        json!({ "tests": tests }),
    )
}

fn checked(
    session: &Session,
    params: &TestRunParams,
) -> Result<(std::sync::Arc<CheckedProject>, String), SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    session.check_unrecorded(project, params.expected_snapshot.as_deref())
}

/// Whether a test is one `selection` keeps.
fn selection(
    session: &Session,
    checked: &CheckedProject,
    selection: &TestSelection,
) -> Result<impl Fn(&Test) -> bool, SaiCallError> {
    let reaching: Option<BTreeSet<(String, String)>> =
        if selection.symbols.is_some() || selection.base.is_some() {
            let wanted = wanted_symbols(checked, selection.symbols.iter().flatten())?;
            let base = selection
                .base
                .as_ref()
                .map(|base| load_base(session, base))
                .transpose()?;
            Some(reaching_tests(checked, base.as_deref(), wanted))
        } else {
            None
        };
    let path = selection
        .path
        .as_ref()
        .map(|path| path.trim_end_matches('/').to_owned());
    let names = selection.tests.clone();
    Ok(move |test: &Test| {
        path.as_deref().is_none_or(|only| {
            test.range.path == only || test.range.path.starts_with(&format!("{only}/"))
        }) && names
            .as_ref()
            .is_none_or(|names| names.contains(&test.name))
            && reaching.as_ref().is_none_or(|reaching| {
                reaching.contains(&(test.key.module.join(":"), test.name.clone()))
            })
    })
}
