use super::*;
use crate::driver::{check_project, on_large_stack};
use crate::interp::inputs::RunInputs;
use crate::project::load_project;
use crate::test_support::{TempProject, GUARD_SCHEMA, GUARD_SOURCE};

mod alloc;
mod basics;
mod closure;
mod collections;
mod derived;
mod destructor;
mod inputs;
mod limits;
mod literals;
mod modes;
mod sequences;
mod tables;
mod testing;
mod threads;
mod traits;
mod try_operator;

/// Checks a project of a schema and a code module and runs its `main`.
fn run_main(types: &str, source: &str) -> Run {
    run_project(&TempProject::with_files("interp", types, source))
}

/// Checks a project and runs its `main`.
fn run_project(project: &TempProject) -> Run {
    run_project_with(project, Limits::default())
}

/// [`run_project`] within `limits`.
fn run_project_with(project: &TempProject, limits: Limits) -> Run {
    run_project_given(project, limits, &RunInputs::default())
}

/// [`run_project_with`], the run given `inputs` (04 §11.01.06 "Run inputs").
fn run_project_given(project: &TempProject, limits: Limits, inputs: &RunInputs) -> Run {
    let inputs = inputs.clone();
    let loaded = load_project(project.path()).unwrap();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "the program must check: {errors:?}");
        run_with_inputs(&checked, "main", limits, &inputs)
    })
}

/// What `main` returned, rendered.
pub(super) fn returns(types: &str, source: &str) -> String {
    let run = run_main(types, source);
    match &run.outcome {
        Outcome::Returned(value) => value.clone(),
        other => panic!("expected a return, got {other:?}"),
    }
}

/// The abort `main` ended with, and the report the hook recorded for it.
fn aborts(types: &str, source: &str) -> (Abort, String) {
    let run = run_main(types, source);
    match (run.outcome, run.report) {
        (Outcome::Aborted(abort), Some(report)) => (abort, report),
        (other, report) => panic!("expected an abort with a report, got {other:?} {report:?}"),
    }
}

/// Runs `main` with `Guard` declared and gives the destruction log.
fn drops(schema: &str, source: &str) -> (Outcome, Vec<String>) {
    let run = run_main(
        &format!("{GUARD_SCHEMA}{schema}"),
        &format!("{GUARD_SOURCE}{source}"),
    );
    (run.outcome, run.destroyed)
}

/// Runs `main` with an allocation budget: at most `budget` live
/// allocations, as a test or a fixture's `run` sets it.
fn run_with_budget(types: &str, source: &str, budget: usize) -> Run {
    run_project_with(
        &TempProject::with_files("interp", types, source),
        Limits {
            budget: Some(budget),
            ..Limits::default()
        },
    )
}

// ----- tables (02 §07.02) ------------------------------

const TABLES: &str = "type Vec2 = { x: i32; y: i32; } impl Vec2 = { when Copy; }\
     @handles table Player { id: i32; position: Vec2; health: i32; }\
     table Particle { @flatten position: Vec2; mass: i32; }";

// ----- table mutation (02 §07.04) ----------------------

const TABLE_IDS: &str = "let id(found: Option<Row<Player>>): i32 {\
       return match (found) { Some { value: r } => { r.id } None => { 0 } };\
     }\
     let make(n: i32): Player { return Player { id: n; position: Vec2 { x: n; y: 0; }; health: n * 10; }; }";
