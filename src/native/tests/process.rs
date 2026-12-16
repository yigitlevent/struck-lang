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

mod sweep {
    use super::*;

    /// A harness build answers a start from the run's `processes` as the
    /// interpreter does (02 §07.06.24).
    #[test]
    fn accepts_each_process_fixture_natively() {
        compare_concern("process", 3);
    }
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

/// Builds `source` as a standalone program (`struck build`), which starts
/// real processes (02 §07.06.24), runs it and gives its exit code and what
/// it printed.
fn run_standalone(source: &str) -> Option<(i32, String)> {
    if !clang_available() {
        return None;
    }
    let project = TempProject::with_source("native-children", source);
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
    Some((
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

/// The helper of the programs below: the text a child wrote.
const TEXT: &str =
    "let text(move bytes: Vec<u8>): String { return String.fromUtf8Lossy(bytes); }\n";

#[test]
fn accepts_a_real_program_run_and_its_output_read_by_a_standalone_program() {
    let source = format!(
        "{TEXT}
         let main(): i32 {{
           return match (Command.new(\"echo\").arg(\"hi\").output()) {{
             | Result.Ok done => {{
                 if (done.value.status.success() && text(move done.value.stdout) == \"hi\\n\") {{ 0 }} else {{ 1 }}
               }}
             | Result.Err err => {{ 2 }}
           }};
         }}"
    );
    if let Some((code, _)) = run_standalone(&source) {
        assert_eq!(code, 0, "echo hi did not give `hi` and success");
    }
}

#[test]
fn accepts_the_exit_code_of_a_real_program_in_a_standalone_program() {
    let source = "let main(): i32 {
           return match (Command.new(\"sh\").arg(\"-c\").arg(\"exit 3\").status()) {
             | Result.Ok done => { if (done.value == ExitStatus.Exited { code: 3 }) { 0 } else { 1 } }
             | Result.Err err => { 2 }
           };
         }";
    if let Some((code, _)) = run_standalone(source) {
        assert_eq!(code, 0);
    }
}

#[test]
fn accepts_a_program_that_is_not_found_as_not_found_in_a_standalone_program() {
    let source = "let main(): i32 {
           let first = match (Command.new(\"struck-no-such-program\").status()) {
             | Result.Ok done => { false }
             | Result.Err err => { err.error == IoError.NotFound }
           };
           let second = match (Command.new(\"./struck-no-such-program\").output()) {
             | Result.Ok done => { false }
             | Result.Err err => { err.error == IoError.NotFound }
           };
           if (first && second) { return 0; }
           return 1;
         }";
    if let Some((code, _)) = run_standalone(source) {
        assert_eq!(code, 0, "a program that isn't there did not give NotFound");
    }
}

#[test]
fn accepts_variables_and_a_folder_given_to_a_real_program() {
    let source = format!(
        "{TEXT}
         let main(): i32 {{
           let command = Command.new(\"sh\").arg(\"-c\").arg(\"echo $STRUCK_CHILD_VALUE; pwd\")
             .env(\"STRUCK_CHILD_VALUE\", \"set\").folder(\"/\");
           return match (command.output()) {{
             | Result.Ok done => {{ if (text(move done.value.stdout) == \"set\\n/\\n\") {{ 0 }} else {{ 1 }} }}
             | Result.Err err => {{ 2 }}
           }};
         }}"
    );
    if let Some((code, _)) = run_standalone(&source) {
        assert_eq!(code, 0);
    }
}

/// A program is started with all three streams piped: what is written to
/// its input comes back through its output once the input is closed.
#[test]
fn accepts_a_pipe_written_to_a_real_program_and_read_back() {
    let source = format!(
        "{TEXT}
         let main(): i32 {{
           let mut child = match (Command.new(\"cat\").spawn()) {{
             | Result.Ok started => {{ started.value }}
             | Result.Err err => {{ return 2; }}
           }};
           match (child.takeInput()) {{
             | Option.Some taken => {{
                 let mut input = taken.value;
                 let mut data: Vec<u8> = Vec.new();
                 Vec.push(mut data, 97u8);
                 Vec.push(mut data, 98u8);
                 Vec.push(mut data, 99u8);
                 let _ = input.writeAll(data);
               }}
             | Option.None => {{ return 3; }}
           }};
           let mut bytes: Vec<u8> = Vec.new();
           match (child.takeOutput()) {{
             | Option.Some taken => {{
                 let mut output = taken.value;
                 let _ = output.readAll(mut bytes);
               }}
             | Option.None => {{ return 4; }}
           }};
           let ended = child.wait();
           return match (ended) {{
             | Result.Ok status => {{ if (status.value.success() && text(move bytes) == \"abc\") {{ 0 }} else {{ 1 }} }}
             | Result.Err err => {{ 5 }}
           }};
         }}"
    );
    if let Some((code, _)) = run_standalone(&source) {
        assert_eq!(code, 0);
    }
}

/// A program starts itself through `Process.executable()` with an argument
/// and reads what the child printed.
#[test]
fn accepts_a_program_that_starts_itself_through_its_own_path() {
    let source = format!(
        "{TEXT}
         let main(): i32 {{
           if (Vec.len(Process.args()) > 1) {{
             print(\"from the child\");
             return 0;
           }}
           let path = match (Process.executable()) {{
             | Result.Ok found => {{ found.value }}
             | Result.Err err => {{ return 2; }}
           }};
           return match (Command.new(path.text).arg(\"worker\").output()) {{
             | Result.Ok done => {{
                 if (text(move done.value.stdout) == \"from the child\\n\") {{ 0 }} else {{ 1 }}
               }}
             | Result.Err err => {{ 3 }}
           }};
         }}"
    );
    if let Some((code, _)) = run_standalone(&source) {
        assert_eq!(code, 0, "the child's answer was not read");
    }
}

/// A child that panics ends the way a Struck program ends after a panic:
/// the parent reads that as its status.
#[test]
fn accepts_the_status_of_a_child_that_panics() {
    let source = "let main(): i32 {
           if (Vec.len(Process.args()) > 1) { panic(\"boom\"); }
           let path = match (Process.executable()) {
             | Result.Ok found => { found.value }
             | Result.Err err => { return 2; }
           };
           return match (Command.new(path.text).arg(\"worker\").output()) {
             | Result.Ok done => {
                 match (done.value.status) {
                   | ExitStatus.Exited exited => { exited.code }
                   | ExitStatus.Signaled signaled => { 128 + signaled.signal }
                 }
               }
             | Result.Err err => { 3 }
           };
         }";
    if let Some((code, _)) = run_standalone(source) {
        assert_eq!(code, 101, "a panic ends the child with exit code 101");
    }
}

/// `kill` ends a child with `SIGKILL`, and `wait` says so.
#[test]
fn accepts_a_child_killed_and_waited_for_as_signal_nine() {
    let source = "let main(): i32 {
           let mut child = match (Command.new(\"sleep\").arg(\"10\").spawn()) {
             | Result.Ok started => { started.value }
             | Result.Err err => { return 2; }
           };
           let _ = child.kill();
           return match (child.wait()) {
             | Result.Ok status => { if (status.value == ExitStatus.Signaled { signal: 9 }) { 0 } else { 1 } }
             | Result.Err err => { 3 }
           };
         }";
    let started = std::time::Instant::now();
    if let Some((code, _)) = run_standalone(source) {
        assert_eq!(code, 0, "the killed child did not end by signal 9");
        assert!(started.elapsed().as_secs() < 9, "kill waited for the child");
    }
}
