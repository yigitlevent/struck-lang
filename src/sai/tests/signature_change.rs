use super::*;

const SCHEMA: &str = "type Square = { side: i32; }

impl Square = {
  let scaled(this, by: i32): i32;
}
";

const CODE: &str = "impl Square = {
  let scaled(this, by) { return this.side * by; }
}

let scale(x: i32, y: i32): i32 { return x * y; }

let noisy(): i32 {
  print(\"noisy\");
  return 1;
}

let main(): i32 {
  let s = Square { side: 2; };
  return scale(1, 2) + s.scaled(3) + Square.scaled(s, 4) + scale(noisy(), 1);
}
";

fn project(code: &str) -> TempProject {
    let project = TempProject::new("sai");
    project.write("types/main.srd", SCHEMA);
    project.write("src/main.sr", code);
    project
}

fn function(name: &str) -> Value {
    json!({ "module": "main", "name": name, "kind": "function" })
}

fn method() -> Value {
    json!({ "module": "main", "name": "Square.scaled", "kind": "method" })
}

fn change(sai: &Sai, symbol: Value, parameters: Value) -> Value {
    call(
        sai,
        "signature.change",
        json!({ "symbol": symbol, "parameters": parameters }),
    )
}

fn refusal(sai: &Sai, params: Value) -> SaiError {
    match sai.dispatch("signature.change", params) {
        Err(SaiCallError::Operation(error)) => error,
        other => panic!("a refusal {other:?}"),
    }
}

/// The ranges of every use of the function or method `name` of
/// `src/main.sr`, as `symbol.references` finds them.
fn uses(project: &TempProject, name: &str) -> Vec<Value> {
    let text = read(project, "src/main.sr");
    let needle = format!("let {name}(");
    let offset = text
        .find(&needle)
        .unwrap_or_else(|| panic!("{needle} in {text}"))
        + 4;
    let result = call(
        &sai(project),
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    result["references"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|reference| reference["declaration"] == false)
        .cloned()
        .collect()
}

/// Changes `symbol`, then checks `symbol.references` finds as many uses as
/// before (04 §11.03.25), and gives the new `src/main.sr`.
fn changed(
    project: &TempProject,
    symbol: Value,
    needle: &str,
    parameters: Value,
) -> (Value, String) {
    let before = uses(project, needle).len();
    let result = change(&sai(project), symbol, parameters);
    assert_eq!(
        uses(project, needle).len(),
        before,
        "the same uses {result:?}"
    );
    (result, read(project, "src/main.sr"))
}

#[test]
fn accepts_renaming_a_parameter_and_its_uses() {
    let project = project(CODE);
    let (result, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x", "name": "a" }, { "from": "y" } ]),
    );
    assert!(
        code.contains("let scale(a: i32, y: i32): i32 { return a * y; }"),
        "{code}"
    );
    assert!(code.contains("scale(1, 2)"), "calls unchanged {code}");
    assert_eq!(result["diagnostics"], json!([]), "{result:?}");
}

#[test]
fn accepts_reordering_parameters_and_arguments() {
    let project = project(CODE);
    let (_, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "y" }, { "from": "x" } ]),
    );
    assert!(code.contains("let scale(y: i32, x: i32): i32"), "{code}");
    assert!(code.contains("scale(2, 1)"), "{code}");
    assert!(code.contains("scale(1, noisy())"), "{code}");
}

#[test]
fn accepts_retyping_a_parameter_with_the_errors_it_leaves() {
    let project = project(CODE);
    let (result, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x", "type": "i64" }, { "from": "y" } ]),
    );
    assert!(code.contains("let scale(x: i64, y: i32): i32"), "{code}");
    assert!(
        !result["diagnostics"].as_array().unwrap().is_empty(),
        "i64 times i32 {result:?}"
    );
}

#[test]
fn accepts_changing_a_mode_and_the_marks_at_calls() {
    let code = CODE.replace("return scale(1, 2)", "let mut n = 1;\n  return scale(n, 2)");
    let project = project(&code);
    let (_, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x", "mode": "mut" }, { "from": "y" } ]),
    );
    assert!(
        code.contains("let scale(mut x: i32, y: i32): i32"),
        "{code}"
    );
    assert!(code.contains("scale(mut n, 2)"), "{code}");
}

#[test]
fn accepts_adding_a_parameter_with_its_argument() {
    let project = project(CODE);
    let (result, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x" }, { "from": "y" },
                { "name": "z", "type": "i32", "argument": "0" } ]),
    );
    assert!(
        code.contains("let scale(x: i32, y: i32, z: i32): i32"),
        "{code}"
    );
    assert!(code.contains("scale(1, 2, 0)"), "{code}");
    assert!(code.contains("scale(noisy(), 1, 0)"), "{code}");
    assert_eq!(result["diagnostics"], json!([]), "{result:?}");
}

#[test]
fn accepts_removing_a_parameter_whose_arguments_only_read() {
    let project = project(CODE);
    let (result, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x" } ]),
    );
    assert!(code.contains("let scale(x: i32): i32"), "{code}");
    assert!(code.contains("scale(1)"), "{code}");
    assert!(code.contains("scale(noisy())"), "{code}");
    assert!(
        !result["diagnostics"].as_array().unwrap().is_empty(),
        "the body still names y {result:?}"
    );
}

#[test]
fn rejects_removing_a_parameter_whose_argument_has_an_effect() {
    let project = project(CODE);
    let error = refusal(
        &sai(&project),
        json!({ "symbol": function("scale"), "parameters": [ { "from": "y" } ] }),
    );
    assert_eq!(error.sai_code, "signature.effectful_argument", "{error:?}");
    assert_eq!(error.details["parameter"], "x", "{error:?}");
    assert_eq!(read(&project, "src/main.sr"), CODE, "nothing written");
}

#[test]
fn accepts_a_call_in_a_pipeline_stage() {
    let code = CODE.replace(
        "return scale(1, 2)",
        "let piped = 5 |> scale(6);\n  let filled = 7 |> scale(8, $);\n  return piped + filled + scale(1, 2)",
    );
    let project = project(&code);
    let (_, code) = changed(
        &project,
        function("scale"),
        "scale",
        json!([ { "from": "x" }, { "from": "y" },
                { "name": "z", "type": "i32", "argument": "0" } ]),
    );
    assert!(code.contains("5 |> scale(6, 0)"), "{code}");
    assert!(code.contains("7 |> scale(8, $, 0)"), "{code}");
}

#[test]
fn rejects_moving_the_piped_parameter() {
    let code = CODE.replace(
        "return scale(1, 2)",
        "let piped = 5 |> scale(6);\n  return piped + scale(1, 2)",
    );
    let project = project(&code);
    let error = refusal(
        &sai(&project),
        json!({ "symbol": function("scale"),
                "parameters": [ { "from": "y" }, { "from": "x" } ] }),
    );
    assert_eq!(error.sai_code, "signature.unsupported_call", "{error:?}");
}

#[test]
fn accepts_a_method_with_its_schema_signature_and_both_call_forms() {
    let project = project(CODE);
    let (result, code) = changed(
        &project,
        method(),
        "scaled",
        json!([ { "from": "by" }, { "name": "extra", "type": "i32", "argument": "0" } ]),
    );
    assert!(
        read(&project, "types/main.srd").contains("let scaled(this, by: i32, extra: i32): i32;"),
        "{}",
        read(&project, "types/main.srd")
    );
    assert!(code.contains("let scaled(this, by, extra) {"), "{code}");
    assert!(code.contains("s.scaled(3, 0)"), "{code}");
    assert!(code.contains("Square.scaled(s, 4, 0)"), "{code}");
    assert_eq!(result["diagnostics"], json!([]), "{result:?}");
}

#[test]
fn accepts_renaming_a_method_parameter_in_both_files() {
    let project = project(CODE);
    let (_, code) = changed(
        &project,
        method(),
        "scaled",
        json!([ { "from": "by", "name": "factor" } ]),
    );
    assert!(
        read(&project, "types/main.srd").contains("let scaled(this, factor: i32): i32;"),
        "{}",
        read(&project, "types/main.srd")
    );
    assert!(
        code.contains("let scaled(this, factor) { return this.side * factor; }"),
        "{code}"
    );
}

#[test]
fn accepts_a_dry_run_writing_nothing() {
    let project = project(CODE);
    let result = call(
        &sai(&project),
        "signature.change",
        json!({ "symbol": function("scale"), "dry_run": true,
                "parameters": [ { "from": "y" }, { "from": "x" } ] }),
    );
    assert!(
        !result["edits"].as_array().unwrap().is_empty(),
        "{result:?}"
    );
    assert_eq!(read(&project, "src/main.sr"), CODE, "nothing written");
}

#[test]
fn accepts_an_unchanged_list_writing_nothing() {
    let project = project(CODE);
    let result = change(
        &sai(&project),
        function("scale"),
        json!([ { "from": "x" }, { "from": "y" } ]),
    );
    assert_eq!(result["edits"], json!([]), "{result:?}");
    assert_eq!(read(&project, "src/main.sr"), CODE, "nothing written");
}

#[test]
fn rejects_a_stale_expected_snapshot() {
    let project = project(CODE);
    let error = refusal(
        &sai(&project),
        json!({ "symbol": function("scale"), "expected_snapshot": "stale",
                "parameters": [ { "from": "y" }, { "from": "x" } ] }),
    );
    assert_eq!(error.sai_code, "snapshot.mismatch", "{error:?}");
}

#[test]
fn rejects_an_unknown_or_repeated_parameter() {
    let project = project(CODE);
    let sai = sai(&project);
    for parameters in [
        json!([ { "from": "w" } ]),
        json!([ { "from": "x" }, { "from": "x" } ]),
        json!([ { "from": "x" }, { "from": "y", "name": "x" } ]),
        json!([ { "from": "x", "name": "not a name" } ]),
        json!([ { "from": "x", "type": "i32<" } ]),
    ] {
        let error = refusal(
            &sai,
            json!({ "symbol": function("scale"), "parameters": parameters }),
        );
        assert_eq!(
            error.sai_code, "signature.invalid",
            "{parameters} {error:?}"
        );
    }
}

#[test]
fn rejects_a_new_parameter_without_its_argument_or_type() {
    let project = project(CODE);
    let sai = sai(&project);
    for added in [
        json!({ "name": "z", "type": "i32" }),
        json!({ "name": "z", "argument": "0" }),
    ] {
        let error = refusal(
            &sai,
            json!({ "symbol": function("scale"),
                    "parameters": [ { "from": "x" }, { "from": "y" }, added ] }),
        );
        assert_eq!(error.sai_code, "signature.invalid", "{error:?}");
    }
}

#[test]
fn rejects_a_symbol_that_is_not_a_function() {
    let project = project(CODE);
    let error = refusal(
        &sai(&project),
        json!({ "symbol": { "module": "main", "name": "Square", "kind": "type" },
                "parameters": [] }),
    );
    assert_eq!(error.sai_code, "signature.unsupported", "{error:?}");
}

#[test]
fn rejects_a_function_named_as_a_value_when_its_type_changes() {
    let code = CODE.replace("return scale(1, 2)", "let f = scale;\n  return f(1, 2)");
    let project = project(&code);
    let error = refusal(
        &sai(&project),
        json!({ "symbol": function("scale"),
                "parameters": [ { "from": "y" }, { "from": "x" } ] }),
    );
    assert_eq!(error.sai_code, "signature.unsupported_call", "{error:?}");
}
