//! The test runner of `struck test` and SAI `test.run` (05 §13.08): runs
//! tests in the reference interpreter, on worker threads in parallel, and
//! gives one report both print.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::Test;
use crate::diagnostic::{Diagnostic, Severity};
use crate::driver::CheckedProject;
use crate::interp::{Abort, Limits, Outcome, Runner};

/// The calls a test may nest under `struck test`; past it the test fails
/// instead of overflowing its thread's stack.
pub const DEPTH: u32 = 10_000;

/// The stack of each thread that runs tests: room for [`DEPTH`]
/// interpreted calls in a debug build, which takes about 43 KB a call (a
/// release build fits them in 128 MB).
const STACK_BYTES: usize = 512 * 1024 * 1024;

/// What a run found: the check's errors, if the project has any, else each
/// test's result, and the counts.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TestReport {
    pub diagnostics: Vec<Diagnostic>,
    pub tests: Vec<TestResult>,
    pub ran: usize,
    pub failed: usize,
    pub not_run: usize,
}

/// One test's result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TestResult {
    pub name: String,
    pub path: String,
    pub line: u32,
    #[serde(flatten)]
    pub outcome: TestOutcome,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TestOutcome {
    Passed,
    NotRun {
        reason: String,
    },
    Failed {
        /// What ended the test: the abort's report, or the limit it reached.
        report: String,
        /// A failed comparison's two sides.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        left: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        right: Option<String>,
        printed: Vec<String>,
        /// The failed assert's text, which `struck test` prints above the
        /// two sides.
        #[serde(skip)]
        assert: Option<String>,
    },
}

impl TestReport {
    /// The report of `checked`: its errors when it has any, else the
    /// results of the tests `wanted` keeps. A failed test's V diagnostic
    /// from the check is no such error: the run reports the test itself.
    pub fn of(checked: &CheckedProject, wanted: impl Fn(&Test) -> bool) -> Self {
        let errors: Vec<Diagnostic> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.severity == Severity::Error && !diagnostic.code.starts_with('V')
            })
            .cloned()
            .collect();
        let tests = if errors.is_empty() {
            let selected: Vec<Test> = super::tests(checked).into_iter().filter(wanted).collect();
            run_tests(checked, &selected)
        } else {
            Vec::new()
        };
        let count = |matches: fn(&TestOutcome) -> bool| {
            tests.iter().filter(|test| matches(&test.outcome)).count()
        };
        let not_run = count(|outcome| matches!(outcome, TestOutcome::NotRun { .. }));
        let failed = count(|outcome| matches!(outcome, TestOutcome::Failed { .. }));
        TestReport {
            diagnostics: errors,
            ran: tests.len() - not_run,
            failed,
            not_run,
            tests,
        }
    }

    /// 1 when the project has an error or a test failed.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        u8::from(!self.diagnostics.is_empty() || self.failed > 0)
    }
}

/// Runs `tests` on one worker thread per core, each with its own
/// interpreter; the results come back in the tests' order.
pub fn run_tests(checked: &CheckedProject, tests: &[Test]) -> Vec<TestResult> {
    let sources = checked.project.source_map().unwrap_or_default();
    let next = AtomicUsize::new(0);
    let outcomes: Mutex<Vec<Option<TestOutcome>>> =
        Mutex::new(tests.iter().map(|_| None).collect());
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
                        let outcome = match catch_unwind(AssertUnwindSafe(|| {
                            run_one(&mut runner, test, &sources)
                        })) {
                            Ok(outcome) => outcome,
                            Err(panic) => {
                                // The interpreter's state is unknown after
                                // a panic: the next test starts afresh.
                                runner = Runner::new(checked);
                                TestOutcome::Failed {
                                    report: format!(
                                        "the interpreter failed: {}",
                                        panic_text(&panic)
                                    ),
                                    left: None,
                                    right: None,
                                    printed: Vec::new(),
                                    assert: None,
                                }
                            }
                        };
                        outcomes
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)[index] =
                            Some(outcome);
                    }
                })
                .expect("failed to start a test thread");
        }
    });
    let outcomes = outcomes
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tests
        .iter()
        .zip(outcomes)
        .map(|(test, outcome)| TestResult {
            name: test.name.clone(),
            path: test.range.path.clone(),
            line: sources
                .line_column(&test.range)
                .map_or(0, |place| place.line),
            outcome: outcome.expect("every test ran"),
        })
        .collect()
}

fn run_one(
    runner: &mut Runner<'_>,
    test: &Test,
    sources: &crate::source::SourceMap,
) -> TestOutcome {
    if test.effects.contains(crate::effect::Effect::Unsafe) {
        return TestOutcome::NotRun {
            reason: "needs a native run".to_owned(),
        };
    }
    let limits = Limits {
        depth: Some(DEPTH),
        ..Limits::default()
    };
    let run = runner.run(&test.key, limits);
    let failure = |report: String| TestOutcome::Failed {
        report,
        left: None,
        right: None,
        printed: run.printed.clone(),
        assert: None,
    };
    match &run.outcome {
        Outcome::Returned(_) => TestOutcome::Passed,
        Outcome::Aborted(abort) => {
            let report = run.report.clone().unwrap_or_else(|| abort.describe());
            if let Abort::Assert {
                left: Some(left),
                right: Some(right),
                range,
            } = abort
            {
                return TestOutcome::Failed {
                    report,
                    left: Some(left.clone()),
                    right: Some(right.clone()),
                    printed: run.printed.clone(),
                    assert: sources.get(&range.path).and_then(|file| {
                        file.text()
                            .get(range.start_byte as usize..range.end_byte as usize)
                            .map(str::to_owned)
                    }),
                };
            }
            failure(report)
        }
        Outcome::Exited(code) => failure(format!("the test called `Process.exit({code})`")),
        Outcome::Limit(_) => failure(format!(
            "calls nested deeper than {DEPTH}: a recursion that never ends?"
        )),
        Outcome::Fault(what) => failure(format!("the interpreter failed: {what}")),
        Outcome::Unsupported(what) => TestOutcome::NotRun {
            reason: format!("the interpreter can't run {what} yet"),
        },
    }
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}
