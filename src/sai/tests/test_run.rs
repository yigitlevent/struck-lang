//! `test.run` and `test.list` (05 §13.08).

use super::*;

const SOURCE: &str = "let square(x: i32): i32 {\n    return x * x;\n}\n\n\
     let cube(x: i32): i32 {\n    return x * x * x;\n}\n";
const TESTS: &str = "test \"squares\" {\n    assert(square(2) == 4);\n}\n\n\
     @effects(io)\ntest \"cubes\" {\n    print(\"cubing\");\n    assert(cube(2) == 9);\n}\n";

fn project() -> TempProject {
    let project = TempProject::new("sai-test-run");
    project.write("src/main.sr", SOURCE);
    project.write("tests/main.tests.sr", TESTS);
    project
}

fn function(name: &str) -> Value {
    json!({ "module": "main", "name": name, "kind": "function" })
}

/// Each test's name and outcome.
fn outcomes(report: &Value) -> Vec<(String, String)> {
    report["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|test| {
            (
                test["name"].as_str().unwrap().to_owned(),
                test["outcome"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn accepts_a_failing_assert_with_both_values() {
    let project = project();
    let report = call(&sai(&project), "test.run", json!({}));
    assert_eq!(
        outcomes(&report),
        [
            ("squares".to_owned(), "passed".to_owned()),
            ("cubes".to_owned(), "failed".to_owned())
        ],
        "{report}"
    );
    let cubes = &report["tests"][1];
    assert_eq!(cubes["left"], "8", "{report}");
    assert_eq!(cubes["right"], "9", "{report}");
    assert_eq!(cubes["printed"], json!(["cubing"]), "{report}");
    assert_eq!(cubes["line"], 6, "{report}");
    assert_eq!(report["ran"], 2, "{report}");
    assert_eq!(report["failed"], 1, "{report}");
    assert_eq!(report["not_run"], 0, "{report}");
}

#[test]
fn accepts_only_the_named_tests() {
    let project = project();
    let report = call(&sai(&project), "test.run", json!({ "tests": ["squares"] }));
    assert_eq!(
        outcomes(&report),
        [("squares".to_owned(), "passed".to_owned())],
        "{report}"
    );
}

#[test]
fn accepts_only_the_tests_a_change_reaches() {
    let project = project();
    let report = call(
        &sai(&project),
        "test.run",
        json!({ "base": { "sources": [
            { "path": "src/main.sr", "source": SOURCE.replace("return x * x;", "return x + x;") }
        ] } }),
    );
    // `square`'s body changed, which `change.analyze` doesn't report: no
    // test is reached.
    assert_eq!(report["tests"], json!([]), "{report}");
    let report = call(
        &sai(&project),
        "test.run",
        json!({ "base": { "sources": [
            { "path": "src/main.sr", "source": SOURCE.replace("let cube(x: i32): i32", "let cube(x: i64): i64") }
        ] } }),
    );
    assert_eq!(
        outcomes(&report),
        [("cubes".to_owned(), "failed".to_owned())],
        "{report}"
    );
}

#[test]
fn accepts_only_the_tests_that_reach_a_symbol() {
    let project = project();
    let report = call(
        &sai(&project),
        "test.run",
        json!({ "symbols": [function("square")] }),
    );
    assert_eq!(
        outcomes(&report),
        [("squares".to_owned(), "passed".to_owned())],
        "{report}"
    );
}

#[test]
fn accepts_the_tests_that_call_a_function() {
    let project = project();
    let listed = call(
        &sai(&project),
        "test.list",
        json!({ "symbols": [function("cube")] }),
    );
    assert_eq!(
        listed["tests"],
        json!([{ "module": "test:main", "name": "cubes", "path": "tests/main.tests.sr", "line": 6 }]),
        "{listed}"
    );
    let all = call(&sai(&project), "test.list", json!({}));
    assert_eq!(all["tests"].as_array().unwrap().len(), 2, "{all}");
}

#[test]
fn accepts_a_test_needing_native_code_as_a_native_run() {
    if !crate::native::clang_available() {
        return;
    }
    let project = TempProject::new("sai-test-native");
    project.write(
        "src/main.sr",
        "extern \"C\" {\n    @effects() import let add(a: i32, b: i32): i32;\n}\n\n\
         let caller(): i32 {\n    unsafe {\n        return add(1, 2);\n    }\n    return 0;\n}\n",
    );
    project.write(
        "tests/main.tests.sr",
        "@effects(unsafe)\ntest \"through C\" {\n    assert(caller() == 4);\n}\n",
    );
    project.write("c/add.c", "int add(int a, int b) { return a + b; }\n");
    let report = call(&sai(&project), "test.run", json!({ "link": ["c/add.c"] }));
    assert_eq!(report["tests"][0]["outcome"], "failed", "{report}");
    assert_eq!(
        (&report["tests"][0]["left"], &report["tests"][0]["right"]),
        (&json!("3"), &json!("4")),
        "{report}"
    );
    let native = call(
        &sai(&project),
        "test.run",
        json!({ "link": ["c/add.c"], "native": true }),
    );
    assert_eq!(native["tests"], report["tests"], "{native}");
}

#[test]
fn accepts_a_project_with_errors_as_its_diagnostics() {
    let project = TempProject::new("sai-test-errors");
    project.write("src/main.sr", "let square(x: i32): i32 { return true; }\n");
    project.write(
        "tests/main.tests.sr",
        "test \"t\" {\n    assert(square(1) == 1);\n}\n",
    );
    let report = call(&sai(&project), "test.run", json!({}));
    assert!(
        !report["diagnostics"].as_array().unwrap().is_empty(),
        "{report}"
    );
    assert_eq!(report["tests"], json!([]), "{report}");
}

#[test]
fn rejects_an_unknown_symbol() {
    let project = project();
    let error = sai(&project)
        .dispatch("test.run", json!({ "symbols": [function("nowhere")] }))
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "symbol.not_found", "{error:?}");
}

#[test]
fn rejects_an_unknown_parameter() {
    let project = project();
    let error = sai(&project)
        .dispatch("test.run", json!({ "only": "squares" }))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}
