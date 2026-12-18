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
    let (root, name) = (project.path().to_owned(), test_name());
    on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "the program must check: {errors:?}");
        crate::lower::test_helpers::assert_listed_refusal(&checked, &root, &name);
        let run = run_with_inputs(&checked, "main", limits, &inputs);
        assert_pinned_run(&run, &root, &name, &format!("{limits:?} {inputs:?}"));
        run
    })
}

/// The name of the running test, which names its program in the list of
/// what lowering refuses.
fn test_name() -> String {
    std::thread::current().name().unwrap_or("?").to_owned()
}

/// The pins of the interpreter tests' runs: a line a program, the test's
/// name, a tab, the hash of its files, a tab, and its run (04 §11.01.06
/// "What it runs").
const RUN_PINS: &str = include_str!("runs.txt");

/// A run as its pin states it: what it ended with, what it printed and
/// wrote, what it destroyed and the files it changed. The steps it had
/// left and where memory first ran short are left out: they count the
/// interpreter's own work.
fn run_pin(run: &Run) -> String {
    let ended = match &run.outcome {
        Outcome::Returned(value) => format!("returns {value}"),
        Outcome::Exited(code) => format!("exits {code}"),
        Outcome::Aborted(_) => format!("aborts {}", run.report.as_deref().unwrap_or("?")),
        Outcome::Unsupported(why) => format!("unsupported {why}"),
        Outcome::Fault(why) => format!("fault {why}"),
        Outcome::Limit(limit) => format!("limit {limit:?}"),
    };
    serde_json::json!({
        "ended": ended,
        "printed": run.printed,
        "output": run.output,
        "errors": run.errors,
        "destroyed": run.destroyed,
        "changed_files": run.changed_files,
    })
    .to_string()
}

/// Checks the run of an interpreter test against its pin in `runs.txt`.
/// A pin is keyed by the test's name, its files and what it ran with.
/// `STRUCK_BLESS=1` adds the pin of a program that has none.
fn assert_pinned_run(run: &Run, root: &std::path::Path, name: &str, given: &str) {
    if !name.starts_with("interp::tests::") {
        return;
    }
    // The program's files, then the limits and inputs it ran with.
    let mut given_hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in given.bytes() {
        given_hash = (given_hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    let hash = format!(
        "{}-{given_hash:016x}",
        crate::lower::test_helpers::program_hash(root)
    );
    let got = run_pin(run);
    let pinned = RUN_PINS.lines().find_map(|line| {
        let mut parts = line.splitn(3, '\t');
        let (pinned_name, pinned_hash, pin) = (parts.next()?, parts.next()?, parts.next()?);
        (pinned_name == name && pinned_hash == hash).then_some(pin)
    });
    let line = format!("{name}\t{hash}\t{got}");
    if pinned.is_none() && std::env::var("STRUCK_BLESS").as_deref() == Ok("1") {
        use std::io::Write as _;
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/interp/tests/runs.txt");
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(format!("{line}\n").as_bytes()).unwrap();
        return;
    }
    assert!(
        pinned == Some(got.as_str()),
        "the run differs from its pin {pinned:?}: the line of src/interp/tests/runs.txt is {line:?}"
    );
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
