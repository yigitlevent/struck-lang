//! The process's arguments, environment and end (02 §07.06.10), natively
//! as the interpreter runs them.

use super::*;

/// The run's inputs of the conformance fixture `dir`.
fn fixture_inputs(dir: &str) -> RunInputs {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance")
        .join(dir)
        .join("inputs.json");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn accepts_the_arguments_and_environment_natively() {
    let dir = "process/valid/arguments-and-environment";
    let project = TempProject::with_source(
        "native",
        include_str!(
            "../../../tests/fixtures/conformance/process/valid/arguments-and-environment/src/main.sr"
        ),
    );
    if let Some((did, _, printed)) = compare_given(&project, None, &fixture_inputs(dir)) {
        assert_eq!(did, Did::Returned("1100".to_owned()), "{did:?}");
        assert_eq!(printed, ["--fast"], "{printed:?}");
    }
}

#[test]
fn accepts_the_program_name_as_the_first_argument_natively() {
    let project = TempProject::new("native");
    project.write("struck.json", r#"{ "name": "orbits", "version": "0.1.0" }"#);
    project.write(
        "src/main.sr",
        "let main(): usize { let arguments = Process.args(); return String.len(arguments[0]); }",
    );
    if let Some((did, _, _)) = compare_given(&project, None, &RunInputs::default()) {
        assert_eq!(did, Did::Returned("6".to_owned()), "{did:?}");
    }
}

/// The harness passes the clock and the seed as `STRUCK_` variables; a
/// harness build hides them, so `Env.get` sees what the interpreter sees.
#[test]
fn accepts_the_harness_variables_hidden_natively() {
    returns(
        "let main(): i32 {\
           return match (Env.get(\"STRUCK_CLOCK\")) { Option.Some some => { 1 } Option.None => { 0 } };\
         }",
        "0",
    );
}

#[test]
fn accepts_an_exit_that_writes_what_was_printed_natively() {
    let project = TempProject::with_files(
        "native",
        include_str!(
            "../../../tests/fixtures/conformance/process/valid/exit-runs-no-destructors/types/main.srd"
        ),
        include_str!(
            "../../../tests/fixtures/conformance/process/valid/exit-runs-no-destructors/src/main.sr"
        ),
    );
    if let Some((did, destroyed, printed)) = compare_given(&project, None, &RunInputs::default()) {
        assert_eq!(did, Did::Exited(4), "{did:?}");
        assert_eq!(printed, ["stopping"], "{printed:?}");
        assert!(destroyed.is_empty(), "{destroyed:?}");
    }
}

/// `Random.fromEntropy` in a harness build reads the run's `entropy`
/// input, as the interpreter does (04 §11.01.06 "Run inputs").
#[test]
fn accepts_entropy_from_the_run_input_natively() {
    let dir = "random/valid/entropy-from-the-run-input";
    let project = TempProject::with_source(
        "native",
        include_str!(
            "../../../tests/fixtures/conformance/random/valid/entropy-from-the-run-input/src/main.sr"
        ),
    );
    let inputs = fixture_inputs(dir);
    assert_eq!(inputs.entropy, 7, "{inputs:?}");
    let given = compare_given(&project, None, &inputs);
    let seeded = compare_given(&project, None, &RunInputs::default());
    if let (Some((given, ..)), Some((seeded, ..))) = (given, seeded) {
        assert_ne!(given, seeded, "seeds 7 and 0 gave the same number");
    }
}

/// A standalone program reads the system's entropy: two runs give
/// different numbers (02 §07.06.13).
#[test]
fn accepts_different_entropy_in_two_runs_of_a_standalone_program() {
    if !clang_available() {
        return;
    }
    let source = "let main(): i32 { let mut random = Random.fromEntropy(); \
                  let bits = random.next(); let line: String = \"{bits}\"; \
                  print(line); return 0; }";
    let project = TempProject::with_source("native-entropy", source);
    let loaded = load_project(project.path()).unwrap();
    let exe = project.path().join("program");
    let options = BuildOptions {
        standalone: true,
        ..BuildOptions::default()
    };
    let built = on_large_stack({
        let exe = exe.clone();
        move || build_for(&check_project(loaded), Some("main"), &options, &exe)
    });
    built.unwrap_or_else(|error| panic!("{error}"));
    let run = || std::process::Command::new(&exe).output().unwrap().stdout;
    let (first, second) = (run(), run());
    assert!(!first.is_empty(), "printed nothing");
    assert_ne!(
        first,
        second,
        "two runs gave {:?}",
        String::from_utf8_lossy(&first)
    );
}

/// A program `struck build` makes exits with `main`'s value, or with the
/// code `Process.exit` gives, writing what it printed first.
#[test]
fn accepts_main_and_exit_as_the_exit_status_of_a_standalone_program() {
    if !clang_available() {
        return;
    }
    let cases = [
        ("let main(): i32 { return 3; }", 3, ""),
        (
            "let main(): i32 { print(\"before\"); Process.exit(4); }",
            4,
            "before\n",
        ),
    ];
    for (source, status, stdout) in cases {
        let project = TempProject::with_source("native-status", source);
        let loaded = load_project(project.path()).unwrap();
        let exe = project.path().join("program");
        let options = BuildOptions {
            standalone: true,
            ..BuildOptions::default()
        };
        let built = on_large_stack({
            let exe = exe.clone();
            move || build_for(&check_project(loaded), Some("main"), &options, &exe)
        });
        built.unwrap_or_else(|error| panic!("{source}: {error}"));
        let output = std::process::Command::new(&exe).output().unwrap();
        assert_eq!(output.status.code(), Some(status), "{source}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), stdout, "{source}");
    }
}
