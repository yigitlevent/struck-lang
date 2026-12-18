//! The `struck` command line. `tests/all/jsonrpc_stdio.rs`
//! covers the `--stdio` server in depth; these tests pin the flags.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn struck(args: &[&str]) -> Output {
    Command::new(common::struck_binary())
        .args(args)
        .output()
        .expect("the struck binary runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn accepts_version_flags_with_the_pinned_output() {
    for flag in ["--version", "-V"] {
        let output = struck(&[flag]);
        assert!(output.status.success(), "{flag} exits 0 {output:?}");
        assert_eq!(
            text(&output.stdout),
            format!("struck {}\n", struck_lang::VERSION),
            "{flag} prints the version alone"
        );
        assert!(
            output.stderr.is_empty(),
            "{flag} writes no stderr {output:?}"
        );
    }
}

#[test]
fn accepts_help_listing_the_commands_and_flags() {
    for flag in ["--help", "-h"] {
        let output = struck(&[flag]);
        assert!(output.status.success(), "{flag} exits 0 {output:?}");
        let help = text(&output.stdout);
        for expected in [
            "Usage: struck",
            "check",
            "explain",
            "fmt",
            "--stdio",
            "--lsp",
            "--version",
            "--help",
        ] {
            assert!(help.contains(expected), "{flag} lists {expected}: {help}");
        }
    }
}

#[test]
fn rejects_unknown_or_missing_arguments_with_exit_2() {
    for args in [
        &[][..],
        &["--bogus"],
        &["--version", "extra"],
        &["--version", "--stdio"],
        &["--version", "--lsp"],
        &["--lsp", "--stdio"],
        &["--lsp", "check"],
        &["nothing"],
    ] {
        let output = struck(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?} is a usage error {output:?}"
        );
        assert!(
            text(&output.stderr).contains("Usage: struck"),
            "{args:?} prints the usage on stderr {output:?}"
        );
        assert!(
            output.stdout.is_empty(),
            "{args:?} writes no stdout {output:?}"
        );
    }
}

#[test]
fn accepts_an_sai_initialize_over_stdio() {
    let root = std::env::temp_dir().join(format!("struck-cli-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).expect("project folder");
    std::fs::write(root.join("src/main.sr"), "let main() { }").expect("source");
    let mut child = Command::new(common::struck_binary())
        .arg("--stdio")
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the server starts");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(
            br#"{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.0.0"]}}
"#,
        )
        .expect("request written");
    let output = child.wait_with_output().expect("the server exits");
    std::fs::remove_dir_all(&root).ok();
    assert!(
        output.status.success(),
        "the server exits 0 at end of input {output:?}"
    );
    let response: serde_json::Value =
        serde_json::from_str(text(&output.stdout).trim()).expect("one JSON response");
    assert!(
        response["id"] == 1 && response.get("result").is_some(),
        "initialize answers with a result {response}"
    );
}

// `struck check`.

use crate::common;

use common::{copy_tree, deep_sources, TempProject};

const CONFLICT: &str = "tests/fixtures/conformance/borrow/invalid/branch-borrow-conflict";

fn fixture_root(relative: &str) -> String {
    format!("{}/{relative}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn accepts_a_clean_project_with_exit_0() {
    let project = TempProject::with_source("cli-clean", "let main() { }");
    let output = struck(&["check", "--root", &project.0.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(0), "a clean project {output:?}");
    assert!(
        text(&output.stdout).contains("no errors"),
        "the summary says so {output:?}"
    );
}

#[test]
fn accepts_check_in_the_working_directory() {
    let project = TempProject::with_source("cli-cwd", "let main() { }");
    let output = Command::new(common::struck_binary())
        .arg("check")
        .current_dir(&project.0)
        .output()
        .expect("the struck binary runs");
    assert_eq!(
        output.status.code(),
        Some(0),
        "the working directory {output:?}"
    );
}

#[test]
fn rejects_a_borrow_conflict_with_exit_1_and_its_location() {
    let output = struck(&["check", "--root", &fixture_root(CONFLICT)]);
    assert_eq!(output.status.code(), Some(1), "an O0001 project {output:?}");
    let shown = text(&output.stdout);
    assert!(
        shown.contains("src/main.sr:9:12: error[O0001]: use of moved value `owned`"),
        "the code, file, line and column {shown}"
    );
    assert!(
        shown.contains("1 error"),
        "one use of a moved value is one error (02 §06.01.03 rule 9) {shown}"
    );
}

#[test]
fn rejects_deeply_nested_code_with_one_p0010_and_no_crash() {
    let (_, source) = deep_sources(10_000)
        .into_iter()
        .find(|(shape, _)| *shape == "parens")
        .expect("the parens shape");
    let project = TempProject::with_source("cli-deep", &source);
    let output = struck(&["check", "--root", &project.0.to_string_lossy()]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "an error, not a crash {output:?}"
    );
    let shown = text(&output.stdout);
    assert_eq!(shown.matches("P0010").count(), 1, "one P0010 {shown}");
}

#[test]
fn accepts_check_json_equal_to_the_sai_result() {
    for root in [fixture_root(CONFLICT), fixture_root("examples/calculator")] {
        let output = struck(&["check", "--json", "--root", &root]);
        let printed: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("--json prints JSON");
        let sai = struck_lang::sai::Sai::new(&root)
            .dispatch("code.check", serde_json::json!({}))
            .expect("code.check answers");
        assert_eq!(printed, sai, "--json is the SAI result for {root}");
    }
}

#[test]
fn rejects_a_missing_root_with_exit_2() {
    let output = struck(&["check", "--root", "/nonexistent/struck-project"]);
    assert_eq!(output.status.code(), Some(2), "a project error {output:?}");
    assert!(
        text(&output.stderr).contains("/nonexistent/struck-project"),
        "the message names the root {output:?}"
    );
}

#[test]
fn accepts_a_closed_stdout_without_a_panic() {
    let mut child = Command::new(common::struck_binary())
        .args(["explain", "O0008"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the struck binary runs");
    // A reader that stops early, as `| head` does.
    drop(child.stdout.take());
    let output = child.wait_with_output().expect("struck exits");
    assert!(
        !text(&output.stderr).contains("panicked"),
        "a closed pipe ends the output quietly {output:?}"
    );
    assert_ne!(output.status.code(), Some(101), "{output:?}");
}

// `struck explain`.

#[test]
fn accepts_explain_printing_the_catalog_entry() {
    let output = struck(&["explain", "O0008"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "a catalogued code {output:?}"
    );
    let shown = text(&output.stdout);
    for expected in [
        "O0008: Destructor effect not permitted",
        "rule: ownership.destructor_effect",
        "A destructor may not allocate or block",
    ] {
        assert!(
            shown.contains(expected),
            "the entry shows {expected}: {shown}"
        );
    }
}

#[test]
fn accepts_explain_json_equal_to_the_sai_result() {
    let output = struck(&["explain", "--json", "O0008"]);
    let printed: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("--json prints JSON");
    let cwd = std::env::current_dir().expect("the working directory");
    let sai = struck_lang::sai::Sai::new(cwd)
        .dispatch(
            "code.explain",
            serde_json::json!({ "diagnostic_code": "O0008" }),
        )
        .expect("code.explain answers");
    assert_eq!(printed, sai, "--json is the SAI result");
}

#[test]
fn rejects_explaining_an_unknown_code_with_exit_1() {
    let output = struck(&["explain", "X9999"]);
    assert_eq!(output.status.code(), Some(1), "an unknown code {output:?}");
    assert!(
        text(&output.stderr).contains("`X9999` isn't a diagnostic code"),
        "a clear message {output:?}"
    );
    assert!(output.stdout.is_empty(), "nothing on stdout {output:?}");
}

#[test]
fn accepts_explain_symbol_with_a_checked_example() {
    let project = TempProject::with_files("cli-explain-symbol", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["explain", "symbol", "sum", "--examples"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let shown = text(&output.stdout);
    for expected in [
        "main:sum(p: main:Pair): i32\neffects: none",
        "example:\n  let p = Pair { a: 0; b: 0; };\n  let result: i32 = sum(p);",
        "common mistakes:\n  T0005 type.call_arity",
        "related:\n  main:Pair\n  main:main",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    let output = struck_in(&project.0, &["explain", "symbol", "sum"]);
    assert!(!text(&output.stdout).contains("example"), "{output:?}");
}

#[test]
fn accepts_explain_symbol_of_the_prelude_as_json() {
    let project = TempProject::with_files("cli-explain-prelude", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(
        &project.0,
        &["explain", "symbol", "Vec.push", "--examples", "--json"],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(result["symbol"]["module"], "core", "{result}");
    let example = result["usage"]["example"].as_str().expect("an example");
    assert!(example.contains("Vec.push(mut v, x);"), "{example}");
}

// 05 §14.01.04 rule 3: `--json` is the `symbol.inspect` result, with the
// facts of the newest schema: the parameters a returned view views.
#[test]
fn accepts_explain_symbol_json_naming_what_a_result_views() {
    let project = TempProject::with_files(
        "cli-explain-views",
        "type Book = { title: String; pages: i32; }",
        "let titleOf(book: Book): str { return book.title; }\nlet main() {}",
    );
    let output = struck_in(&project.0, &["explain", "symbol", "titleOf", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(
        result["signature"]["views"],
        serde_json::json!(["book"]),
        "{result}"
    );
    assert_eq!(
        result["signature"]["parameters"][0]["mode"], "read",
        "{result}"
    );
}

#[test]
fn rejects_explain_symbol_without_a_known_name_with_exit_2() {
    let project = TempProject::with_files("cli-explain-unknown", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["explain", "symbol", "nowhere"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let output = struck_in(&project.0, &["explain", "symbol"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn accepts_a_relative_root_for_the_sai_commands() {
    let project = TempProject::with_files("cli-relative-root", GRAPH_SCHEMA, GRAPH_SOURCE);
    let parent = project.0.parent().expect("a parent folder");
    let name = project.0.file_name().unwrap().to_str().unwrap();
    for args in [
        &["explain", "symbol", "sum", "--root", name][..],
        &["inspect", "graph", "sum", "--root", name],
        &["context", "--symbol", "sum", "--root", name],
    ] {
        let output = struck_in(parent, args);
        assert_eq!(output.status.code(), Some(0), "{args:?} {output:?}");
    }
}

// `struck init`.

fn struck_in(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(common::struck_binary())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("the struck binary runs")
}

#[test]
fn accepts_init_then_check_with_zero_diagnostics() {
    let parent = TempProject::new("cli-init");
    let output = struck_in(&parent.0, &["init", "demo"]);
    assert_eq!(output.status.code(), Some(0), "init succeeds {output:?}");
    let demo = parent.0.join("demo");
    for file in [
        "struck.json",
        "struck-lock.json",
        "AGENTS.md",
        "src/main.sr",
        "types/main.srd",
    ] {
        assert!(demo.join(file).is_file(), "init writes {file}");
    }
    assert_eq!(
        std::fs::read_to_string(demo.join("struck-lock.json")).expect("lock file"),
        "{}\n",
        "the lock file is an empty object"
    );
    assert_eq!(
        std::fs::read_to_string(demo.join(".gitignore")).expect(".gitignore"),
        "/.out/\n",
        "git ignores the build output"
    );
    let output = struck_in(&demo, &["check", "--json"]);
    let result: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("--json prints JSON");
    assert_eq!(
        result["diagnostics"],
        serde_json::json!([]),
        "zero diagnostics {result}"
    );
    assert_eq!(output.status.code(), Some(0), "check passes {output:?}");
}

#[test]
fn rejects_a_release_workflow_for_a_binary() {
    let parent = TempProject::new("cli-init-workflow");
    let output = struck_in(&parent.0, &["init", "demo", "-g"]);
    assert_eq!(output.status.code(), Some(2), "a usage error {output:?}");
    assert!(
        text(&output.stderr).contains("--kind library"),
        "the message names the fix {output:?}"
    );
    assert!(!parent.0.join("demo").exists(), "nothing is written");
    let output = struck_in(&parent.0, &["init", "shapes", "-k", "library", "-g"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "a library takes it {output:?}"
    );
    assert!(
        parent
            .0
            .join("shapes/.github/workflows/release.yml")
            .is_file(),
        "the workflow is written"
    );
}

#[test]
fn rejects_init_on_an_existing_directory_without_touching_it() {
    let parent = TempProject::new("cli-init-existing");
    parent.write("demo/notes.txt", "keep me");
    let output = struck_in(&parent.0, &["init", "demo"]);
    assert_eq!(
        output.status.code(),
        Some(2),
        "an existing directory {output:?}"
    );
    assert!(
        text(&output.stderr).contains("already exists"),
        "the message says why {output:?}"
    );
    let entries = std::fs::read_dir(parent.0.join("demo"))
        .expect("the directory")
        .count();
    assert_eq!(entries, 1, "nothing was written into it");
}

#[test]
fn rejects_init_with_an_invalid_project_name() {
    let parent = TempProject::new("cli-init-name");
    let output = struck_in(&parent.0, &["init", "9lives"]);
    assert_eq!(output.status.code(), Some(2), "a bad name {output:?}");
    assert!(
        text(&output.stderr).contains("starts with a letter"),
        "the name rule {output:?}"
    );
    assert!(!parent.0.join("9lives").exists(), "nothing was created");
}

/// The example project checks clean, with its manifest.
#[test]
fn accepts_the_calculator_example_with_no_diagnostics() {
    let root = fixture_root("examples/calculator");
    assert!(
        std::path::Path::new(&root).join("struck.json").is_file(),
        "the example has a manifest"
    );
    let output = struck(&["check", "--root", &root]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), "no errors\n", "{output:?}");
}

/// The example that depends on `cli` and `color` by path checks clean and
/// passes its tests (05 §14.01.09).
#[test]
fn accepts_the_swatch_example_with_its_tests_passing() {
    let root = fixture_root("examples/swatch");
    let checked = struck(&["check", "--root", &root]);
    assert_eq!(text(&checked.stdout), "no errors\n", "{checked:?}");
    let tested = struck(&["test", "--root", &root]);
    assert_eq!(tested.status.code(), Some(0), "{tested:?}");
    assert!(
        text(&tested.stdout).ends_with("ran 3 · failed 0 · not run 0\n"),
        "every test passes {tested:?}"
    );
}

/// The example builds and runs natively with its path dependencies.
#[test]
fn accepts_building_and_running_the_swatch_example() {
    if !clang_runs() {
        return;
    }
    let root = fixture_root("examples/swatch");
    let out = TempProject::new("cli-build-swatch");
    let exe = out.0.join("swatch");
    let output = struck(&["build", "--root", &root, "--out", &exe.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let ran = Command::new(&exe)
        .arg("red")
        .output()
        .expect("the swatch program runs");
    assert_eq!(
        text(&ran.stdout),
        "red \u{1b}[38;2;220;50;47m#dc322f\u{1b}[0m\n",
        "a red swatch {ran:?}"
    );
}

/// `cli` depends on `color`, but a project that uses `color` itself names
/// it in its own manifest (05 §14.01.09 "What a project sees").
#[test]
fn rejects_the_swatch_example_without_its_color_dependency() {
    let project = TempProject::new("cli-swatch-no-color");
    for folder in ["examples/swatch", "packages/cli", "packages/color"] {
        copy_tree(
            std::path::Path::new(&fixture_root(folder)),
            &project.0.join(folder),
        );
    }
    let swatch = project.0.join("examples/swatch");
    let manifest = std::fs::read_to_string(swatch.join("struck.json")).expect("a manifest");
    let without = manifest.replace(
        ",\n    \"color\": {\n      \"path\": \"../../packages/color\"\n    }",
        "",
    );
    assert_ne!(without, manifest, "the manifest named `color`");
    std::fs::write(swatch.join("struck.json"), without).expect("written");
    let installed = struck_in(&swatch, &["package", "install"]);
    assert_eq!(installed.status.code(), Some(0), "{installed:?}");
    let checked = struck_in(&swatch, &["check"]);
    assert_eq!(checked.status.code(), Some(1), "{checked:?}");
    assert!(
        text(&checked.stdout)
            .contains("src/main.sr:3:1: error[R0002]: `color` isn't a dependency here"),
        "the error is at the import of `color` {checked:?}"
    );
}

// `struck run`.

fn scripted(label: &str) -> TempProject {
    let project = TempProject::with_source(label, "let main() { }");
    project.write(
        "struck.json",
        r#"{
  "name": "demo",
  "version": "0.1.0",
  "scripts": {
    "fail": "exit 7",
    "args": "printf '%s|'",
    "where": "pwd"
  }
}"#,
    );
    project
}

#[test]
fn accepts_a_script_exit_code_passed_through() {
    let project = scripted("cli-run-exit");
    let output = struck_in(&project.0, &["run", "fail"]);
    assert_eq!(
        output.status.code(),
        Some(7),
        "the script's code {output:?}"
    );
}

#[test]
fn accepts_arguments_with_spaces_intact() {
    let project = scripted("cli-run-args");
    let output = struck_in(&project.0, &["run", "args", "a b", "--flag", "", "c"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        text(&output.stdout),
        "a b|--flag||c|",
        "each argument intact {output:?}"
    );
}

#[test]
fn accepts_the_nearest_manifest_above_the_working_directory() {
    let project = scripted("cli-run-upward");
    let output = struck_in(&project.0.join("src"), &["run", "where"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let shown = std::path::PathBuf::from(text(&output.stdout).trim());
    assert_eq!(
        shown.canonicalize().expect("a directory"),
        project.0.canonicalize().expect("the root"),
        "the script runs at the project root"
    );
}

#[test]
fn rejects_an_unknown_script_with_exit_1() {
    let project = scripted("cli-run-unknown");
    let output = struck_in(&project.0, &["run", "deploy"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let message = text(&output.stderr);
    assert!(
        message.contains("no script `deploy`") && message.contains("args, fail, where"),
        "it names the scripts there are {message}"
    );
}

#[test]
fn rejects_run_without_a_manifest_with_exit_1() {
    let project = TempProject::with_source("cli-run-none", "let main() { }");
    let output = struck_in(&project.0, &["run", "fail"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        text(&output.stderr).contains("no `struck.json`"),
        "a clear message {output:?}"
    );
}

#[test]
fn rejects_run_with_an_invalid_manifest_with_exit_1() {
    let project = TempProject::with_source("cli-run-invalid", "let main() { }");
    project.write("struck.json", r#"{ "name": "demo" }"#);
    let output = struck_in(&project.0, &["run", "fail"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        text(&output.stderr).contains("struck.json:1:1: error[M0003]"),
        "the manifest's diagnostics {output:?}"
    );
}

// `struck build`.

fn clang_runs() -> bool {
    let found = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !found {
        eprintln!("skipping builds: clang is not on PATH");
    }
    found
}

const TRIPLE: &str = "x86_64-unknown-linux-gnu";

/// A project named `demo` with `main.sr` = `source`.
fn buildable(label: &str, kind: &str, source: &str) -> TempProject {
    let project = TempProject::with_source(label, source);
    project.write(
        "struck.json",
        &format!(
            "{{\n  \"name\": \"demo\",\n  \"version\": \"0.1.0\",\n  \"kind\": \"{kind}\"\n}}\n"
        ),
    );
    project
}

fn build_json(project: &TempProject, args: &[&str]) -> (Option<i32>, serde_json::Value) {
    let mut all = vec!["build", "--json"];
    all.extend_from_slice(args);
    let output = struck_in(&project.0, &all);
    let value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("--json prints one JSON object ({error}): {output:?}"));
    (output.status.code(), value)
}

fn codes(result: &serde_json::Value) -> Vec<String> {
    result["diagnostics"]
        .as_array()
        .expect("a diagnostics array")
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap_or("").to_owned())
        .collect()
}

#[test]
fn rejects_a_build_for_a_target_not_in_the_table_before_emission() {
    let project = buildable("cli-build-target", "binary", "let main() { }");
    let (code, result) = build_json(&project, &["--target", "mips-unknown-nowhere"]);
    assert_eq!(code, Some(1), "{result}");
    assert_eq!(codes(&result), ["A0002"], "{result}");
    assert!(
        result["diagnostics"][0]["message"]
            .as_str()
            .is_some_and(|message| message.contains(TRIPLE)),
        "it lists the supported targets {result}"
    );
    assert!(result["artifact"].is_null(), "{result}");
    assert!(!project.0.join(".out").exists(), "nothing is emitted");
}

/// 04 §12.04: a build for ARM64 Linux on another machine links against
/// the C library in `/usr/aarch64-linux-gnu` with `ld.lld`.
#[test]
fn accepts_a_build_for_arm64_linux_into_its_target_folder() {
    let sysroot = std::path::Path::new("/usr/aarch64-linux-gnu/lib");
    let lld = Command::new("ld.lld").arg("--version").output();
    if !clang_runs() || !sysroot.is_dir() || !lld.is_ok_and(|output| output.status.success()) {
        eprintln!("skipping: no C library or ld.lld for aarch64-unknown-linux-gnu");
        return;
    }
    if std::env::consts::ARCH == "aarch64" {
        return;
    }
    let project = buildable("cli-build-arm64", "binary", "let main(): i32 { return 3; }");
    let (code, result) = build_json(&project, &["--target", "aarch64-unknown-linux-gnu"]);
    assert_eq!(code, Some(0), "{result}");
    let artifact = project.0.join(".out/aarch64-unknown-linux-gnu/debug/demo");
    let bytes = std::fs::read(&artifact).unwrap_or_default();
    // The ELF header's machine field: 183 is AArch64.
    assert!(
        bytes.starts_with(b"\x7fELF") && bytes.get(18..20) == Some(&[183, 0][..]),
        "an AArch64 executable at {} {result}",
        artifact.display()
    );
}

#[test]
fn accepts_a_clean_build_then_an_incremental_one() {
    if !clang_runs() {
        return;
    }
    let project = buildable("cli-build", "binary", "let main(): i32 { return 3; }");
    let output = struck_in(&project.0, &["build"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let exe = project.0.join(format!(".out/{TRIPLE}/debug/demo"));
    assert!(text(&output.stdout).contains("built "), "{output:?}");
    let ran = Command::new(&exe).status().expect("the program runs");
    assert_eq!(ran.code(), Some(3), "main's value is the exit code");

    let (code, result) = build_json(&project, &[]);
    assert_eq!(code, Some(0), "{result}");
    assert_eq!(result["rebuilt"], false, "nothing changed {result}");
    assert_eq!(
        result["artifact"].as_str().map(std::path::PathBuf::from),
        Some(exe.clone()),
        "{result}"
    );

    project.write("src/main.sr", "let main(): i32 { return 4; }");
    let (_, result) = build_json(&project, &[]);
    assert_eq!(result["rebuilt"], true, "the source changed {result}");
    assert_eq!(Command::new(&exe).status().unwrap().code(), Some(4));

    let (_, result) = build_json(&project, &["--mode", "release"]);
    assert_eq!(result["rebuilt"], true, "{result}");
    assert!(
        project
            .0
            .join(format!(".out/{TRIPLE}/release/demo"))
            .is_file(),
        "release builds go to their own folder"
    );

    std::fs::write(project.0.join(".out/stray"), "x").unwrap();
    let (code, result) = build_json(&project, &["--clean"]);
    assert_eq!(code, Some(0), "{result}");
    assert_eq!(result["rebuilt"], true, "{result}");
    assert!(
        !project.0.join(".out/stray").exists(),
        "--clean empties .out"
    );
}

/// The programs `accepts_each_build_mode_with_the_same_output` builds, one
/// per check, with the report each aborts with.
const CHECKS: [(&str, &str); 3] = [
    (
        "let big(): i32 { return 2147483647; }\nlet main(): i32 { return big() + 1; }",
        "overflow at src/main.sr:2:26",
    ),
    (
        "let zero(): i32 { return 0; }\nlet main(): i32 { return 7 / zero(); }",
        "division by zero at src/main.sr:2:26",
    ),
    (
        "@effects(alloc) let main(): i32 {\n  let mut v: Vec<i32> = Vec.new();\n  Vec.push(mut v, 1);\n  return v[3];\n}",
        "index out of bounds at src/main.sr:4:12: index 3, length 1",
    ),
];

/// The build modes (04 §11.04.09), by the name `--mode` takes.
const MODES: [&str; 3] = ["debug", "release", "small"];

#[test]
fn accepts_each_build_mode_with_the_same_output() {
    if !clang_runs() {
        return;
    }
    for (index, (source, report)) in CHECKS.iter().enumerate() {
        let project = buildable(&format!("cli-mode-{index}"), "binary", source);
        for mode in MODES {
            let (code, result) = build_json(&project, &["--mode", mode]);
            assert_eq!(code, Some(0), "{mode}: {result}");
            let exe = project.0.join(format!(".out/{TRIPLE}/{mode}/demo"));
            let ran = Command::new(&exe).output().expect("the program runs");
            assert!(
                !ran.status.success() && text(&ran.stderr).contains(report),
                "{mode} aborts with `{report}`: {ran:?}"
            );
        }
    }
}

#[test]
fn accepts_the_small_mode_writing_to_its_own_folder() {
    if !clang_runs() {
        return;
    }
    let project = buildable("cli-mode-small", "binary", "let main(): i32 { return 5; }");
    let (code, result) = build_json(&project, &["--mode", "small"]);
    assert_eq!(code, Some(0), "{result}");
    let exe = project.0.join(format!(".out/{TRIPLE}/small/demo"));
    assert_eq!(
        result["artifact"].as_str().map(std::path::PathBuf::from),
        Some(exe.clone()),
        "{result}"
    );
    assert_eq!(Command::new(&exe).status().unwrap().code(), Some(5));
    let stamp = std::fs::read_to_string(project.0.join(format!(".out/{TRIPLE}/small/demo.stamp")))
        .expect("the small build has its stamp");
    assert!(
        stamp.contains("mode small"),
        "the stamp names the mode: {stamp}"
    );
}

#[test]
fn accepts_debug_information_only_in_the_debug_mode() {
    if !clang_runs() {
        return;
    }
    let project = buildable("cli-mode-dwarf", "binary", "let main(): i32 { return 0; }");
    for mode in MODES {
        let (code, result) = build_json(&project, &["--mode", mode]);
        assert_eq!(code, Some(0), "{mode}: {result}");
        let exe = std::fs::read(project.0.join(format!(".out/{TRIPLE}/{mode}/demo"))).unwrap();
        let dwarf = exe.windows(11).any(|window| window == b".debug_info");
        assert_eq!(dwarf, mode == "debug", "{mode}: DWARF only in debug");
    }
}

#[test]
fn rejects_the_removed_release_flag_with_exit_2() {
    let output = struck(&["build", "--release"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn accepts_a_rebuild_after_the_compiler_version_or_target_changes() {
    if !clang_runs() {
        return;
    }
    let project = buildable("cli-build-stamp", "binary", "let main() { }");
    let (_, result) = build_json(&project, &[]);
    assert_eq!(result["rebuilt"], true, "{result}");
    let stamp = project.0.join(format!(".out/{TRIPLE}/debug/demo.stamp"));
    let original = std::fs::read_to_string(&stamp).expect("the build writes a stamp");
    for (line, other) in [
        ("compiler ", "compiler 0.0.0-other"),
        ("clang ", "clang 0.0-other"),
        ("target ", "target other"),
    ] {
        let changed: String = original
            .lines()
            .map(|text| if text.starts_with(line) { other } else { text })
            .map(|text| format!("{text}\n"))
            .collect();
        assert_ne!(changed, original, "the stamp records `{line}`");
        std::fs::write(&stamp, changed).unwrap();
        let (_, result) = build_json(&project, &[]);
        assert_eq!(
            result["rebuilt"], true,
            "a changed `{line}` rebuilds {result}"
        );
        assert_eq!(std::fs::read_to_string(&stamp).unwrap(), original);
    }
}

#[test]
fn accepts_an_object_file_that_a_c_program_links() {
    if !clang_runs() {
        return;
    }
    let project = buildable(
        "cli-build-object",
        "library",
        "extern \"C\" { export let twice(n: i32): i32; }
        let twice(n: i32): i32 { return n * 2; }",
    );
    let output = struck_in(&project.0, &["build", "--emit", "obj"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let object = project.0.join(format!(".out/{TRIPLE}/debug/demo.o"));
    assert!(object.is_file(), "{output:?}");
    project.write(
        "main.c",
        "#include <stdio.h>\n#include <stdint.h>\nint32_t twice(int32_t);\n\
         int main(void) { printf(\"%d\\n\", twice(21)); return 0; }\n",
    );
    let program = project.0.join("program");
    let linked = Command::new("clang")
        .arg(project.0.join("main.c"))
        .arg(&object)
        .args(["-lm", "-o"])
        .arg(&program)
        .output()
        .unwrap();
    assert!(linked.status.success(), "{linked:?}");
    let ran = Command::new(&program).output().unwrap();
    assert_eq!(text(&ran.stdout), "42\n");
}

// 05 §14.01.05: a library ships as source; `struck build` checks it and
// writes nothing unless `--emit obj` asks for an object file.
#[test]
fn accepts_a_library_build_that_checks_and_writes_nothing() {
    let project = buildable(
        "cli-build-library",
        "library",
        "export let twice(n: i32): i32 { return n * 2; }",
    );
    let output = struck_in(&project.0, &["build"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        text(&output.stdout).contains("ships as source"),
        "it says why nothing was built {output:?}"
    );
    assert!(
        !project.0.join(".out").exists(),
        "nothing written {output:?}"
    );
    let broken = buildable(
        "cli-build-library-error",
        "library",
        "export let twice(n: i32): i32 { return true; }",
    );
    let output = struck_in(&broken.0, &["build"]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "a library is still checked {output:?}"
    );
}

#[test]
fn accepts_a_program_with_a_c_file_and_a_library() {
    if !clang_runs() {
        return;
    }
    let project = buildable(
        "cli-build-link",
        "binary",
        "extern \"C\" { @effects() import let cRoot(x: f64): i32; }
        @effects(unsafe) let main(): i32 { unsafe { return cRoot(49.0); } }",
    );
    project.write(
        "bridge.c",
        "#include <math.h>\n#include <stdint.h>\nint32_t cRoot(double x) { return (int32_t)sqrt(x); }\n",
    );
    let output = struck_in(&project.0, &["build", "--link", "bridge.c", "-l", "m"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let ran = Command::new(project.0.join(format!(".out/{TRIPLE}/debug/demo")))
        .status()
        .unwrap();
    assert_eq!(ran.code(), Some(7));
}

#[test]
fn rejects_a_link_with_a_missing_symbol_or_library_as_diagnostics() {
    if !clang_runs() {
        return;
    }
    let project = buildable(
        "cli-build-missing",
        "binary",
        "extern \"C\" { @effects() import let cMissing(x: i32): i32; }
        let main(): i32 { unsafe { return cMissing(1); } }",
    );
    let (code, result) = build_json(&project, &[]);
    assert_eq!(code, Some(1), "{result}");
    assert_eq!(codes(&result), ["F0001"], "{result}");
    assert_eq!(result["diagnostics"][0]["primary"]["path"], "src/main.sr");
    let project = buildable("cli-build-nolib", "binary", "let main() { }");
    let (code, result) = build_json(&project, &["-l", "struck_no_such_library"]);
    assert_eq!(code, Some(1), "{result}");
    assert_eq!(codes(&result), ["F0002"], "{result}");
    let output = struck_in(&project.0, &["build", "-l", "struck_no_such_library"]);
    assert!(
        text(&output.stdout).contains("error[F0002]"),
        "text mode renders it {output:?}"
    );
}

#[test]
fn accepts_building_and_running_the_calculator_example() {
    if !clang_runs() {
        return;
    }
    let out = TempProject::new("cli-build-calculator");
    let exe = out.0.join("calculator");
    let output = struck(&[
        "build",
        "--root",
        &fixture_root("examples/calculator"),
        "--out",
        &exe.to_string_lossy(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let ran = Command::new(&exe).output().expect("the calculator runs");
    assert_eq!(ran.status.code(), Some(0), "every line agrees {ran:?}");
}

/// The program of the tutorial's chapter 18 prints what the chapter says.
#[test]
fn accepts_building_and_running_the_station_example() {
    if !clang_runs() {
        return;
    }
    let root = fixture_root("examples/station");
    let checked = struck(&["check", "--root", &root]);
    assert_eq!(text(&checked.stdout), "no errors\n", "{checked:?}");
    let out = TempProject::new("cli-build-station");
    let exe = out.0.join("station");
    let output = struck(&["build", "--root", &root, "--out", &exe.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let ran = Command::new(&exe)
        .output()
        .expect("the station program runs");
    assert_eq!(
        text(&ran.stdout),
        "station 0 has 250 readings\n1000 readings, mean 20.0, 250 hot\n",
        "chapter 18's output {ran:?}"
    );
}

// `struck inspect performance`.

const PERFORMANCE_SCHEMA: &str = "@dyn trait Shape = { let area(this): i32; }\n\
     type Square = { side: i32; }\n\
     impl Square = { when Shape; }\n";
const PERFORMANCE_SOURCE: &str =
    "impl Square = { when Shape { let area(this) { return this.side * this.side; } } }\n\
     @effects(alloc) let main(): i32 {\n\
       let b = Box.new(5);\n\
       let square = Square { side: 3; };\n\
       let shape: View<dyn Shape> = square;\n\
       let mut v: Vec<i32> = Vec.new();\n\
       Vec.push(mut v, 4);\n\
       let i: usize = Vec.len(v) - 1;\n\
       return b + v[i] + shape.area();\n\
     }\n";

#[test]
fn accepts_each_section_of_the_performance_report_the_same_twice() {
    if !clang_runs() {
        return;
    }
    let project =
        TempProject::with_files("cli-performance", PERFORMANCE_SCHEMA, PERFORMANCE_SOURCE);
    let text_run = || struck_in(&project.0, &["inspect", "performance"]);
    let first = text_run();
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let report = text(&first.stdout);
    for needed in [
        "Performance of `main` at -O0",
        "Guaranteed (",
        "allocation: ",
        "dynamic call: ",
        "bounds check: ",
        "Estimates (",
        "Optimizer remarks (",
        "Unavailable (",
    ] {
        assert!(report.contains(needed), "missing `{needed}` in:\n{report}");
    }
    assert_eq!(
        text_run().stdout,
        first.stdout,
        "two runs print the same bytes"
    );

    let json = struck_in(&project.0, &["inspect", "performance", "--json"]);
    assert_eq!(json.status.code(), Some(0), "{json:?}");
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).expect("JSON");
    assert_eq!(value["entry"], "main");
    assert_eq!(value["level"], "-O0");
    // The JSON holds the text's facts, each in the same section.
    for (section, title) in [
        ("guaranteed", "Guaranteed"),
        ("estimates", "Estimates"),
        ("optimizer", "Optimizer remarks"),
    ] {
        let facts = value[section].as_array().expect(section);
        assert!(
            report.contains(&format!("{title} ({})", facts.len())),
            "{section} counts {}:\n{report}",
            facts.len()
        );
        for fact in facts {
            let mut line = format!(
                "    {}: {}",
                fact["kind"].as_str().unwrap(),
                fact["detail"].as_str().unwrap()
            );
            if let Some(at) = fact["at"].as_str() {
                line.push_str(&format!(" ({at})"));
            }
            assert!(report.contains(&line), "missing `{line}` in:\n{report}");
        }
    }
    let unavailable = value["unavailable"].as_array().expect("unavailable");
    assert!(report.contains(&format!("Unavailable ({})", unavailable.len())));

    let optimized = struck_in(
        &project.0,
        &[
            "inspect",
            "performance",
            "--entry",
            "main",
            "--level",
            "-O2",
        ],
    );
    assert!(
        text(&optimized.stdout).starts_with("Performance of `main` at -O2"),
        "{optimized:?}"
    );
}

// Each `parallel for` is a fact: how its iterations are split among the
// workers, and that they need no scratch memory (04 §11.02).
#[test]
fn accepts_reporting_how_a_parallel_for_is_split() {
    if !clang_runs() {
        return;
    }
    let project = TempProject::with_source(
        "cli-performance-parallel",
        "@effects(alloc, block) let main(): i64 {\n\
           let mut out: Vec<i64> = Vec.new();\n\
           Vec.push(mut out, 0);\n\
           Vec.push(mut out, 0);\n\
           parallel for (let i in 0..2) {\n\
             out[i] = 7;\n\
           }\n\
           return out[0] + out[1];\n\
         }\n",
    );
    let output = struck_in(&project.0, &["inspect", "performance"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report = text(&output.stdout);
    assert!(
        report.contains("parallel: `parallel for` split into one run")
            && report.contains("need no scratch memory")
            && report.contains("(src/main.sr:5:"),
        "{report}"
    );
}

#[test]
fn rejects_inspecting_a_project_with_errors_or_a_bad_level() {
    let project = TempProject::with_source("cli-performance-bad", "let main(): i32 { return x; }");
    let output = struck_in(&project.0, &["inspect", "performance"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(text(&output.stdout).contains("error["), "{output:?}");
    let output = struck_in(&project.0, &["inspect", "performance", "--json"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(value["diagnostics"][0]["severity"], "error", "{value}");
    let output = struck_in(&project.0, &["inspect", "performance", "--level", "-O3"]);
    assert_eq!(output.status.code(), Some(2), "a usage error {output:?}");
}

// The commands together, as a new user runs them.

#[test]
fn accepts_init_check_build_and_run_end_to_end() {
    let parent = TempProject::new("cli-end-to-end");
    let output = struck_in(&parent.0, &["init", "hello"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let project = parent.0.join("hello");
    std::fs::write(
        project.join("src/main.sr"),
        "let main(): i32 { print(\"hello\"); return 0; }\n",
    )
    .unwrap();
    let manifest = std::fs::read_to_string(project.join("struck.json")).unwrap();
    let manifest = manifest.replace(
        "\"check\": \"struck check\"",
        "\"check\": \"struck check\",\n    \"greet\": \"echo\"",
    );
    std::fs::write(project.join("struck.json"), manifest).unwrap();

    let output = struck_in(&project, &["check"]);
    assert_eq!(text(&output.stdout), "no errors\n", "{output:?}");

    // `struck run` passes its arguments on, each one word.
    let output = struck_in(&project, &["run", "greet", "a b"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), "a b\n", "{output:?}");

    if !clang_runs() {
        return;
    }
    let output = struck_in(&project, &["build"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let ran = Command::new(project.join(format!(".out/{TRIPLE}/debug/hello")))
        .output()
        .expect("the program runs");
    assert_eq!(text(&ran.stdout), "hello\n", "{ran:?}");
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(
        std::fs::read_to_string(project.join(".gitignore")).unwrap(),
        "/.out/\n"
    );
}

/// `struck --lsp` answers an LSP `initialize` over stdio,
/// framed with `Content-Length` headers, and exits after `shutdown` and `exit`.
#[test]
fn accepts_an_lsp_initialize_shutdown_and_exit_over_stdio() {
    let root = std::env::temp_dir().join(format!("struck-cli-lsp-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("project folder");
    let mut child = Command::new(common::struck_binary())
        .arg("--lsp")
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the server starts");
    let frame = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let mut input = String::new();
    input.push_str(&frame(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#,
    ));
    input.push_str(&frame(
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    ));
    input.push_str(&frame(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#));
    input.push_str(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write the requests");
    let output = child.wait_with_output().expect("the server exits");
    let _ = std::fs::remove_dir_all(&root);
    assert!(output.status.success(), "exits 0 {output:?}");
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("\"textDocumentSync\"") && stdout.contains("\"name\":\"struck\""),
        "answers initialize with its capabilities {stdout}"
    );
    assert!(stdout.contains("\"id\":2"), "answers shutdown {stdout}");
}

// Allocation elimination's remarks (02 §06.03) are in the text and the JSON
// at `-O2`, and absent at `-O0`.
#[test]
fn accepts_allocation_elimination_in_the_performance_report() {
    if !clang_runs() {
        return;
    }
    let project = TempProject::with_files(
        "cli-performance-elide",
        PERFORMANCE_SCHEMA,
        PERFORMANCE_SOURCE,
    );
    let removed = "elide applied: a box of `i32` became a local";
    let optimized = struck_in(&project.0, &["inspect", "performance", "--level", "-O2"]);
    assert!(
        text(&optimized.stdout).contains(removed),
        "{}",
        text(&optimized.stdout)
    );
    let json = struck_in(
        &project.0,
        &["inspect", "performance", "--level", "-O2", "--json"],
    );
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).expect("JSON");
    assert!(
        value["guaranteed"]
            .as_array()
            .expect("guaranteed")
            .iter()
            .any(|fact| fact["kind"] == "pass"
                && fact["detail"].as_str().unwrap().starts_with(removed)),
        "{value}"
    );
    let unoptimized = struck_in(&project.0, &["inspect", "performance"]);
    assert!(
        !text(&unoptimized.stdout).contains("elide"),
        "{}",
        text(&unoptimized.stdout)
    );
}

// `struck fmt` and `struck check --format` (06 §15.15).

const MESSY: &str = "let main() {   }\n";

#[test]
fn accepts_fmt_writing_the_files_that_change() {
    let project = TempProject::with_source("cli-fmt", MESSY);
    let output = struck_in(&project.0, &["fmt"]);
    assert!(output.status.code() == Some(0), "fmt succeeds {output:?}");
    assert!(
        text(&output.stdout) == "src/main.sr\n",
        "prints the changed file {output:?}"
    );
    let code = std::fs::read_to_string(project.0.join("src/main.sr")).expect("main.sr");
    assert!(code == "let main() {}\n", "formatted in place {code:?}");
    let again = struck_in(&project.0, &["fmt", "--check"]);
    assert!(
        again.status.code() == Some(0) && again.stdout.is_empty(),
        "now formatted {again:?}"
    );
}

#[test]
fn rejects_fmt_check_on_an_unformatted_file_writing_nothing() {
    let project = TempProject::with_source("cli-fmt-check", MESSY);
    let output = struck_in(&project.0, &["fmt", "--check", "src/main.sr"]);
    assert!(output.status.code() == Some(1), "fails {output:?}");
    assert!(
        text(&output.stdout) == "src/main.sr: not formatted\n",
        "lists it {output:?}"
    );
    let code = std::fs::read_to_string(project.0.join("src/main.sr")).expect("main.sr");
    assert!(code == MESSY, "nothing written {code:?}");
}

#[test]
fn rejects_fmt_on_a_file_with_a_parse_error_leaving_it_alone() {
    let broken = "let main(): i32 { return 0 }\n";
    let project = TempProject::with_source("cli-fmt-broken", broken);
    let output = struck_in(&project.0, &["fmt"]);
    assert!(output.status.code() == Some(1), "fails {output:?}");
    assert!(
        text(&output.stderr).contains("src/main.sr: not formatted (it has a syntax error)"),
        "says why {output:?}"
    );
    let code = std::fs::read_to_string(project.0.join("src/main.sr")).expect("main.sr");
    assert!(code == broken, "left alone {code:?}");
}

#[test]
fn rejects_check_format_on_an_unformatted_project() {
    let project = TempProject::with_source("cli-check-format", MESSY);
    let output = struck_in(&project.0, &["check", "--format"]);
    assert!(output.status.code() == Some(1), "fails {output:?}");
    assert!(
        text(&output.stdout).contains("src/main.sr: not formatted\nno errors"),
        "lists the file before the summary {output:?}"
    );
    let output = struck_in(&project.0, &["check", "--format", "--json"]);
    assert!(
        output.status.code() == Some(1),
        "fails with --json {output:?}"
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert!(
        result["format"] == serde_json::json!(["src/main.sr"]),
        "{result}"
    );
    let plain = struck_in(&project.0, &["check", "--json"]);
    assert!(
        plain.status.code() == Some(0),
        "without --format it passes {plain:?}"
    );
}

#[test]
fn accepts_init_then_check_format_with_exit_0() {
    let parent = TempProject::new("cli-init-format");
    let output = struck_in(&parent.0, &["init", "demo"]);
    assert!(output.status.code() == Some(0), "init succeeds {output:?}");
    let output = struck_in(&parent.0, &["check", "--format", "--root", "demo"]);
    assert!(
        output.status.code() == Some(0),
        "a new project is formatted {output:?}"
    );
}

// `struck inspect graph` (05 §13.04 "Symbol graph").

const GRAPH_SCHEMA: &str = "type Pair = { pub a: i32; pub b: i32; }\n";
const GRAPH_SOURCE: &str = "let sum(p: Pair): i32 { return p.a + p.b; }\n\
     let main(): i32 { return sum(Pair { a: 1; b: 2; }); }\n";

#[test]
fn accepts_inspect_graph_printing_the_sai_result() {
    let project = TempProject::with_files("cli-graph", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["inspect", "graph", "main", "--depth", "2"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let edges = result["edges"].as_array().expect("edges");
    assert!(
        edges
            .iter()
            .any(|edge| edge["kind"] == "call" && edge["to"]["symbol"]["name"] == "sum"),
        "main calls sum {result}"
    );
    assert!(
        edges
            .iter()
            .any(|edge| edge["kind"] == "field" && edge["from"]["symbol"]["name"] == "sum"),
        "depth 2 reaches sum's fields {result}"
    );
    assert_eq!(
        result["meta"]["truncated"], false,
        "every page joined {result}"
    );
}

#[test]
fn accepts_inspect_graph_as_dot() {
    let project = TempProject::with_files("cli-graph-dot", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(
        &project.0,
        &[
            "inspect",
            "graph",
            "src/",
            "--format",
            "dot",
            "--edges",
            "call,field",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let dot = text(&output.stdout);
    assert!(dot.starts_with("digraph struck {\n"), "{dot}");
    assert!(
        dot.contains("  \"main:main\" -> \"main:sum\" [label=\"call\"];\n"),
        "{dot}"
    );
    assert!(
        dot.contains("  \"main:sum\" -> \"main:Pair\" [label=\"field a\"];\n"),
        "{dot}"
    );
    assert!(dot.ends_with("}\n"), "{dot}");
}

#[test]
fn rejects_inspect_graph_of_an_unknown_symbol_with_exit_2() {
    let project = TempProject::with_files("cli-graph-unknown", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["inspect", "graph", "nothing"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(text(&output.stderr).contains("nothing"), "{output:?}");
}

const API_BASE: &str =
    "let main(): i32 { return f(1); }\nexport let f(a: i32): i32 { return a; }\n";

#[test]
fn accepts_api_diff_of_a_compatible_change_with_exit_0() {
    let base = TempProject::with_source("cli-api-base", API_BASE);
    let project = TempProject::with_source(
        "cli-api-head",
        &format!("{API_BASE}export let g(): i32 {{ return 2; }}\n"),
    );
    let output = struck_in(
        &project.0,
        &["api", "diff", "--base-root", base.0.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let printed = text(&output.stdout);
    assert!(
        printed.contains("compatible main:g added (export_added)\n"),
        "{printed}"
    );
    assert!(printed.ends_with("the API is compatible\n"), "{printed}");
}

#[test]
fn rejects_api_diff_of_a_breaking_change_with_exit_1() {
    let base = TempProject::with_source("cli-api-base-breaking", API_BASE);
    let project = TempProject::with_source(
        "cli-api-head-breaking",
        "let main(): i32 { return f(1); }\nexport let f(a: i64): i32 { return 1; }\n",
    );
    let output = struck_in(
        &project.0,
        &[
            "api",
            "diff",
            "--json",
            "--base-root",
            base.0.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(result["api_compatible"], false, "{result}");
    assert!(
        result["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["rule"] == "parameter_changed" && change["breaking"] == true),
        "{result}"
    );
}

#[test]
fn rejects_api_diff_without_a_base_with_exit_2() {
    let project = TempProject::with_source("cli-api-nothing", API_BASE);
    for args in [
        &["api", "diff"][..],
        &["api", "diff", "--base-root", "/nowhere/at/all"],
    ] {
        let output = struck_in(&project.0, args);
        assert_eq!(output.status.code(), Some(2), "{args:?} {output:?}");
    }
}

/// Runs `git` in `dir`, or gives `None` when there is no `git`.
fn git(dir: &std::path::Path, args: &[&str]) -> Option<Output> {
    Command::new("git")
        .args(["-c", "user.name=struck", "-c", "user.email=struck@invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .ok()
}

#[test]
fn accepts_api_diff_between_two_git_revisions() {
    let project = TempProject::with_source("cli-api-git", API_BASE);
    let dir = &project.0;
    if git(dir, &["init", "-q"]).is_none() {
        return;
    }
    git(dir, &["add", "-A"]).unwrap();
    git(dir, &["commit", "-q", "-m", "base"]).unwrap();
    git(dir, &["tag", "base"]).unwrap();
    project.write("src/main.sr", "let main(): i32 { return 0; }\n");
    git(dir, &["commit", "-q", "-a", "-m", "head"]).unwrap();
    let output = struck_in(dir, &["api", "diff", "base..HEAD"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let printed = text(&output.stdout);
    assert!(
        printed.contains("breaking   main:f removed (export_removed)\n"),
        "{printed}"
    );
    // `base` alone compares with the files on disk, which are HEAD's.
    let output = struck_in(dir, &["api", "diff", "HEAD"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let output = struck_in(dir, &["api", "diff", "nowhere.."]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn accepts_context_of_a_folder_in_struck_form() {
    let project = TempProject::with_files("cli-context", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["context", "src/"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        text(&output.stdout),
        "// src/main.sr\n\
         let sum(p: Pair): i32 { return p.a + p.b; }\n\
         \n\
         let main(): i32 { return sum(Pair { a: 1; b: 2; }); }\n"
    );
}

#[test]
fn accepts_context_of_a_symbol_and_of_a_module() {
    let project = TempProject::with_files("cli-context-symbol", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["context", "--symbol", "Pair"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        text(&output.stdout),
        "// types/main.srd\ntype Pair = { pub a: i32; pub b: i32; }\n"
    );
    let output = struck_in(&project.0, &["context", "--module", "main", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(result["format"], "json", "{result}");
    assert_eq!(result["items"].as_array().unwrap().len(), 3, "{result}");
}

#[test]
fn rejects_context_of_an_unknown_symbol_with_exit_2() {
    let project = TempProject::with_files("cli-context-unknown", GRAPH_SCHEMA, GRAPH_SOURCE);
    let output = struck_in(&project.0, &["context", "--symbol", "Nope"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let output = struck_in(&project.0, &["context", "src/", "--module", "main"]);
    assert_eq!(output.status.code(), Some(2), "one query {output:?}");
}

#[test]
fn accepts_context_of_what_changed_since_a_git_revision() {
    let project = TempProject::with_source("cli-context-git", API_BASE);
    let dir = &project.0;
    if git(dir, &["init", "-q"]).is_none() {
        return;
    }
    git(dir, &["add", "-A"]).unwrap();
    git(dir, &["commit", "-q", "-m", "base"]).unwrap();
    project.write(
        "src/main.sr",
        &format!("{API_BASE}export let g(): i32 {{ return 2; }}\n"),
    );
    let output = struck_in(dir, &["context", "--changed"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        text(&output.stdout),
        "// src/main.sr\nexport let g(): i32 { return 2; }\n"
    );
}

/// The compiler written in Struck, `compiler/`, checks with no error and
/// its tests pass natively, so the folder can't break unseen: `struck test`
/// checks the project first and fails on an error. They run natively
/// alone: the parser's deep-nesting tests take minutes in the interpreter.
#[test]
fn accepts_the_struck_compiler_checked_and_tested() {
    let root = fixture_root("compiler");
    let tested = struck(&["test", "--native", "--root", &root]);
    assert_eq!(
        tested.status.code(),
        Some(0),
        "compiler/ checks and its tests pass: {}{}",
        text(&tested.stdout),
        text(&tested.stderr)
    );
}

mod sweep {
    use super::{fixture_root, struck, text};
    use std::process::Command;

    /// The compiler written in Struck gives every command of these tests
    /// the output and exit status they pin. Only with `STRUCK_COMPARE=1`:
    /// building it takes minutes.
    #[test]
    fn accepts_the_struck_command_line_outputs_equal_to_these() {
        if std::env::var("STRUCK_COMPARE").as_deref() != Ok("1")
            || std::env::var_os("STRUCK_CLI_BINARY").is_some()
        {
            return;
        }
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let folder = manifest.join("target/stage-compiler");
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join(format!("cli-{}", std::process::id()));
        let program_text = program.to_string_lossy().into_owned();
        let root = fixture_root("compiler");
        let built = struck(&[
            "build",
            "--mode",
            "release",
            "--root",
            &root,
            "--out",
            &program_text,
        ]);
        assert!(
            built.status.success(),
            "compiler/ builds: {}{}",
            text(&built.stdout),
            text(&built.stderr)
        );
        let rerun = Command::new(std::env::current_exe().unwrap())
            .args([
                "cli::",
                "jsonrpc_stdio::",
                "--skip",
                "sweep::",
                "--skip",
                "accepts_the_struck_compiler_checked_and_tested",
            ])
            .env("STRUCK_CLI_BINARY", &program)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&program);
        let _ = std::fs::remove_file(program.with_extension("stamp"));
        assert!(
            rerun.status.success(),
            "the Struck command line passes these tests: {}",
            text(&rerun.stdout)
        );
    }
}
