//! `struck test`: checks the project, then runs every test in the
//! reference interpreter, on worker threads in parallel (05 §13.08). The
//! JSON form is the result SAI's `test.run` will give.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::{project_root, USAGE_ERROR};
use crate::diagnostic::{Diagnostic, Severity};
use crate::driver::CheckedProject;
use crate::interp::{Abort, Limits, Outcome, Runner};
use crate::verify::Test;

/// The calls a test may nest under `struck test`; past it the test fails
/// instead of overflowing its thread's stack.
pub(crate) const DEPTH: u32 = 10_000;

/// The stack of each thread that runs tests: room for [`DEPTH`]
/// interpreted calls in a debug build, which takes about 43 KB a call (a
/// release build fits them in 128 MB).
const STACK_BYTES: usize = 512 * 1024 * 1024;

pub(super) fn run(root: Option<PathBuf>, only: Option<&str>, as_json: bool) -> ExitCode {
    let root = match project_root(root, "test") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let report = match collect(&root, only) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("struck test: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    if as_json {
        println!("{}", json(&report));
    } else {
        for diagnostic in report.errors() {
            println!("{}", super::check::render(&root, diagnostic));
        }
        print!("{}", human(&report));
    }
    ExitCode::from(report.exit_code())
}

/// What `struck test` found: the check's errors, if the project has any,
/// else each test's result.
pub(super) struct Report {
    diagnostics: Vec<Diagnostic>,
    results: Vec<TestResult>,
}

struct TestResult {
    name: String,
    path: String,
    line: u32,
    verdict: Verdict,
}

enum Verdict {
    Passed,
    Failed(Failure),
    NotRun(String),
}

struct Failure {
    /// The assert's text, when a comparison's sides are shown.
    assert: Option<String>,
    left: Option<String>,
    right: Option<String>,
    /// What ended the test: the abort's report, or the limit it reached.
    report: String,
    printed: Vec<String>,
}

impl Report {
    fn errors(&self) -> impl Iterator<Item = &Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
    }

    fn count(&self, matches: impl Fn(&Verdict) -> bool) -> usize {
        self.results
            .iter()
            .filter(|result| matches(&result.verdict))
            .count()
    }

    fn failed(&self) -> usize {
        self.count(|verdict| matches!(verdict, Verdict::Failed(_)))
    }

    fn not_run(&self) -> usize {
        self.count(|verdict| matches!(verdict, Verdict::NotRun(_)))
    }

    /// 1 when the project has an error or a test failed.
    pub(super) fn exit_code(&self) -> u8 {
        u8::from(self.errors().next().is_some() || self.failed() > 0)
    }
}

/// Checks the project at `root` and runs its tests, or those under the
/// file or folder `only`.
pub(super) fn collect(root: &Path, only: Option<&str>) -> Result<Report, String> {
    let project = crate::project::load_project(root).map_err(|error| error.to_string())?;
    let only = only.map(|path| path.trim_end_matches('/').to_owned());
    crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(project);
        let has_errors = checked
            .analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error);
        if has_errors {
            return Ok(Report {
                diagnostics: checked.analysis.diagnostics,
                results: Vec::new(),
            });
        }
        let tests: Vec<Test> = crate::verify::tests(&checked)
            .into_iter()
            .filter(|test| {
                only.as_deref().is_none_or(|only| {
                    test.range.path == only || test.range.path.starts_with(&format!("{only}/"))
                })
            })
            .collect();
        let results = run_all(&checked, &tests);
        Ok(Report {
            diagnostics: Vec::new(),
            results,
        })
    })
}

/// Runs `tests` on one worker thread per core, each with its own
/// interpreter; the results come back in the tests' order.
fn run_all(checked: &CheckedProject, tests: &[Test]) -> Vec<TestResult> {
    let sources = checked.project.source_map().unwrap_or_default();
    let next = AtomicUsize::new(0);
    let verdicts: Mutex<Vec<Option<Verdict>>> = Mutex::new(tests.iter().map(|_| None).collect());
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(tests.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .name("struck-test".to_owned())
                .stack_size(STACK_BYTES)
                .spawn_scoped(scope, || {
                    let mut runner = Runner::new(checked);
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(test) = tests.get(index) else {
                            break;
                        };
                        let verdict = match catch_unwind(AssertUnwindSafe(|| {
                            run_one(&mut runner, test, &sources)
                        })) {
                            Ok(verdict) => verdict,
                            Err(panic) => {
                                // The interpreter's state is unknown after
                                // a panic: the next test starts afresh.
                                runner = Runner::new(checked);
                                Verdict::Failed(Failure {
                                    assert: None,
                                    left: None,
                                    right: None,
                                    report: format!(
                                        "the interpreter failed: {}",
                                        panic_text(&panic)
                                    ),
                                    printed: Vec::new(),
                                })
                            }
                        };
                        verdicts
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)[index] =
                            Some(verdict);
                    }
                })
                .expect("failed to start a test thread");
        }
    });
    let verdicts = verdicts
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tests
        .iter()
        .zip(verdicts)
        .map(|(test, verdict)| TestResult {
            name: test.name.clone(),
            path: test.range.path.clone(),
            line: sources
                .line_column(&test.range)
                .map_or(0, |place| place.line),
            verdict: verdict.expect("every test ran"),
        })
        .collect()
}

fn run_one(runner: &mut Runner<'_>, test: &Test, sources: &crate::source::SourceMap) -> Verdict {
    if test.effects.contains(crate::effect::Effect::Unsafe) {
        return Verdict::NotRun("needs a native run".to_owned());
    }
    let limits = Limits {
        depth: Some(DEPTH),
        ..Limits::default()
    };
    let run = runner.run(&test.key, limits);
    let failure = |report: String| Failure {
        assert: None,
        left: None,
        right: None,
        report,
        printed: run.printed.clone(),
    };
    match &run.outcome {
        Outcome::Returned(_) => Verdict::Passed,
        Outcome::Aborted(abort) => {
            let mut shown = failure(run.report.clone().unwrap_or_else(|| abort.describe()));
            if let Abort::Assert {
                left: Some(left),
                right: Some(right),
                range,
            } = abort
            {
                shown.assert = sources.get(&range.path).and_then(|file| {
                    file.text()
                        .get(range.start_byte as usize..range.end_byte as usize)
                        .map(str::to_owned)
                });
                shown.left = Some(left.clone());
                shown.right = Some(right.clone());
            }
            Verdict::Failed(shown)
        }
        Outcome::Limit(_) => Verdict::Failed(failure(format!(
            "calls nested deeper than {DEPTH}: a recursion that never ends?"
        ))),
        Outcome::Fault(what) => Verdict::Failed(failure(format!("the interpreter failed: {what}"))),
        Outcome::Unsupported(what) => {
            Verdict::NotRun(format!("the interpreter can't run {what} yet"))
        }
    }
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// The report: a block for each failure, a line for each test not run,
/// then `ran N · failed M · not run K`. Empty for a project with errors,
/// whose diagnostics are printed instead.
pub(super) fn human(report: &Report) -> String {
    let mut text = String::new();
    if report.errors().next().is_some() {
        let errors: Vec<Diagnostic> = report.errors().cloned().collect();
        text.push_str(&super::check::summary(&errors));
        text.push('\n');
        return text;
    }
    for result in &report.results {
        let place = format!("{}:{} \"{}\"", result.path, result.line, result.name);
        match &result.verdict {
            Verdict::Passed => {}
            Verdict::NotRun(why) => text.push_str(&format!("not run {place}: {why}\n")),
            Verdict::Failed(failure) => {
                text.push_str(&format!("FAIL {place}\n"));
                match (&failure.assert, &failure.left, &failure.right) {
                    (Some(assert), Some(left), Some(right)) => {
                        text.push_str(&format!("  {assert}\n"));
                        text.push_str(&format!("         left:  {left}\n"));
                        text.push_str(&format!("         right: {right}\n"));
                    }
                    _ => text.push_str(&format!("  {}\n", failure.report)),
                }
                if !failure.printed.is_empty() {
                    text.push_str("  printed:\n");
                    for line in &failure.printed {
                        text.push_str(&format!("    {line}\n"));
                    }
                }
                text.push('\n');
            }
        }
    }
    let not_run = report.not_run();
    text.push_str(&format!(
        "ran {} · failed {} · not run {not_run}\n",
        report.results.len() - not_run,
        report.failed()
    ));
    text
}

/// The report as one JSON object: the check's errors, each test's result,
/// and the counts.
pub(super) fn json(report: &Report) -> Value {
    let tests: Vec<Value> = report
        .results
        .iter()
        .map(|result| {
            let mut entry = json!({
                "name": result.name,
                "path": result.path,
                "line": result.line,
            });
            match &result.verdict {
                Verdict::Passed => entry["outcome"] = json!("passed"),
                Verdict::NotRun(why) => {
                    entry["outcome"] = json!("not_run");
                    entry["reason"] = json!(why);
                }
                Verdict::Failed(failure) => {
                    entry["outcome"] = json!("failed");
                    entry["report"] = json!(failure.report);
                    if let (Some(left), Some(right)) = (&failure.left, &failure.right) {
                        entry["left"] = json!(left);
                        entry["right"] = json!(right);
                    }
                    entry["printed"] = json!(failure.printed);
                }
            }
            entry
        })
        .collect();
    let not_run = report.not_run();
    json!({
        "diagnostics": report.errors().collect::<Vec<_>>(),
        "tests": tests,
        "ran": report.results.len() - not_run,
        "failed": report.failed(),
        "not_run": not_run,
    })
}
