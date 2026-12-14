use super::*;
use crate::diagnostic::{Diagnostic, RepairCertainty};

/// The resolver's diagnostics for `src/main.sr` holding `source`.
fn resolved(source: &str) -> Vec<Diagnostic> {
    let project = TempProject::new("resolver-testing");
    project.write("src/main.sr", source);
    resolve_project(&load_project(&project.0).unwrap()).diagnostics
}

/// `source` with `repair`'s edits applied, last first.
fn repaired(source: &str, diagnostic: &Diagnostic) -> String {
    let mut edits = diagnostic.repairs[0].edits.clone();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.range.start_byte));
    let mut out = source.to_owned();
    for edit in edits {
        out.replace_range(
            edit.range.start_byte as usize..edit.range.end_byte as usize,
            &edit.replacement,
        );
    }
    out
}

#[test]
fn rejects_test_as_a_parameter_name_with_a_rename_of_every_use() {
    let source = "let skip(start: i32, test: i32): i32 {\n    return test + test + start;\n}\n\
                  let main(): i32 {\n    return skip(1, 2);\n}\n";
    let diagnostics = resolved(source);
    assert!(
        diagnostics.len() == 3 && diagnostics.iter().all(|d| d.code == "P0025"),
        "the declaration and both uses {diagnostics:?}"
    );
    for diagnostic in &diagnostics {
        let repair = &diagnostic.repairs[0];
        assert!(
            repair.certainty == RepairCertainty::Proven && repair.edits.len() == 3,
            "each one renames all three {repair:?}"
        );
    }
    let fixed = repaired(source, &diagnostics[0]);
    assert!(
        fixed.contains("check: i32") && fixed.contains("return check + check + start;"),
        "renamed to `check` {fixed:?}"
    );
    assert!(
        resolved(&fixed).is_empty(),
        "the renamed file resolves {fixed:?}"
    );
}

#[test]
fn rejects_test_as_a_name_beside_check_with_check2() {
    let source = "let check(): i32 {\n    return 1;\n}\n\
                  let skip(test: i32): i32 {\n    return test + check();\n}\n";
    let diagnostics = resolved(source);
    let fixed = repaired(source, &diagnostics[0]);
    assert!(
        fixed.contains("skip(check2: i32)") && fixed.contains("return check2 + check();"),
        "`check` is taken {fixed:?}"
    );
    assert!(
        resolved(&fixed).is_empty(),
        "the renamed file resolves {fixed:?}"
    );
}

#[test]
fn rejects_test_as_a_local_and_a_function_name_with_a_rename_each() {
    let source = "let test(): i32 {\n    return 1;\n}\n\
                  let main(): i32 {\n    let x = test();\n    return x;\n}\n";
    let diagnostics = resolved(source);
    assert!(
        diagnostics.len() == 2,
        "the function and its call {diagnostics:?}"
    );
    let fixed = repaired(source, &diagnostics[1]);
    assert!(
        resolved(&fixed).is_empty(),
        "the renamed file resolves {fixed:?}"
    );
}

#[test]
fn rejects_an_exported_test_name_with_a_suggested_rename_of_its_declaration() {
    let diagnostics = resolved("export let test(): i32 {\n    return 1;\n}\n");
    let repair = &diagnostics[0].repairs[0];
    assert!(
        repair.certainty == RepairCertainty::Suggested && repair.edits.len() == 1,
        "other packages may use an export {repair:?}"
    );
}

#[test]
fn rejects_a_test_outside_the_tests_tree() {
    let diagnostics = resolved("test \"circle\" {\n}\n");
    assert!(
        diagnostics.iter().any(|d| d.code == "R0025"),
        "tests live in `tests/` {diagnostics:?}"
    );
}

/// Every diagnostic of the full pipeline over `files`.
fn checked(files: &[(&str, &str)]) -> Vec<Diagnostic> {
    let project = TempProject::new("resolver-tests-tree");
    for (path, text) in files {
        project.write(path, text);
    }
    let loaded = load_project(&project.0).unwrap();
    crate::driver::on_large_stack(move || {
        let mut resolved = resolve_project(&loaded);
        let mut diagnostics = resolved.diagnostics.clone();
        diagnostics.extend(crate::driver::analyze(&mut resolved).diagnostics);
        diagnostics
    })
}

const SHAPES_TYPES: &str = "type Circle = {\n    pub radius: f32;\n}\n";
const SHAPES: &str = "let square(x: f32): f32 {\n    return x * x;\n}\n\n\
                      export let area(move c: Circle): f32 {\n    return square(c.radius) * 3.0;\n}\n";

#[test]
fn accepts_a_test_calling_a_private_function_of_its_module() {
    let diagnostics = checked(&[
        ("types/shapes.srd", SHAPES_TYPES),
        ("src/shapes.sr", SHAPES),
        (
            "tests/shapes.tests.sr",
            "test \"square\" {\n    let s = square(2.0);\n}\n",
        ),
    ]);
    assert!(
        diagnostics.is_empty(),
        "the mirror's names are in scope {diagnostics:?}"
    );
}

#[test]
fn accepts_a_test_reading_a_private_field() {
    let diagnostics = checked(&[
        ("types/shapes.srd", SHAPES_TYPES),
        ("src/shapes.sr", SHAPES),
        (
            "tests/shapes.tests.sr",
            "test \"radius\" {\n    let c = Circle { radius: 1.0 };\n    let r = c.radius;\n}\n",
        ),
    ]);
    assert!(
        diagnostics.is_empty(),
        "the mirror's types and fields {diagnostics:?}"
    );
}

#[test]
fn rejects_an_unmirrored_test_file_calling_a_private_function() {
    let diagnostics = checked(&[
        ("types/shapes.srd", SHAPES_TYPES),
        ("src/shapes.sr", SHAPES),
        (
            "tests/integration.tests.sr",
            "test \"square\" {\n    let s = square(2.0);\n}\n",
        ),
    ]);
    assert!(
        diagnostics.iter().any(|d| d.code == "R0005"),
        "no mirror, so only imports {diagnostics:?}"
    );
}

#[test]
fn accepts_an_unmirrored_test_file_importing_an_export() {
    let diagnostics = checked(&[
        ("types/shapes.srd", SHAPES_TYPES),
        ("src/shapes.sr", SHAPES),
        (
            "tests/integration.tests.sr",
            "import shapes(area);\n\ntest \"area\" {\n    let a = area(Circle { radius: 1.0 });\n}\n",
        ),
    ]);
    assert!(
        diagnostics.is_empty(),
        "an export, imported {diagnostics:?}"
    );
}

#[test]
fn rejects_an_export_in_a_test_file() {
    let diagnostics = checked(&[
        (
            "src/shapes.sr",
            SHAPES
                .replace("Circle", "f32")
                .replace("c.radius", "c")
                .as_str(),
        ),
        (
            "tests/shapes.tests.sr",
            "export let helper(): i32 {\n    return 1;\n}\n",
        ),
    ]);
    assert!(
        diagnostics.iter().any(|d| d.code == "R0026"),
        "a test file is never built {diagnostics:?}"
    );
}

#[test]
fn accepts_a_test_in_the_tests_tree() {
    let diagnostics = checked(&[
        ("src/main.sr", "let main(): i32 {\n    return 0;\n}\n"),
        (
            "tests/main.tests.sr",
            "test \"main\" {\n    let x = main();\n}\n",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_assert_outside_the_tests_tree() {
    let diagnostics = checked(&[(
        "src/main.sr",
        "let main(): unit {\n    assert(1 == 1);\n}\n",
    )]);
    assert!(
        diagnostics.iter().any(|d| d.code == "R0005"),
        "`assert` is in scope only in test modules {diagnostics:?}"
    );
}

#[test]
fn accepts_assert_without_an_effect() {
    let diagnostics = checked(&[
        ("types/shapes.srd", SHAPES_TYPES),
        ("src/shapes.sr", SHAPES),
        (
            "tests/shapes.tests.sr",
            "test \"square\" {\n    assert(square(2.0) == 4.0);\n    assert(true);\n}\n",
        ),
    ]);
    assert!(
        diagnostics.is_empty(),
        "an assert has no effect {diagnostics:?}"
    );
}
