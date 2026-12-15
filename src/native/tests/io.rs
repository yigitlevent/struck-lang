//! `Reader`, `Writer` and their buffered and in-memory forms
//! (02 §07.06.09), natively as the interpreter runs them.

use super::*;

#[test]
fn accepts_reading_bytes_through_a_reader_natively() {
    returns_project(
        include_str!(
            "../../../tests/fixtures/conformance/io/valid/reader-over-bytes/types/main.srd"
        ),
        include_str!("../../../tests/fixtures/conformance/io/valid/reader-over-bytes/src/main.sr"),
        "4062",
    );
}

#[test]
fn accepts_writing_into_a_vec_and_a_buffered_writer_natively() {
    returns_project(
        include_str!("../../../tests/fixtures/conformance/io/valid/writer-into-vec/types/main.srd"),
        include_str!("../../../tests/fixtures/conformance/io/valid/writer-into-vec/src/main.sr"),
        "44111",
    );
}

#[test]
fn accepts_the_errors_of_a_short_input_and_a_line_not_utf8_natively() {
    returns(
        include_str!(
            "../../../tests/fixtures/conformance/io/valid/read-exact-past-the-end/src/main.sr"
        ),
        "1",
    );
    returns(
        include_str!("../../../tests/fixtures/conformance/io/valid/line-not-utf8/src/main.sr"),
        "1",
    );
}

#[test]
fn rejects_an_unflushed_buffered_writer_natively() {
    aborts(
        include_str!("../../../tests/fixtures/conformance/io/valid/unflushed-buffered-writer/src/main.sr"),
        "panic at <core>/prelude.sr: a BufferedWriter was destroyed with bytes it didn't write; call `flush` first",
    );
}

/// The run's inputs of the console fixture `name`.
fn console_inputs(name: &str) -> RunInputs {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/console/valid")
        .join(name)
        .join("inputs.json");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[test]
fn accepts_reading_console_lines_natively() {
    let project = TempProject::with_source(
        "native",
        include_str!("../../../tests/fixtures/conformance/console/valid/read-lines/src/main.sr"),
    );
    if let Some((did, _, printed)) = compare_given(&project, None, &console_inputs("read-lines")) {
        assert_eq!(did, Did::Returned("410".to_owned()), "{did:?}");
        assert_eq!(printed, ["4", "quit", "ünï", ""], "{printed:?}");
    }
}

#[test]
fn accepts_reading_console_bytes_after_a_line_natively() {
    let project = TempProject::with_source(
        "native",
        include_str!("../../../tests/fixtures/conformance/console/valid/read-bytes/src/main.sr"),
    );
    if let Some((did, _, _)) = compare_given(&project, None, &console_inputs("read-bytes")) {
        assert_eq!(did, Did::Returned("51510".to_owned()), "{did:?}");
    }
}

// The comparison checks standard output and standard error too.
#[test]
fn accepts_standard_output_and_error_natively() {
    let project = TempProject::with_source(
        "native",
        include_str!(
            "../../../tests/fixtures/conformance/console/valid/standard-error/src/main.sr"
        ),
    );
    if let Some((did, _, printed)) = compare_given(&project, None, &RunInputs::default()) {
        assert_eq!(did, Did::Returned("111".to_owned()), "{did:?}");
        assert_eq!(printed, ["done"], "{printed:?}");
    }
}

/// A program `struck build` makes writes `Console.error` to standard error
/// and its output, `print` and the `Writer` alike, to standard output, in
/// the order it wrote them; standard input is what it is sent.
#[test]
fn accepts_standard_error_apart_from_standard_output_of_a_standalone_program() {
    if !clang_available() {
        return;
    }
    let source = "let main(): i32 {\
                    let name = Console.readLine() |> Result.unwrapOr(String.new());\
                    Console.error(\"bad input\");\
                    let mut out = BufferedWriter.new(Console.output());\
                    let wrote = match (out.writeAll([104u8, 105u8, 32u8])) {\
                      | Result.Ok ok => { 0 } | Result.Err err => { 1 }\
                    };\
                    let flushed = match (out.flush()) { | Result.Ok ok => { 0 } | Result.Err err => { 1 } };\
                    print(name);\
                    return wrote + flushed;\
                  }";
    let project = TempProject::with_source("native-console", source);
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
    let mut child = std::process::Command::new(&exe)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"ada\n").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "hi ada\n",
        "{output:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "bad input\n",
        "{output:?}"
    );
}
