use super::*;
use crate::resolver::SymbolKind;

/// Checks a project whose `tests/main.tests.sr` holds `tests` and runs its
/// first test.
fn run_test(source: &str, tests: &str) -> Run {
    let project = TempProject::new("interp-test");
    project.write("src/main.sr", source);
    project.write("tests/main.tests.sr", tests);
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
        let first = SymbolKey {
            module: vec!["test".to_owned(), "main".to_owned()],
            name: "test#0".to_owned(),
            kind: SymbolKind::Function,
        };
        let program = crate::interp::ir::TestProgram::new(&checked, std::slice::from_ref(&first));
        let run = Runner::new(&checked, &program).run(&first, Limits::default());
        assert_pinned_run(&run, &root, &name, "test#0");
        run
    })
}

const SQUARE: &str = "let square(x: i32): i32 {\n    return x * x;\n}\n";

#[test]
fn accepts_a_failing_assert_with_both_sides() {
    let run = run_test(
        SQUARE,
        "test \"square\" {\n    assert(square(3) == 10);\n}\n",
    );
    let Outcome::Aborted(Abort::Assert { left, right, .. }) = &run.outcome else {
        panic!("a false assert ends the run {run:?}");
    };
    assert_eq!(
        (left.as_deref(), right.as_deref()),
        (Some("9"), Some("10")),
        "the rendered sides {run:?}"
    );
    assert_eq!(
        run.report.as_deref(),
        Some("assert failed at tests/main.tests.sr:2:5: left 9, right 10"),
        "{run:?}"
    );
}

#[test]
fn accepts_an_assert_on_a_plain_bool_with_no_sides() {
    let run = run_test(
        SQUARE,
        "test \"plain\" {\n    let ok = square(2) > 5;\n    assert(ok);\n}\n",
    );
    let Outcome::Aborted(Abort::Assert { left, right, .. }) = &run.outcome else {
        panic!("a false assert ends the run {run:?}");
    };
    assert!(
        left.is_none() && right.is_none(),
        "no sides to show {run:?}"
    );
    assert_eq!(
        run.report.as_deref(),
        Some("assert failed at tests/main.tests.sr:3:5"),
        "{run:?}"
    );
}

#[test]
fn accepts_each_side_evaluated_once() {
    let run = run_test(
        "let noisy(x: i32): i32 {\n    print(\"side\");\n    return x;\n}\n",
        "@effects(io) test \"once\" {\n    assert(noisy(1) == noisy(1));\n    assert(noisy(2) != noisy(3));\n}\n",
    );
    assert!(
        matches!(run.outcome, Outcome::Returned(_)),
        "both hold {run:?}"
    );
    assert_eq!(run.printed.len(), 4, "each side once {run:?}");
}
