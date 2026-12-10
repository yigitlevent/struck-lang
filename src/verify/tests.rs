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

#[test]
fn accepts_an_effectful_test_not_run_by_check() {
    let (diagnostics, left) = checked(
        SQUARE,
        "@effects(io) test \"printed\" {\n    print(\"x\");\n    assert(square(3) == 10);\n}\n",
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
