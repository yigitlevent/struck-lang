use super::check::{render, summary};
use crate::diagnostic::{Diagnostic, RelatedLocation, Severity};
use crate::source::SourceRange;
use crate::test_support::TempProject;

fn range(start: u32) -> SourceRange {
    SourceRange {
        path: "src/main.sr".to_owned(),
        start_byte: start,
        end_byte: start + 1,
    }
}

#[test]
fn accepts_a_diagnostic_rendered_with_its_line_column_and_notes() {
    let project = TempProject::with_source("cli-render", "let a = 1;\nlet b = a;\n");
    let mut diagnostic = Diagnostic::error("O0001", "use of a moved value", range(19));
    diagnostic.related.push(RelatedLocation {
        message: "moved here".to_owned(),
        range: range(4),
    });
    let shown = render(&project.0, &diagnostic);
    assert_eq!(
        shown,
        "src/main.sr:2:9: error[O0001]: use of a moved value\n  = src/main.sr:1:5: moved here",
        "the rendering {shown:?}"
    );
}

#[test]
fn accepts_a_location_by_byte_when_the_file_is_gone() {
    let project = TempProject::new("cli-gone");
    let diagnostic = Diagnostic::error("P0001", "expected `;`", range(7));
    let shown = render(&project.0, &diagnostic);
    assert!(
        shown.starts_with("src/main.sr@7: error[P0001]"),
        "the fallback {shown:?}"
    );
}

#[test]
fn accepts_summaries_counting_errors_and_warnings() {
    let error = Diagnostic::error("O0001", "m", range(0));
    let mut warning = error.clone();
    warning.severity = Severity::Warning;
    let cases = [
        (vec![], "no errors"),
        (vec![warning.clone()], "no errors, 1 warning"),
        (vec![error.clone()], "1 error"),
        (
            vec![error.clone(), error, warning.clone(), warning],
            "2 errors, 2 warnings",
        ),
    ];
    for (diagnostics, expected) in cases {
        assert_eq!(
            summary(&diagnostics),
            expected,
            "the summary of {diagnostics:?}"
        );
    }
}

#[test]
fn accepts_the_command_line_definition() {
    use clap::CommandFactory;
    super::Cli::command().debug_assert();
}

#[test]
fn accepts_an_explanation_of_every_catalogued_code() {
    let sai = crate::sai::Sai::new(std::env::temp_dir());
    for entry in crate::diagnostic::diagnostic_code_catalog() {
        let shown = super::explain::explanation(&sai, entry.code)
            .unwrap_or_else(|error| panic!("{} explains: {error:?}", entry.code));
        assert!(
            shown.starts_with(&format!("{}: {}\n", entry.code, entry.summary))
                && shown.contains(entry.cause),
            "the entry of {} {shown}",
            entry.code
        );
    }
}

/// The `struck-types`, `struck` and `struck-tests` code blocks of a
/// Markdown text, each kind joined in order.
fn code_blocks(markdown: &str) -> (String, String, String) {
    let (mut types, mut code, mut tests) = (String::new(), String::new(), String::new());
    let mut current: Option<&mut String> = None;
    for line in markdown.lines() {
        match (line.trim_end(), current.is_some()) {
            ("```struck-types", false) => current = Some(&mut types),
            ("```struck", false) => current = Some(&mut code),
            ("```struck-tests", false) => current = Some(&mut tests),
            ("```", true) => current = None,
            (_, true) => {
                let block = current.as_mut().expect("in a block");
                block.push_str(line);
                block.push('\n');
            }
            _ => {}
        }
    }
    (types, code, tests)
}

#[test]
fn accepts_every_code_block_of_the_agents_template() {
    let guide = super::init::agents_guide("demo");
    let (types, code, tests) = code_blocks(&guide);
    assert!(
        types.contains("type Shape") && code.contains("match") && tests.contains("assert"),
        "the guide has examples {guide}"
    );
    let project = TempProject::new("agents-template");
    project.write("types/main.srd", &types);
    project.write("src/main.sr", &code);
    project.write("tests/main.tests.sr", &tests);
    let loaded = crate::project::load_project(&project.0).expect("loads");
    let checked = crate::driver::on_large_stack(|| crate::verify::check_project(loaded));
    assert!(
        checked.analysis.diagnostics.is_empty(),
        "the examples check without diagnostics {:?}",
        checked.analysis.diagnostics
    );
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        report.exit_code() == 0 && shown.ends_with("ran 2 · failed 0 · not run 0\n"),
        "every example test passes {shown}"
    );
}

#[test]
fn accepts_the_init_files_with_their_tests_passing() {
    let project = TempProject::new("init-files");
    for (path, bytes) in super::init::files("demo") {
        if let Ok(text) = String::from_utf8(bytes) {
            project.write(path, &text);
        }
    }
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        report.exit_code() == 0 && shown.ends_with("ran 1 · failed 0 · not run 0\n"),
        "the example test passes {shown}"
    );
}

#[test]
fn accepts_the_generated_manifest() {
    let files = super::init::files("demo");
    let (_, manifest) = files
        .iter()
        .find(|(path, _)| *path == "struck.json")
        .expect("a manifest");
    let manifest = std::str::from_utf8(manifest).expect("the manifest is text");
    let parsed = crate::project::manifest::parse_manifest(manifest).expect("it validates");
    assert!(
        parsed.name == "demo"
            && parsed.kind == crate::project::manifest::ProjectKind::Binary
            && parsed.scripts.iter().any(|(name, _)| name == "check"),
        "{parsed:?}"
    );
    let start = parsed
        .scripts
        .iter()
        .find(|(name, _)| name == "start")
        .map(|(_, command)| command.as_str());
    assert_eq!(
        start,
        Some("struck build && ./.out/x86_64-unknown-linux-gnu/debug/demo"),
        "`start` builds the program, then runs it {parsed:?}"
    );
    let guide = super::init::agents_guide("demo");
    assert!(
        guide.starts_with("# demo — agent guide") && !guide.contains("{{"),
        "the name is filled in {guide}"
    );
}

/// A construct the backend can't lower yet is placed at
/// its line and column, and counts as an error in the summary.
#[test]
fn accepts_a_backend_error_at_its_line_and_column_counted_as_an_error() {
    let project = crate::test_support::TempProject::with_source(
        "cli-native-error",
        "let a = 1;\nlet main() { }\n",
    );
    let error = crate::native::NativeError::Lower(crate::lower::LowerError {
        range: Some(crate::source::SourceRange {
            path: "src/main.sr".to_owned(),
            start_byte: 15,
            end_byte: 19,
        }),
        message: "a thing".to_owned(),
    });
    let line = error.located(project.path());
    assert!(line.starts_with("src/main.sr:2:5: a thing"), "{line}");
    let outcome = super::build::Outcome {
        diagnostics: Vec::new(),
        errors: vec![line],
        artifact: None,
        rebuilt: false,
        note: None,
    };
    assert_eq!(super::build::summary(&outcome), "1 error");
}

#[test]
fn accepts_the_init_files_and_agents_examples_formatted() {
    let mut files: Vec<(String, String)> = super::init::files("demo")
        .into_iter()
        .filter(|(path, _)| path.ends_with(".sr") || path.ends_with(".srd"))
        .map(|(path, bytes)| {
            let text = String::from_utf8(bytes).expect("a source file is text");
            (path.to_owned(), text)
        })
        .collect();
    // Each code block on its own, as `struck fmt` lays out a file.
    let guide = super::init::agents_guide("demo");
    let mut block: Option<(String, String)> = None;
    for line in guide.lines() {
        match (line.trim_end(), &mut block) {
            ("```struck-types", None) => block = Some(("types/main.srd".to_owned(), String::new())),
            ("```struck", None) => block = Some(("src/main.sr".to_owned(), String::new())),
            ("```struck-tests", None) => {
                block = Some(("tests/main.tests.sr".to_owned(), String::new()));
            }
            ("```", Some(_)) => files.extend(block.take()),
            (_, Some((_, text))) => {
                text.push_str(line);
                text.push('\n');
            }
            _ => {}
        }
    }
    assert!(files.len() > 4, "the guide's blocks are found {files:?}");
    for (path, text) in files {
        let source = crate::source::SourceFile::new(path.as_str(), text.as_str()).expect("small");
        let formatted = crate::format::format(&source);
        assert!(
            formatted.as_deref() == Ok(text.as_str()),
            "{path} is formatted {formatted:#?}"
        );
    }
}

/// A project with `src/main.sr` and `tests/main.tests.sr`, for `struck test`.
fn test_project(label: &str, source: &str, tests: &str) -> TempProject {
    let project = TempProject::new(label);
    project.write("src/main.sr", source);
    project.write("tests/main.tests.sr", tests);
    project
}

const SQUARE: &str = "let square(x: i32): i32 {\n    return x * x;\n}\n";

#[test]
fn accepts_struck_test_with_all_tests_passing() {
    let project = test_project(
        "cli-test-pass",
        SQUARE,
        "test \"one\" {\n    assert(square(1) == 1);\n}\n\n\
         test \"two\" {\n    assert(square(2) == 4);\n}\n\n\
         @effects(io)\ntest \"printed\" {\n    print(\"hello\");\n    assert(square(3) == 9);\n}\n",
    );
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        shown.ends_with("ran 3 · failed 0 · not run 0\n"),
        "every test passed {shown:?}"
    );
    assert!(
        !shown.contains("hello"),
        "a passing test's output is hidden {shown:?}"
    );
    assert_eq!(report.exit_code(), 0, "{shown}");
}

#[test]
fn rejects_struck_test_with_a_failing_effectful_test() {
    let project = test_project(
        "cli-test-fail",
        SQUARE,
        "test \"one\" {\n    assert(square(1) == 1);\n}\n\n\
         @effects(io)\ntest \"noisy\" {\n    print(\"hello\");\n    assert(square(3) == 10);\n}\n",
    );
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    let expected = "FAIL tests/main.tests.sr:6 \"noisy\"\n\
                    \x20 assert(square(3) == 10)\n\
                    \x20        left:  9\n\
                    \x20        right: 10\n\
                    \x20 printed:\n\
                    \x20   hello\n";
    assert!(shown.contains(expected), "the failure block {shown}");
    assert!(
        shown.ends_with("ran 2 · failed 1 · not run 0\n"),
        "the summary {shown:?}"
    );
    assert_eq!(report.exit_code(), 1, "{shown}");
}

// The failure block `struck test` prints is the one 05 §13.08 shows.
#[test]
fn accepts_the_failed_assert_block_the_design_page_shows() {
    let page = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs/design/05-tooling/13.08-verification-contracts.md"),
    )
    .expect("the page reads");
    let start = page
        .find("```text\nFAIL ")
        .expect("the page shows the block")
        + "```text\n".len();
    let length = page[start..].find("```").expect("the block ends");
    let block = &page[start..start + length];
    let project = test_project(
        "cli-test-page-block",
        SQUARE,
        "test \"square of three\" {\n  assert(square(3) == 10);\n}\n",
    );
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        shown.starts_with(block),
        "the page's block {block:?} against {shown:?}"
    );
}

#[test]
fn accepts_a_test_reaching_ffi_through_helpers_as_needing_a_native_run() {
    if !crate::native::clang_available() {
        return;
    }
    // Nothing states `unsafe`: the test's computed set has it (03 §09.03),
    // so it runs natively, linking the C file that defines `add`.
    let project = test_project(
        "cli-test-native-computed",
        "extern \"C\" {\n    @effects() import let add(a: i32, b: i32): i32;\n}\n\n\
         let caller(): i32 {\n    unsafe {\n        return add(1, 2);\n    }\n    return 0;\n}\n\n\
         let outer(): i32 {\n    return caller();\n}\n",
        "test \"through helpers\" {\n    assert(outer() == 3);\n}\n",
    );
    project.write("c/add.c", "int add(int a, int b) { return a + b; }\n");
    let options = super::test::Options {
        link: vec![project.0.join("c/add.c")],
        ..super::test::Options::default()
    };
    let report = super::test::collect(&project.0, None, &options).expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        shown.ends_with("ran 1 · failed 0 · not run 0\n"),
        "a helper's extern call runs natively {shown}"
    );
}

#[test]
fn rejects_a_native_test_whose_c_symbol_is_not_linked() {
    if !crate::native::clang_available() {
        return;
    }
    let project = test_project(
        "cli-test-native",
        "extern \"C\" {\n    @effects() import let add(a: i32, b: i32): i32;\n}\n\n\
         let caller(): i32 {\n    unsafe {\n        return add(1, 2);\n    }\n    return 0;\n}\n",
        "@effects(unsafe)\ntest \"through C\" {\n    assert(caller() == 3);\n}\n",
    );
    let report = super::test::collect(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        shown.contains("FAIL tests/main.tests.sr:2 \"through C\"")
            && shown.contains("no linked object defines `add`"),
        "the link failure fails the test {shown}"
    );
    assert!(
        shown.ends_with("ran 1 · failed 1 · not run 0\n"),
        "the summary {shown}"
    );
}

// 05 §14.01.01: a new project has `assets/` with the Struck icon, from
// `branding/`, and an empty `assets` field, so it checks clean.
#[test]
fn accepts_a_new_project_with_an_assets_folder() {
    let project = TempProject::new("init-assets");
    let root = project.path().join("demo");
    super::init::write(&root, &super::init::files("demo")).expect("written");
    let read = |path: &str| std::fs::read(root.join(path)).expect("the file is there");
    assert!(
        read("assets/struck.svg") == include_bytes!("../../branding/struck.svg")
            && read("assets/struck.png") == include_bytes!("../../branding/struck.png"),
        "the icons are the bytes of branding/"
    );
    let manifest = String::from_utf8(read("struck.json")).expect("text");
    let parsed = crate::project::manifest::parse_manifest(&manifest).expect("it validates");
    assert!(parsed.assets.is_empty(), "no asset is listed {parsed:?}");
    assert!(manifest.contains("\"assets\": {}"), "{manifest}");
    let loaded = crate::project::load_project(&root).expect("loads");
    let checked = crate::driver::check_project(loaded);
    assert!(
        checked.analysis.diagnostics.is_empty(),
        "{:?}",
        checked.analysis.diagnostics
    );
}

// 05 §14.01.01: `--kind library` writes a library with no `main` and no
// `start` script, which checks and tests clean.
#[test]
fn accepts_a_library_init_that_checks_and_tests_clean() {
    use super::init::Kind;
    let project = TempProject::new("init-library");
    let root = project.path().join("shapes");
    let files = super::init::files_of("shapes", Kind::Library, false);
    super::init::write(&root, &files).expect("written");
    let manifest = std::fs::read_to_string(root.join("struck.json")).expect("a manifest");
    let parsed = crate::project::manifest::parse_manifest(&manifest).expect("it validates");
    assert!(
        parsed.kind == crate::project::manifest::ProjectKind::Library
            && !parsed.scripts.iter().any(|(name, _)| name == "start"),
        "a library with no `start` script {parsed:?}"
    );
    assert!(
        !root.join("src/main.sr").exists() && !root.join(".github").exists(),
        "no `main` module and no workflow without `-g`"
    );
    let loaded = crate::project::load_project(&root).expect("loads");
    let checked = crate::driver::check_project(loaded);
    assert!(
        checked.analysis.diagnostics.is_empty(),
        "{:?}",
        checked.analysis.diagnostics
    );
    let report = super::test::collect(&root, None, &super::test::Options::default())
        .expect("the project checks");
    let shown = super::test::human(&report);
    assert!(
        report.exit_code() == 0 && shown.ends_with("ran 1 · failed 0 · not run 0\n"),
        "the example test passes {shown}"
    );
}

// 05 §14.01.01: both kinds state the running compiler's line in `struck`.
#[test]
fn accepts_the_running_compiler_line_in_each_kind() {
    use super::init::Kind;
    for kind in [Kind::Binary, Kind::Library] {
        let files = super::init::files_of("demo", kind, false);
        let manifest = std::str::from_utf8(&files[0].1).expect("text");
        let parsed = crate::project::manifest::parse_manifest(manifest).expect("it validates");
        assert_eq!(
            parsed.struck.as_ref().map(|(line, _)| line.as_str()),
            Some(crate::project::packages::compiler_line().as_str()),
            "{kind:?} states the compiler's line {manifest}"
        );
    }
}

// 05 §14.01.01: `-g` writes the release workflow, which installs the
// version of `struck` that ran `init`.
#[test]
fn accepts_a_release_workflow_with_the_running_version() {
    use super::init::Kind;
    let files = super::init::files_of("shapes", Kind::Library, true);
    let (_, workflow) = files
        .iter()
        .find(|(path, _)| *path == ".github/workflows/release.yml")
        .expect("a workflow");
    let workflow = std::str::from_utf8(workflow).expect("text");
    assert!(
        workflow.contains(&format!("STRUCK_VERSION: {}\n", crate::VERSION))
            && workflow.contains("run: struck package install")
            && workflow.contains("gh release create"),
        "{workflow}"
    );
}

/// The diagnostics a full check gives for `types` and `source`, each as
/// `struck check` prints it.
fn rendered(label: &str, types: &str, source: &str) -> Vec<String> {
    let project = TempProject::with_files(label, types, source);
    let loaded = crate::project::load_project(project.path()).unwrap();
    let mut resolved = crate::resolver::resolve_project(&loaded);
    let mut diagnostics = resolved.diagnostics.clone();
    diagnostics.extend(crate::driver::analyze(&mut resolved).diagnostics);
    diagnostics
        .iter()
        .map(|diagnostic| render(&project.0, diagnostic))
        .collect()
}

#[test]
fn accepts_a_prelude_place_rendered_with_its_line_and_column() {
    let shown = rendered(
        "cli-prelude-related",
        "type Bin = { value: i32; }\nimpl Bin = { let drop(mut this): unit; }\n",
        "impl Bin = {\n  let drop(mut this) { let line = \"{this.value}\"; }\n}\nlet main() {}\n",
    );
    let o0008 = shown.iter().find(|line| line.contains("error[O0008]"));
    assert!(
        o0008.is_some_and(|line| line.starts_with("src/main.sr:2:")
            && line.contains("<core>/prelude.sr:")
            && !line.contains('@')),
        "the O0008 rendering {shown:?}"
    );
}

#[test]
fn accepts_a_missing_trait_method_rendered_with_its_line_and_column() {
    let shown = rendered(
        "cli-prelude-trait",
        "type Bin = { value: i32; }\nimpl Bin = { when Clone; }\n",
        "let main() {}\n",
    );
    let t0040 = shown.iter().find(|line| line.contains("error[T0040]"));
    assert!(
        t0040.is_some_and(|line| line.starts_with("types/main.srd:2:")
            && line.contains("<core>/prelude.srd:")
            && !line.contains('@')),
        "the T0040 rendering {shown:?}"
    );
}

#[test]
fn accepts_the_same_struck_test_json_with_native() {
    if !crate::native::clang_available() {
        return;
    }
    let project = test_project(
        "cli-test-native-json",
        SQUARE,
        "test \"one\" {\n    print(\"one\");\n    assert(square(1) == 1);\n}\n\n\
         test \"two\" {\n    assert(square(2) == 5);\n}\n",
    );
    let interpreted = super::test::through_sai(&project.0, None, &super::test::Options::default())
        .expect("the project checks");
    let native = super::test::through_sai(
        &project.0,
        None,
        &super::test::Options {
            native: true,
            ..super::test::Options::default()
        },
    )
    .expect("the project checks");
    assert_eq!(
        serde_json::to_value(&native).unwrap(),
        serde_json::to_value(&interpreted).unwrap(),
        "both ways give one report"
    );
}

mod sweep {
    use crate::driver::stage_compare::missing_counterparts;
    use std::fs;

    /// Every test here has a Struck counterpart in
    /// `compiler/tests/command_line/`, or a comment naming why not.
    #[test]
    fn accepts_a_struck_counterpart_of_every_command_line_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rust = fs::read_to_string(root.join("src/cli/tests.rs")).unwrap();
        let mut paths: Vec<_> = fs::read_dir(root.join("compiler/tests/command_line"))
            .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
            .unwrap_or_default();
        paths.retain(|path: &std::path::PathBuf| path.to_string_lossy().ends_with(".tests.sr"));
        paths.sort();
        let struck: Vec<String> = paths
            .iter()
            .map(|path| fs::read_to_string(path).unwrap())
            .collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = missing_counterparts(&[rust.as_str()], &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }
}
