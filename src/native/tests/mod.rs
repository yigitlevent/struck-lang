//! The comparison harness: each program runs in
//! the reference interpreter and natively, at `-O0` and `-O2`, and must
//! return the same value or abort with the same report. Without `clang`
//! the native half is skipped with a note.

use super::*;
use crate::driver::{check_project, on_large_stack};
use crate::interp::inputs::RunInputs;
use crate::interp::{run_with, run_with_inputs, Limits, Outcome};
use crate::project::load_project;
use crate::test_support::{TempProject, GUARD_SCHEMA, GUARD_SOURCE};

// ----- The Struck-versus-Rust suite ----------------------------

use super::test_helpers::{benchmark_root, build_both, measure, Benchmark};

mod alloc;
mod atomics;
mod basics;
mod closure;
mod collections;
mod derived;
mod destructor;
mod encoding;
mod ffi_tables;
mod generic;
mod io;
mod literals;
mod loops;
mod nominal;
mod parallel;
mod pattern;
mod performance;
mod pipelines;
mod pointers;
mod sequences;
mod shared;
mod show;
mod tables;
mod threads;
mod traits;
mod try_operator;

/// What one run did, as text both sides can produce.
#[derive(Debug, PartialEq)]
enum Did {
    Returned(String),
    Aborted(String),
}

/// What a run did, and each value its destructors saw, in order.
type Ran = (Did, Vec<String>);

/// What one run did, printed and destroyed.
#[derive(Debug)]
struct Seen<'a> {
    did: &'a Did,
    printed: &'a [String],
    destroyed: &'a [String],
}

/// Whether `got` is what a build may do for a run that did `expected`
/// (02 §06.03). Exactly the same, unless `short` is how much `expected` had
/// printed and destroyed when an allocation first found the budget full,
/// and the build ran allocation elimination: then the build may go
/// another way from there (a `try` form may succeed, an abort may come
/// later or not at all), having printed and destroyed the same until then.
fn same_within_memory(
    expected: &Seen,
    got: &Seen,
    short: Option<(usize, usize)>,
) -> Result<(), String> {
    if let Some((printed, destroyed)) = short {
        if !got.printed.starts_with(&expected.printed[..printed]) {
            return Err(format!(
                "printed {:?}, not after {:?}",
                got.printed,
                &expected.printed[..printed]
            ));
        }
        if !got.destroyed.starts_with(&expected.destroyed[..destroyed]) {
            return Err(format!(
                "destroyed {:?}, not after {:?}",
                got.destroyed,
                &expected.destroyed[..destroyed]
            ));
        }
        return Ok(());
    }
    if got.did != expected.did {
        return Err(format!("did {:?}, not {:?}", got.did, expected.did));
    }
    if got.printed != expected.printed {
        return Err(format!(
            "printed {:?}, not {:?}",
            got.printed, expected.printed
        ));
    }
    if got.destroyed != expected.destroyed {
        return Err(format!(
            "destroyed {:?}, not {:?}",
            got.destroyed, expected.destroyed
        ));
    }
    Ok(())
}

/// Runs `main` of the project in the interpreter and natively at each
/// level and returns the interpreter's result and destruction log, after
/// checking that every native run did the same. `None` when `clang` is
/// missing.
fn compare_project(project: &TempProject) -> Option<Ran> {
    compare_within(project, None)
}

/// [`compare_project`] with at most `budget` allocations live at once on
/// both sides.
fn compare_within(project: &TempProject, budget: Option<usize>) -> Option<Ran> {
    compare_printing(project, budget).map(|(did, destroyed, _)| (did, destroyed))
}

/// [`compare_within`] that also gives the lines the interpreter printed.
fn compare_printing(
    project: &TempProject,
    budget: Option<usize>,
) -> Option<(Did, Vec<String>, Vec<String>)> {
    compare_given(project, budget, &RunInputs::default())
}

/// What a native run is given for the interpreter's `inputs`: the lines
/// on standard input, the files in its folder, the arguments and the
/// variables, and the clock and the entropy seed as `STRUCK_CLOCK`
/// (`start,step`) and `STRUCK_ENTROPY`, which only a harness build reads
/// (04 §11.01.06 "Run inputs").
fn process_inputs(inputs: &RunInputs) -> ProcessInputs {
    let mut environment: Vec<(String, String)> = inputs
        .environment
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    environment.push((
        "STRUCK_CLOCK".to_owned(),
        format!("{},{}", inputs.clock.start, inputs.clock.step),
    ));
    environment.push(("STRUCK_ENTROPY".to_owned(), inputs.entropy.to_string()));
    ProcessInputs {
        stdin: inputs
            .lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect(),
        files: inputs
            .files
            .iter()
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect(),
        arguments: inputs.arguments.clone(),
        environment,
    }
}

/// [`compare_printing`], both runs given `inputs`.
fn compare_given(
    project: &TempProject,
    budget: Option<usize>,
    inputs: &RunInputs,
) -> Option<(Did, Vec<String>, Vec<String>)> {
    let inputs = inputs.clone();
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return None;
    }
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
        // The two move analyses agree on every local both drop.
        if let Ok(program) = crate::lower::lower(&checked, "main") {
            let differences = crate::lower::crosscheck::drop_disagreements(&checked, &program);
            assert!(
                differences.is_empty(),
                "the ownership pass and drop elaboration disagree: {differences:#?}"
            );
        }
        let run = run_with_inputs(
            &checked,
            "main",
            Limits {
                budget,
                ..Limits::default()
            },
            &inputs,
        );
        let expected = match (&run.outcome, &run.report) {
            (Outcome::Returned(value), _) => Did::Returned(value.clone()),
            (Outcome::Aborted(_), Some(report)) => Did::Aborted(report.clone()),
            (other, _) => panic!("the interpreter must run the program: {other:?}"),
        };
        for level in ["-O0", "-O2"] {
            let native =
                build_and_run_given(&checked, "main", level, budget, &process_inputs(&inputs))
                    .unwrap_or_else(|error| panic!("{level}: {error}"));
            let got = match (native.returned(), native.report()) {
                (Some(value), _) => Did::Returned(value),
                (_, Some(report)) => Did::Aborted(report.to_owned()),
                _ => panic!("{level}: the program neither returned nor aborted: {native:?}"),
            };
            let short = run
                .short_of_memory
                .filter(|_| crate::opt::Passes::for_level(level).elide);
            let (printed, destroyed) = (native.printed(), native.destroyed());
            let checked = same_within_memory(
                &Seen {
                    did: &expected,
                    printed: &run.printed,
                    destroyed: &run.destroyed,
                },
                &Seen {
                    did: &got,
                    printed: &printed,
                    destroyed: &destroyed,
                },
                short,
            );
            if let Err(why) = checked {
                panic!("{level}: native and interpreted runs differ: {why}; {native:?}");
            }
        }
        Some((expected, run.destroyed, run.printed))
    })
}

fn compare(source: &str) -> Option<Ran> {
    compare_project(&TempProject::with_source("native", source))
}

fn returns(source: &str, value: &str) {
    if let Some((did, _)) = compare(source) {
        assert_eq!(did, Did::Returned(value.to_owned()), "{did:?}");
    }
}

fn returns_project(schema: &str, source: &str, value: &str) {
    if let Some((did, _)) = compare_project(&TempProject::with_files("native", schema, source)) {
        assert_eq!(did, Did::Returned(value.to_owned()), "{did:?}");
    }
}

/// Runs `main` with the given schema and checks the lines it prints, the
/// same natively and interpreted.
fn prints_project(schema: &str, source: &str, lines: &[&str]) {
    let project = TempProject::with_files("native", schema, source);
    if let Some((_, _, printed)) = compare_printing(&project, None) {
        assert_eq!(printed, lines, "{printed:?}");
    }
}

fn prints(source: &str, lines: &[&str]) {
    prints_project("", source, lines);
}

fn aborts(source: &str, report: &str) {
    if let Some((did, _)) = compare(source) {
        assert_eq!(did, Did::Aborted(report.to_owned()), "{did:?}");
    }
}

/// Runs `main` with `Guard` and the given schema, natively and
/// interpreted, and gives what it did and the destruction log.
fn drops(schema: &str, source: &str) -> Option<Ran> {
    compare_project(&TempProject::with_files(
        "native",
        &format!("{GUARD_SCHEMA}{schema}"),
        &format!("{GUARD_SOURCE}{source}"),
    ))
}

/// [`drops`], checking the result and the log.
fn logs(schema: &str, source: &str, value: &str, log: &[&str]) {
    if let Some((did, destroyed)) = drops(schema, source) {
        assert_eq!(did, Did::Returned(value.to_owned()), "{did:?}");
        assert_eq!(destroyed, log, "{destroyed:?}");
    }
}

// ----- C linking ----------------------------------------------

/// Builds `main` at each level with `link` (its C files written into
/// the project first); each level's value, or the first error. `None`
/// when `clang` is missing. Before the build, `c` may read the checked
/// project, to write the C source from its layout facts.
fn linked(
    project: &TempProject,
    link: impl Fn(&crate::driver::CheckedProject) -> Link + Send + 'static,
) -> Option<Result<Vec<String>, NativeError>> {
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return None;
    }
    let loaded = load_project(project.path()).unwrap();
    Some(on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "the program must check: {errors:?}");
        let link = link(&checked);
        let mut values = Vec::new();
        for level in ["-O0", "-O2"] {
            let native = build_and_run_linked(&checked, "main", level, None, &link)?;
            values.push(
                native
                    .returned()
                    .unwrap_or_else(|| panic!("{level}: the program must return: {native:?}")),
            );
        }
        Ok(values)
    }))
}

/// The layout facts of the record `name` of module `main`.
fn record_facts(checked: &crate::driver::CheckedProject, name: &str) -> crate::layout::LayoutFacts {
    let table = crate::layout::type_table(&checked.resolved, &checked.analysis.types);
    let key = crate::resolver::SymbolKey {
        module: vec!["main".to_owned()],
        name: name.to_owned(),
        kind: crate::resolver::SymbolKind::Type,
    };
    crate::layout::type_layout(&crate::typecheck::Type::Named(key, Vec::new()), &table).unwrap()
}

/// Whether `tool` runs (`tool --version`).
fn tool_available(tool: &str) -> bool {
    std::process::Command::new(tool)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}
