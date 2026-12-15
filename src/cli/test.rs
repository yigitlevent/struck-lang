//! `struck test`: checks the project, then runs every test in the
//! reference interpreter, on worker threads in parallel, or natively with
//! `--native` (05 §14.01.03). The JSON form is SAI `test.run`'s report.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::{project_root, USAGE_ERROR};
use crate::sai::{Sai, SaiRequest, SaiResponse, TestRunParams, TestSelection};
use crate::verify::run::{RunOptions, TestOutcome, TestReport};

/// `struck test`'s options for a native run (05 §14.01.03).
#[derive(Clone, Debug, Default)]
pub(super) struct Options {
    pub native: bool,
    /// C sources or objects to link, relative to the working directory.
    pub link: Vec<std::path::PathBuf>,
    pub libraries: Vec<String>,
}

pub(super) fn run(
    root: Option<PathBuf>,
    only: Option<&str>,
    as_json: bool,
    options: &Options,
) -> ExitCode {
    let root = match project_root(root, "test") {
        Ok(root) => root,
        Err(code) => return code,
    };
    if as_json {
        let report = match through_sai(&root, only, options) {
            Ok(report) => report,
            Err(error) => {
                eprintln!("struck test: {error}");
                return ExitCode::from(USAGE_ERROR);
            }
        };
        match serde_json::to_value(&report) {
            Ok(value) => outln!("{value}"),
            Err(error) => {
                eprintln!("struck test: {error}");
                return ExitCode::FAILURE;
            }
        }
        return ExitCode::from(report.exit_code());
    }
    let report = match collect(&root, only, options) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("struck test: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    for diagnostic in &report.diagnostics {
        outln!("{}", super::check::render(&root, diagnostic));
    }
    out!("{}", human(&report));
    ExitCode::from(report.exit_code())
}

/// Every page of SAI `test.run` for the tests under `only`, joined.
pub(super) fn through_sai(
    root: &Path,
    only: Option<&str>,
    options: &Options,
) -> Result<TestReport, String> {
    crate::project::load_project(root).map_err(|error| error.to_string())?;
    let sai = Sai::newest(root);
    let mut params = TestRunParams {
        selection: TestSelection {
            path: only.map(str::to_owned),
            ..TestSelection::default()
        },
        sources: None,
        output_budget: None,
        continuation: None,
        expected_snapshot: None,
        native: options.native,
        link: options
            .link
            .iter()
            .map(|file| absolute(file).to_string_lossy().into_owned())
            .collect(),
        libraries: options.libraries.clone(),
    };
    let mut joined: Option<TestReport> = None;
    loop {
        let page = match sai.call(SaiRequest::TestRun(params.clone())) {
            Ok(SaiResponse::TestRun(page)) => page,
            Ok(_) => return Err("SAI answered another method".to_owned()),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let next = page.meta.continuation.clone();
        let page = page.report();
        match &mut joined {
            Some(report) => {
                report.diagnostics.extend(page.diagnostics);
                report.tests.extend(page.tests);
            }
            None => joined = Some(page),
        }
        match next {
            Some(token) => params.continuation = Some(token),
            None => break,
        }
    }
    joined.ok_or_else(|| "SAI gave no page".to_owned())
}

/// Checks the project at `root` and runs its tests, or those under the
/// file or folder `only`.
pub(super) fn collect(
    root: &Path,
    only: Option<&str>,
    options: &Options,
) -> Result<TestReport, String> {
    let run = RunOptions {
        native: options.native,
        link: crate::native::Link {
            files: options.link.iter().map(|file| absolute(file)).collect(),
            libraries: options.libraries.clone(),
        },
    };
    let project = crate::project::load_project(root).map_err(|error| error.to_string())?;
    let only = only.map(|path| path.trim_end_matches('/').to_owned());
    Ok(crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(project);
        TestReport::of(
            &checked,
            |test| {
                only.as_deref().is_none_or(|only| {
                    test.range.path == only || test.range.path.starts_with(&format!("{only}/"))
                })
            },
            &run,
        )
    }))
}

/// The report: a block for each failure, a line for each test not run,
/// then `ran N · failed M · not run K`. Empty for a project with errors,
/// whose diagnostics are printed instead.
pub(super) fn human(report: &TestReport) -> String {
    let mut text = String::new();
    if !report.diagnostics.is_empty() {
        text.push_str(&super::check::summary(&report.diagnostics));
        text.push('\n');
        return text;
    }
    for result in &report.tests {
        let place = format!("{}:{} \"{}\"", result.path, result.line, result.name);
        match &result.outcome {
            TestOutcome::Passed => {}
            TestOutcome::NotRun { reason } => {
                text.push_str(&format!("not run {place}: {reason}\n"));
            }
            TestOutcome::Failed {
                report,
                left,
                right,
                printed,
                assert,
            } => {
                text.push_str(&format!("FAIL {place}\n"));
                match (assert, left, right) {
                    (Some(assert), Some(left), Some(right)) => {
                        text.push_str(&format!("  {assert}\n"));
                        text.push_str(&format!("         left:  {left}\n"));
                        text.push_str(&format!("         right: {right}\n"));
                    }
                    _ => text.push_str(&format!("  {report}\n")),
                }
                if !printed.is_empty() {
                    text.push_str("  printed:\n");
                    for line in printed {
                        text.push_str(&format!("    {line}\n"));
                    }
                }
                text.push('\n');
            }
        }
    }
    text.push_str(&format!(
        "ran {} · failed {} · not run {}\n",
        report.ran, report.failed, report.not_run
    ));
    text
}

/// `file`, a path the command line gave, from the working directory.
fn absolute(file: &Path) -> PathBuf {
    std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf())
}
