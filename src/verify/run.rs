//! The test runner of `struck test` and SAI `test.run` (05 §13.08): runs
//! tests in the reference interpreter, on worker threads in parallel, or
//! natively, each test in a child process of one program built for them
//! all, and gives one report both print.

use std::collections::HashMap;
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

/// How tests run (05 §14.01.03).
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    /// Every test natively; without it, only a test whose effects need
    /// native code (`unsafe`).
    pub native: bool,
    /// What the test program links besides the runtime.
    pub link: crate::native::Link,
}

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
    /// The tests `options.native` keeps run natively, the others in the
    /// interpreter.
    pub fn of(
        checked: &CheckedProject,
        wanted: impl Fn(&Test) -> bool,
        options: &RunOptions,
    ) -> Self {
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
            run_both(checked, &selected, options)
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

/// Runs `tests`, natively those [`needs_native`] picks and the rest in the
/// interpreter; the results come back in the tests' order.
fn run_both(checked: &CheckedProject, tests: &[Test], options: &RunOptions) -> Vec<TestResult> {
    let native = options.native;
    let (natives, interpreted): (Vec<Test>, Vec<Test>) = tests
        .iter()
        .cloned()
        .partition(|test| native || needs_native(test));
    let mut natives = run_native(checked, &natives, &options.link)
        .into_iter()
        .zip(&natives)
        .map(|(result, test)| compared(checked, test, result));
    let mut interpreted = run_tests(checked, &interpreted).into_iter();
    tests
        .iter()
        .filter_map(|test| {
            if native || needs_native(test) {
                natives.next()
            } else {
                interpreted.next()
            }
        })
        .collect()
}

/// A native run of a pure test, which the check ran in the interpreter
/// (05 §13.08), compared with that run: a test the native run passes and
/// the interpreter failed fails, reporting both.
pub(super) fn compared(
    checked: &CheckedProject,
    test: &Test,
    mut result: TestResult,
) -> TestResult {
    if result.outcome != TestOutcome::Passed {
        return result;
    }
    let found = checked.analysis.diagnostics.iter().find(|diagnostic| {
        diagnostic.code.starts_with('V')
            && diagnostic.primary.path == test.extent.path
            && diagnostic.primary.start_byte >= test.extent.start_byte
            && diagnostic.primary.end_byte <= test.extent.end_byte
    });
    if let Some(diagnostic) = found {
        result.outcome = failed(
            format!(
                "the native run passed, but the interpreter's failed: {}",
                diagnostic.message
            ),
            Vec::new(),
        );
    }
    result
}

/// Whether `test` calls C, which only a native run can (05 §14.01.03).
fn needs_native(test: &Test) -> bool {
    test.effects.contains(crate::effect::Effect::Unsafe)
}

/// Runs `tests` natively: one program holds them all, and each runs in a
/// child process of its own, one per core at a time.
fn run_native(
    checked: &CheckedProject,
    tests: &[Test],
    link: &crate::native::Link,
) -> Vec<TestResult> {
    if tests.is_empty() {
        return Vec::new();
    }
    let sources = checked.project.source_map().unwrap_or_default();
    let place = |test: &Test, outcome: TestOutcome| TestResult {
        name: test.name.clone(),
        path: test.range.path.clone(),
        line: sources
            .line_column(&test.range)
            .map_or(0, |place| place.line),
        outcome,
    };
    let every = |outcome: TestOutcome| {
        tests
            .iter()
            .map(|test| place(test, outcome.clone()))
            .collect()
    };
    if !crate::native::clang_available() {
        return every(TestOutcome::NotRun {
            reason: "a native run needs `clang`, which isn't on PATH".to_owned(),
        });
    }
    let keys: Vec<_> = tests.iter().map(|test| test.key.clone()).collect();
    let program = match crate::native::TestProgram::build(checked, &keys, link) {
        Ok(program) => program,
        Err(error) => {
            return every(failed(
                format!(
                    "the tests didn't build natively: {}",
                    error.located(&checked.project.root)
                ),
                Vec::new(),
            ))
        }
    };
    let asserts = assert_texts(checked, &sources);
    let next = AtomicUsize::new(0);
    let outcomes: Mutex<Vec<Option<TestOutcome>>> =
        Mutex::new(tests.iter().map(|_| None).collect());
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(tests.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= tests.len() {
                    break;
                }
                let outcome = match program.run(index, &checked.project.root) {
                    Ok((run, signal)) => native_outcome(&run, signal, &asserts),
                    Err(error) => failed(error.to_string(), Vec::new()),
                };
                outcomes
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)[index] = Some(outcome);
            });
        }
    });
    let outcomes = outcomes
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    tests
        .iter()
        .zip(outcomes)
        .map(|(test, outcome)| place(test, outcome.expect("every test ran")))
        .collect()
}

fn failed(report: String, printed: Vec<String>) -> TestOutcome {
    TestOutcome::Failed {
        report,
        left: None,
        right: None,
        printed,
        assert: None,
    }
}

/// What a native run of a test found, reported as the interpreter's run
/// is: a false `assert` with its sides, an abort with its report.
fn native_outcome(
    run: &crate::native::NativeRun,
    signal: Option<i32>,
    asserts: &HashMap<String, String>,
) -> TestOutcome {
    let printed = run.printed();
    if run.returned().is_some() {
        return TestOutcome::Passed;
    }
    if let Some(report) = run.report() {
        if let Some(at) = report.strip_prefix("assert failed at ") {
            let assert = asserts.get(at).cloned();
            if let Some((left, right)) = run.assert_sides() {
                return TestOutcome::Failed {
                    report: format!("{report}: left {left}, right {right}"),
                    left: Some(left),
                    right: Some(right),
                    printed,
                    assert,
                };
            }
        }
        return failed(report.to_owned(), printed);
    }
    if let Some(signal) = signal {
        return failed(format!("the test crashed: signal {signal}"), printed);
    }
    match run.exited() {
        Some(code) => failed(format!("the test called `Process.exit({code})`"), printed),
        None => failed("the test ended with no result".to_owned(), printed),
    }
}

/// The text of each `assert` call in the test modules, by its place
/// (`tests/main.tests.sr:4:5`), which a native report names.
fn assert_texts(
    checked: &CheckedProject,
    sources: &crate::source::SourceMap,
) -> HashMap<String, String> {
    struct Asserts<'s> {
        source: &'s crate::source::SourceFile,
        found: Vec<(u32, String)>,
    }
    impl<'ast> crate::ast::Visitor<'ast> for Asserts<'_> {
        fn visit_expression(&mut self, expression: &'ast crate::ast::Expression) {
            if let crate::ast::ExpressionKind::Call { callee, .. } = &expression.kind {
                if matches!(&callee.kind, crate::ast::ExpressionKind::Name(name) if name == "assert")
                {
                    if let Some(text) = self.source.slice(expression.span) {
                        self.found.push((expression.span.start, text.to_owned()));
                    }
                }
            }
            crate::ast::walk_expression(self, expression);
        }
    }
    let mut texts = HashMap::new();
    for module in &checked.resolved.modules {
        if module.module_path.first().map(String::as_str) != Some(crate::project::TEST_MODULE) {
            continue;
        }
        let mut asserts = Asserts {
            source: &module.source,
            found: Vec::new(),
        };
        for declaration in &module.ast.declarations {
            if let crate::ast::DeclarationKind::Function(function) = &declaration.kind {
                crate::ast::Visitor::visit_function(&mut asserts, function);
            }
        }
        for (start, text) in asserts.found {
            let range = crate::source::SourceRange {
                path: module.source.path().to_owned(),
                start_byte: start,
                end_byte: start,
            };
            if let Some(place) = sources.line_column(&range) {
                texts.insert(
                    format!("{}:{}:{}", range.path, place.line, place.column),
                    text,
                );
            }
        }
    }
    texts
}

/// Runs `tests` on one worker thread per core, each with its own
/// interpreter; the results come back in the tests' order.
pub fn run_tests(checked: &CheckedProject, tests: &[Test]) -> Vec<TestResult> {
    let sources = checked.project.source_map().unwrap_or_default();
    let next = AtomicUsize::new(0);
    let outcomes: Mutex<Vec<Option<TestOutcome>>> =
        Mutex::new(tests.iter().map(|_| None).collect());
    let keys: Vec<crate::resolver::SymbolKey> = tests.iter().map(|test| test.key.clone()).collect();
    let lowered = crate::interp::ir::TestProgram::new(checked, &keys);
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(tests.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .name("struck-test".to_owned())
                .stack_size(STACK_BYTES)
                .spawn_scoped(scope, || {
                    let mut runner = Runner::new(checked, &lowered);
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
                                runner = Runner::new(checked, &lowered);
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
