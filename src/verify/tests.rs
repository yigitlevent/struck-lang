use super::*;
use crate::diagnostic::Diagnostic;
use crate::driver::on_large_stack;
use crate::project::load_project;
use crate::test_support::TempProject;

const SQUARE: &str = "let square(x: i32): i32 {\n    return x * x;\n}\n";

/// Checks a project of `src/main.sr` and `tests/main.tests.sr`, its pure
/// tests run.
fn checked(source: &str, tests: &str) -> (Vec<Diagnostic>, usize) {
    let project = TempProject::new("verify");
    project.write("src/main.sr", source);
    project.write("tests/main.tests.sr", tests);
    let loaded = load_project(project.path()).unwrap();
    on_large_stack(move || {
        let checked = check_project(loaded);
        (checked.analysis.diagnostics, checked.tests_left)
    })
}

#[test]
fn rejects_a_pure_test_whose_assert_fails() {
    let (diagnostics, _) = checked(
        SQUARE,
        "test \"square\" {\n    assert(square(3) == 10);\n}\n",
    );
    let failed = diagnostics.iter().find(|d| d.code == "V0001");
    assert!(
        failed.is_some_and(|d| d.message.contains("left 9, right 10")),
        "a failed assert with both sides {diagnostics:?}"
    );
    let range = &failed.unwrap().primary;
    assert!(
        range.path == "tests/main.tests.sr" && range.start_byte == 20,
        "at the assert {range:?}"
    );
}

#[test]
fn rejects_a_pure_test_that_panics() {
    let (diagnostics, _) = checked(
        SQUARE,
        "test \"overflow\" {\n    let big = square(100000);\n}\n",
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == "V0002" && d.message.contains("overflow")),
        "the test aborted {diagnostics:?}"
    );
}

#[test]
fn accepts_a_pure_test_that_passes() {
    let (diagnostics, left) = checked(
        SQUARE,
        "test \"square\" {\n    assert(square(3) == 9);\n}\n",
    );
    assert!(
        diagnostics.is_empty() && left == 0,
        "{diagnostics:?} {left}"
    );
}

// 04 §11.01.06: `struck check` lowers the functions its pure tests reach,
// and nothing for a project without one.
#[test]
fn accepts_a_project_without_pure_tests_lowering_nothing() {
    let lowered = |tests: &'static str| {
        let project = TempProject::new("verify");
        project.write("src/main.sr", SQUARE);
        project.write("tests/main.tests.sr", tests);
        let loaded = load_project(project.path()).unwrap();
        on_large_stack(move || {
            let before = crate::interp::ir::LOWERED.with(std::cell::Cell::get);
            let _ = check_project(loaded);
            crate::interp::ir::LOWERED.with(std::cell::Cell::get) - before
        })
    };
    assert_eq!(
        lowered("test \"effect\" {\n    print(\"x\");\n    assert(square(2) == 4);\n}\n"),
        0,
        "only an effectful test: nothing lowered"
    );
    assert_eq!(
        lowered("test \"pure\" {\n    assert(square(2) == 4);\n}\n"),
        1,
        "a pure test: its program lowered once"
    );
}

#[test]
fn accepts_an_effectful_test_not_run_by_check() {
    let (diagnostics, left) = checked(
        SQUARE,
        "test \"printed\" {\n    print(\"x\");\n    assert(square(3) == 10);\n}\n",
    );
    assert!(
        diagnostics.is_empty() && left == 0,
        "{diagnostics:?} {left}"
    );
}

#[test]
fn accepts_a_pure_test_over_the_step_limit_as_left_to_struck_test() {
    let (diagnostics, left) = checked(
        SQUARE,
        "test \"forever\" {\n    let mut i = 0;\n    while (i >= 0) {\n        i = i % 2;\n    }\n}\n",
    );
    assert!(
        diagnostics.is_empty(),
        "over the limit is not a failure {diagnostics:?}"
    );
    assert_eq!(left, 1, "left to `struck test`");
}

#[test]
fn accepts_a_pure_test_past_the_depth_limit_as_left_to_struck_test() {
    let (diagnostics, left) = checked(
        "let down(n: i64): i64 {\n    return down(n + 1) + 1;\n}\n",
        "test \"deep\" {\n    assert(down(0) == 0);\n}\n",
    );
    assert!(
        diagnostics.is_empty(),
        "past the depth limit is not a failure {diagnostics:?}"
    );
    assert_eq!(left, 1, "left to `struck test`");
}

/// The report of a project of `src/main.sr` and `tests/main.tests.sr`,
/// every test run natively when `native`, else only those that need it.
fn report(source: &str, tests: &str, native: bool) -> run::TestReport {
    let project = TempProject::new("verify-native");
    let (types, source) = source.split_once("\n---\n").unwrap_or(("", source));
    if !types.is_empty() {
        project.write("types/main.srd", types);
    }
    project.write("src/main.sr", source);
    project.write("tests/main.tests.sr", tests);
    let loaded = load_project(project.path()).unwrap();
    let checked = on_large_stack(move || check_project(loaded));
    run::TestReport::of(
        &checked,
        |_| true,
        &run::RunOptions {
            native,
            ..run::RunOptions::default()
        },
    )
}

const C_ABS: &str = "extern \"C\" {\n    import let abs(n: i32): i32;\n    import let abort(): unit;\n}\n\nexport let magnitude(n: i32): i32 {\n    unsafe {\n        return abs(n);\n    }\n}\n";

fn outcome(report: &run::TestReport, name: &str) -> run::TestOutcome {
    report
        .tests
        .iter()
        .find(|test| test.name == name)
        .unwrap_or_else(|| panic!("no test {name} in {report:?}"))
        .outcome
        .clone()
}

#[test]
fn accepts_a_test_that_calls_c() {
    if !crate::native::clang_available() {
        return;
    }
    let report = report(
        C_ABS,
        "test \"abs\" {\n    assert(magnitude(-3) == 3);\n}\n",
        false,
    );
    assert_eq!(
        outcome(&report, "abs"),
        run::TestOutcome::Passed,
        "{report:?}"
    );
}

#[test]
fn rejects_a_native_test_that_panics_or_crashes_alone() {
    if !crate::native::clang_available() {
        return;
    }
    let report = report(
        C_ABS,
        "test \"panics\" {\n    print(\"before\");\n    if (magnitude(-3) == 3) {\n        panic(\"boom\");\n    }\n}\n\n\
         test \"crashes\" {\n    unsafe {\n        abort();\n    }\n}\n\n\
         test \"passes\" {\n    assert(magnitude(2) == 2);\n}\n",
        false,
    );
    let run::TestOutcome::Failed {
        report: text,
        printed,
        ..
    } = outcome(&report, "panics")
    else {
        panic!("the panic fails its test {report:?}");
    };
    assert!(
        text.starts_with("panic at tests/main.tests.sr:4:9") && text.ends_with(": boom"),
        "the panic's report {text:?}"
    );
    assert_eq!(printed, vec!["before".to_owned()], "what it printed");
    let run::TestOutcome::Failed { report: text, .. } = outcome(&report, "crashes") else {
        panic!("the crash fails its test {report:?}");
    };
    assert!(text.contains("signal 6"), "the crash's report {text:?}");
    assert_eq!(outcome(&report, "passes"), run::TestOutcome::Passed);
    assert_eq!((report.ran, report.failed, report.not_run), (3, 2, 0));
}

#[test]
fn rejects_a_native_assert_with_both_sides() {
    if !crate::native::clang_available() {
        return;
    }
    let report = report(
        C_ABS,
        "test \"abs\" {\n    assert(magnitude(-3) == 4);\n}\n",
        false,
    );
    let run::TestOutcome::Failed {
        report: text,
        left,
        right,
        assert,
        ..
    } = outcome(&report, "abs")
    else {
        panic!("the assert fails its test {report:?}");
    };
    assert_eq!(
        text, "assert failed at tests/main.tests.sr:2:5: left 3, right 4",
        "the report"
    );
    assert_eq!((left, right), (Some("3".to_owned()), Some("4".to_owned())));
    assert_eq!(assert.as_deref(), Some("assert(magnitude(-3) == 4)"));
}

/// `types/main.srd`, a line `---`, then `src/main.sr`.
const SHAPES: &str = "type Point = { pub x: i32; pub y: i32; }\n---\n\
export let named(n: i32): String {\n    return String.of(n);\n}\n\n\
export let deep(n: i64): i64 {\n    if (n == 0) {\n        return 0;\n    }\n    return deep(n - 1) + 1;\n}\n";

const SHAPE_TESTS: &str = "test \"text\" {\n    assert(named(1) == \"m\");\n}\n\n\
test \"strings\" {\n    assert(named(1) == named(2));\n    assert(named(1) != named(2));\n}\n\n\
test \"points\" {\n    print(\"comparing\");\n    assert(Point { x: 1; y: 2 } == Point { x: 1; y: 3 });\n}\n\n\
test \"plain\" {\n    let yes = 1 > 2;\n    assert(yes);\n}\n\n\
test \"overflow\" {\n    let big: i32 = 2147483647;\n    assert(big + 1 > 0);\n}\n";

#[test]
fn accepts_the_same_report_from_both_ways_of_running() {
    if !crate::native::clang_available() {
        return;
    }
    let interpreted = report(SHAPES, SHAPE_TESTS, false);
    let native = report(SHAPES, SHAPE_TESTS, true);
    assert_eq!(
        serde_json::to_value(&native).unwrap(),
        serde_json::to_value(&interpreted).unwrap(),
        "native {native:#?}\ninterpreted {interpreted:#?}"
    );
    assert_eq!(interpreted.failed, 5, "{interpreted:#?}");
}

#[test]
fn accepts_a_native_test_nested_past_the_interpreters_depth() {
    if !crate::native::clang_available() {
        return;
    }
    let tests = "test \"deep\" {\n    assert(deep(50000) == 50000);\n}\n";
    let native = report(SHAPES, tests, true);
    assert_eq!(
        outcome(&native, "deep"),
        run::TestOutcome::Passed,
        "{native:?}"
    );
    let interpreted = report(SHAPES, tests, false);
    assert!(
        matches!(
            outcome(&interpreted, "deep"),
            run::TestOutcome::Failed { .. }
        ),
        "the interpreter stops at its depth {interpreted:?}"
    );
}

#[test]
fn rejects_a_native_pass_of_a_test_the_interpreter_failed() {
    let project = TempProject::new("verify-compared");
    project.write("src/main.sr", SQUARE);
    project.write(
        "tests/main.tests.sr",
        "test \"square\" {\n    assert(square(3) == 10);\n}\n",
    );
    let loaded = load_project(project.path()).unwrap();
    let checked = on_large_stack(move || check_project(loaded));
    let test = super::tests(&checked).remove(0);
    let passed = run::TestResult {
        name: test.name.clone(),
        path: test.range.path.clone(),
        line: 1,
        outcome: run::TestOutcome::Passed,
    };
    let run::TestOutcome::Failed { report, .. } = run::compared(&checked, &test, passed).outcome
    else {
        panic!("a disagreement fails the test");
    };
    assert_eq!(
        report,
        "the native run passed, but the interpreter's failed: assert failed: left 9, right 10"
    );
}

#[test]
fn accepts_a_test_text_with_the_main_run_and_each_test_result() {
    let project = TempProject::new("verify-stage");
    project.write(
        "src/main.sr",
        "let main() {\n    print(\"hi\");\n}\n\nlet square(x: i32): i32 {\n    return x * x;\n}\n",
    );
    project.write(
        "tests/main.tests.sr",
        "test \"nine\" {\n    assert(square(3) == 9);\n}\n\ntest \"ten\" {\n    assert(square(3) == 10);\n}\n",
    );
    let root = project.path().to_owned();
    let text = on_large_stack(move || crate::stage::test_text(&root));
    for line in [
        "left 0",
        "main returned \"unit\"",
        "printed \"hi\"",
        "test \"nine\" tests/main.tests.sr:1 passed",
        "test \"ten\" tests/main.tests.sr:5 failed",
        "left \"9\"",
    ] {
        assert!(
            text.lines().any(|found| found.starts_with(line)),
            "a line starting `{line}` in:\n{text}"
        );
    }
    assert!(
        text.lines()
            .any(|found| found.starts_with("Diagnostic") && found.contains("V0001")),
        "the failed pure test's V diagnostic in:\n{text}"
    );
}

mod sweep {
    use crate::driver::on_large_stack;
    use crate::driver::stage_compare::{
        compare_projects, missing_counterparts, project_inputs, struck_compiler,
    };

    /// Every test of the interpreter and the test runner has a counterpart
    /// or a named replacement in `compiler/tests/interp/` or
    /// `compiler/tests/verify.tests.sr` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_interpreter_and_runner_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read_folder = |folder: &str, suffix: &str| -> Vec<String> {
            let mut paths: Vec<_> = std::fs::read_dir(root.join(folder))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.to_string_lossy().ends_with(suffix))
                .collect();
            paths.sort();
            paths
                .iter()
                .map(|path| std::fs::read_to_string(path).unwrap())
                .collect()
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        let mut rust = read_folder("src/interp/tests", ".rs");
        rust.push(read("src/interp/table_property_tests.rs"));
        rust.push(read("src/verify/tests.rs"));
        let mut struck = read_folder("compiler/tests/interp", ".tests.sr");
        struck.push(read("compiler/tests/verify.tests.sr"));
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    /// The Struck interpreter and test runner of `compiler/` give this
    /// one's main runs and test results on every project the harness reads
    /// (04 §11.01.01).
    #[test]
    fn accepts_the_struck_test_text_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "test", &roots, |root| {
            on_large_stack(|| crate::stage::test_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck test text differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
