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
mod bits;
mod closure;
mod collections;
mod derived;
mod destructor;
mod encoding;
mod ffi_tables;
mod files;
mod generic;
mod io;
mod json;
mod literals;
mod loops;
mod maps;
mod math;
mod nominal;
mod packages;
mod parallel;
mod pattern;
mod performance;
mod pipelines;
mod pointers;
mod process;
mod program_cache;
mod runtime_object;
mod sequences;
mod shared;
mod show;
mod tables;
mod targets;
mod text;
mod threads;
mod traits;
mod try_operator;

/// What one run did, as text both sides can produce.
#[derive(Debug, PartialEq)]
enum Did {
    Returned(String),
    Aborted(String),
    Exited(i32),
}

impl Did {
    /// What the interpreter's run did; it must have run to an end.
    fn of_run(run: &crate::interp::Run) -> Did {
        match (&run.outcome, &run.report) {
            (Outcome::Returned(value), _) => Did::Returned(value.clone()),
            (Outcome::Aborted(_), Some(report)) => Did::Aborted(report.clone()),
            (Outcome::Exited(code), _) => Did::Exited(*code),
            (other, _) => panic!("the interpreter must run the program: {other:?}"),
        }
    }

    /// What a native run did, or `None` when it did none of the three.
    fn of_native(native: &crate::native::NativeRun) -> Option<Did> {
        if let Some(value) = native.returned() {
            return Some(Did::Returned(value));
        }
        if let Some(report) = native.report() {
            return Some(Did::Aborted(report.to_owned()));
        }
        native.exited().map(Did::Exited)
    }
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
/// Runs the conformance fixture at `fixture` (`maps/valid/<name>`) both
/// ways and checks what `main` returns.
fn returns_fixture(fixture: &str, value: &str) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance")
        .join(fixture);
    let types = std::fs::read_to_string(root.join("types/main.srd")).unwrap_or_default();
    let source = std::fs::read_to_string(root.join("src/main.sr")).unwrap();
    let project = TempProject::with_files("native", &types, &source);
    if let Some((did, _)) = compare_project(&project) {
        assert_eq!(did, Did::Returned(value.to_owned()), "{fixture}: {did:?}");
    }
}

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

/// The text of `STRUCK_PROCESSES`: a line an entry, with the program, the
/// arguments (each `x` and its bytes), the output and the error as
/// hexadecimal text, then `e` and the exit code or `s` and the signal.
fn processes_text(inputs: &RunInputs) -> String {
    let hex = |text: &str| -> String { text.bytes().map(|byte| format!("{byte:02x}")).collect() };
    inputs
        .processes
        .iter()
        .map(|entry| {
            let arguments: String = entry
                .arguments
                .iter()
                .map(|argument| format!("x{}", hex(argument)))
                .collect();
            let ending = match entry.signal {
                Some(signal) => format!("s{signal}"),
                None => format!("e{}", entry.exit),
            };
            format!(
                "{} {} {} {} {}",
                hex(&entry.program),
                arguments,
                hex(&entry.stdout),
                hex(&entry.stderr),
                ending
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a native run is given for the interpreter's `inputs`: the lines
/// on standard input, the files in its folder, the arguments and the
/// variables, the clock and the entropy seed as `STRUCK_CLOCK`
/// (`start,step`) and `STRUCK_ENTROPY`, and the hosts as `STRUCK_HOSTS` (a
/// line a host: its name, then its addresses) and the scripted programs as
/// `STRUCK_PROCESSES`, which only a harness build reads (04 §11.01.06 "Run
/// inputs").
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
    let hosts: Vec<String> = inputs
        .hosts
        .iter()
        .map(|(name, addresses)| {
            std::iter::once(name.as_str())
                .chain(addresses.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    environment.push(("STRUCK_HOSTS".to_owned(), hosts.join("\n")));
    environment.push(("STRUCK_PROCESSES".to_owned(), processes_text(inputs)));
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
        program: None,
        target: None,
    }
}

/// Runs each conformance fixture of `concern` that pins a run, at least
/// `at_least` of them, natively and in the interpreter with its run inputs
/// (04 §11.01.06), and checks both against the pinned result.
fn compare_concern(concern: &str, at_least: usize) {
    compare_pinned_runs(Some(concern), None, at_least);
}

/// Runs each conformance fixture that pins a run, of `concern` or of every
/// concern, at least `at_least` of them, built for `target` (this
/// machine's when `None`) and in the interpreter with its run inputs
/// (04 §11.01.06): the two must agree, and a pinned value is what both
/// return.
fn compare_pinned_runs(
    concern: Option<&str>,
    target: Option<&'static crate::layout::Target>,
    at_least: usize,
) {
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    let fixtures: Vec<&serde_json::Value> = manifest["projects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|fixture| {
            fixture["run"].is_object()
                && concern.is_none_or(|concern| fixture["concern"] == concern)
        })
        .collect();
    assert!(
        fixtures.len() >= at_least,
        "the {concern:?} fixtures: {}",
        fixtures.len()
    );
    crate::test_support::for_each_fixture(
        &fixtures,
        |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
        |fixture| {
            let dir = root.join(
                fixture["source"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("tests/fixtures/conformance/")
                    .trim_end_matches("/src/main.sr"),
            );
            let inputs: RunInputs = std::fs::read_to_string(dir.join("inputs.json"))
                .map(|text| serde_json::from_str(&text).unwrap())
                .unwrap_or_default();
            let budget = fixture["run"]["budget"]
                .as_u64()
                .map(|budget| budget as usize);
            let loaded = load_project(&dir).unwrap();
            let ran = on_large_stack(move || {
                compare_checked_on(&check_project(loaded), budget, &inputs, target)
            });
            let pinned = fixture["run"]["returns"].as_str();
            if let (Some((did, _, _)), Some(pinned)) = (ran, pinned) {
                assert_eq!(did, Did::Returned(pinned.to_owned()), "{}", fixture["id"]);
            }
        },
    );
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
    on_large_stack(move || compare_checked(&check_project(loaded), budget, &inputs))
}

/// [`compare_given`] for a project checked already, on a large stack.
fn compare_checked(
    checked: &CheckedProject,
    budget: Option<usize>,
    inputs: &RunInputs,
) -> Option<(Did, Vec<String>, Vec<String>)> {
    compare_checked_on(checked, budget, inputs, None)
}

/// [`compare_checked`] built for `target`, under its emulator when it isn't
/// this machine's; this machine's when `None`.
fn compare_checked_on(
    checked: &CheckedProject,
    budget: Option<usize>,
    inputs: &RunInputs,
    target: Option<&'static crate::layout::Target>,
) -> Option<(Did, Vec<String>, Vec<String>)> {
    let errors: Vec<_> = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "the program must check: {errors:?}");
    // The two move analyses agree on every local both drop.
    if let Ok(program) = crate::lower::lower(checked, "main") {
        let differences = crate::lower::crosscheck::drop_disagreements(checked, &program);
        assert!(
            differences.is_empty(),
            "the ownership pass and drop elaboration disagree: {differences:#?}"
        );
    }
    let run = run_with_inputs(
        checked,
        "main",
        Limits {
            budget,
            ..Limits::default()
        },
        inputs,
    );
    let expected = Did::of_run(&run);
    let mut given = process_inputs(inputs);
    given.program = Some(checked.program_name());
    given.target = target;
    for level in ["-O0", "-O2"] {
        let native = build_and_run_given(checked, "main", level, budget, &given)
            .unwrap_or_else(|error| panic!("{level}: {error}"));
        let got = Did::of_native(&native).unwrap_or_else(|| {
            panic!("{level}: the program neither returned, aborted nor exited: {native:?}")
        });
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
        assert_eq!(native.output(), run.output, "{level}: standard output");
        assert_eq!(native.errors(), run.errors, "{level}: standard error");
        assert_eq!(
            native.changed_files, run.changed_files,
            "{level}: the files the run made or changed"
        );
    }
    // The Struck compiler of `compiler/` gives this program the same LLVM
    // text, so `clang` builds it the same (04 §11.01.01).
    let root = &checked.project.root;
    let text = crate::stage::llvm_text(root);
    if let Some(failure) = crate::driver::stage_compare::struck_difference("llvm", root, &text) {
        panic!("the Struck LLVM text differs: {failure}");
    }
    Some((expected, run.destroyed, run.printed))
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
