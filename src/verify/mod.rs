//! The checks that run the program: every pure test, a test with no
//! declared effect, runs in the reference interpreter during `struck
//! check` (05 §13.08). A failure is a V diagnostic, so SAI, the editor and
//! CI see it with the rest. It sits above the driver and the interpreter,
//! which both stop short of running a test.

use crate::diagnostic::{sort_diagnostics, Diagnostic, Severity};
use crate::driver::CheckedProject;
use crate::interp::{Limits, Outcome, Runner};
use crate::project::Project;
use crate::resolver::{SymbolKey, SymbolKind};

/// The steps one pure test may take during a check (04 §11.01).
pub const STEPS_PER_TEST: u64 = 1_000_000;

/// The steps every pure test of a project may take together.
pub const STEPS_PER_PROJECT: u64 = 10_000_000;

/// The calls a test may nest during a check. It runs on the analysis
/// thread's stack (`driver::ANALYSIS_STACK_BYTES`), and a debug build
/// takes about 43 KB an interpreted call: this many use a third of it.
pub const DEPTH: u32 = 500;

/// Checks `project` and runs its pure tests.
#[must_use]
pub fn check_project(project: Project) -> CheckedProject {
    check_project_for(project, None)
}

/// [`check_project`] for `target`, as `driver::check_project_for`.
#[must_use]
pub fn check_project_for(
    project: Project,
    target: Option<&'static crate::layout::Target>,
) -> CheckedProject {
    let mut checked = crate::driver::check_project_for(project, target);
    run_pure_tests(&mut checked);
    checked
}

/// A `test` declaration (05 §13.08).
#[derive(Clone, Debug)]
pub struct Test {
    pub key: SymbolKey,
    /// The name as written, without its quotes.
    pub name: String,
    /// The written name's range, quotes included.
    pub range: crate::source::SourceRange,
    /// The whole declaration's range.
    pub extent: crate::source::SourceRange,
    /// Its computed effects; a test with none but `panic` is pure
    /// (05 §13.08).
    pub effects: crate::effect::EffectSet,
}

/// Every test of the project's test modules, in file order.
pub fn tests(checked: &CheckedProject) -> Vec<Test> {
    let mut found = Vec::new();
    for module in &checked.resolved.modules {
        if module.module_path.first().map(String::as_str) != Some(crate::project::TEST_MODULE) {
            continue;
        }
        for declaration in &module.ast.declarations {
            let crate::ast::DeclarationKind::Function(function) = &declaration.kind else {
                continue;
            };
            let Some((name, span)) = &function.test else {
                continue;
            };
            found.push(Test {
                key: SymbolKey {
                    module: module.module_path.clone(),
                    name: function.name.clone(),
                    kind: SymbolKind::Function,
                },
                name: name.clone(),
                range: module.source.range(*span),
                extent: module.source.range(declaration.span),
                // A test whose effects aren't known is never pure.
                effects: checked
                    .analysis
                    .effects
                    .get(&SymbolKey {
                        module: module.module_path.clone(),
                        name: function.name.clone(),
                        kind: SymbolKind::Function,
                    })
                    .copied()
                    .unwrap_or(crate::effect::EffectSet::ALL),
            });
        }
    }
    found
}

/// Runs each pure test of a project that checked with no error, within the
/// check's limits, and adds a V diagnostic for each that failed. A test
/// past a limit is left to `struck test`: it is counted, not reported.
pub(crate) fn run_pure_tests(checked: &mut CheckedProject) {
    let has_errors = checked
        .analysis
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error);
    if has_errors {
        return;
    }
    let pure: Vec<Test> = tests(checked)
        .into_iter()
        .filter(|test| {
            let mut effects = test.effects;
            effects.remove(crate::effect::Effect::Panic);
            effects.is_empty()
        })
        .collect();
    // A project with no pure test lowers nothing.
    if pure.is_empty() {
        return;
    }
    let keys: Vec<SymbolKey> = pure.iter().map(|test| test.key.clone()).collect();
    let program = crate::interp::ir::TestProgram::new(checked, &keys);
    let mut steps_left = STEPS_PER_PROJECT;
    let mut left = 0;
    let mut failures = Vec::new();
    let mut runner = Runner::new(checked, &program);
    for test in pure {
        if steps_left == 0 {
            left += 1;
            continue;
        }
        let steps = steps_left.min(STEPS_PER_TEST);
        let limits = Limits {
            steps: Some(steps),
            depth: Some(DEPTH),
            ..Limits::default()
        };
        let run = runner.run(&test.key, limits);
        steps_left -= steps - run.steps_left.unwrap_or(0);
        match run.outcome {
            Outcome::Returned(_) => {}
            Outcome::Aborted(abort) => failures.push(failure(&abort)),
            // A limit, something the interpreter can't run, or an exit,
            // which a pure test can't reach: `struck test` decides.
            Outcome::Limit(_)
            | Outcome::Unsupported(_)
            | Outcome::Fault(_)
            | Outcome::Exited(_) => left += 1,
        }
    }
    checked.tests_left = left;
    if failures.is_empty() {
        return;
    }
    for diagnostics in [
        &mut checked.analysis.diagnostics,
        &mut checked.model.diagnostics,
    ] {
        diagnostics.extend(failures.iter().cloned());
        sort_diagnostics(diagnostics);
    }
}

/// The V diagnostic of a test's abort.
fn failure(abort: &crate::interp::Abort) -> Diagnostic {
    let range = abort.range().clone();
    match abort {
        crate::interp::Abort::Assert { .. } => Diagnostic::error("V0001", abort.describe(), range),
        _ => Diagnostic::error(
            "V0002",
            format!("the test aborted: {}", abort.describe()),
            range,
        ),
    }
}

pub mod run;

#[cfg(test)]
mod tests;
