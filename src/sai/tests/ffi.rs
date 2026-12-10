use super::*;

#[test]
fn accepts_code_check_exposes_established_ownership_and_abi_facts() {
    let project = temp_project(MOVE_AND_EXTERN_TYPES, MOVE_AND_EXTERN_SOURCE);
    let sai = sai(&project);
    let params = json!({ "project_root": project.0.to_string_lossy() });

    // The response carries the ownership facts and `extern` ABI metadata the
    // same checker emitted, alongside the diagnostics they explain.
    let result = call(&sai, "code.check", params.clone());
    assert_eq!(
        result["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
    assert!(result["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|diagnostic| diagnostic["code"] == "O0001"));

    // Ownership facts: the second `consume(value)` is a use after the first
    // move out of the local, so a move fact links the prior move location.
    let facts = result["safety_facts"].as_array().unwrap();
    assert!(!facts.is_empty());
    assert!(
        facts
            .iter()
            .any(|fact| fact["operation"] == "move"
                && !fact["related"].as_array().unwrap().is_empty())
    );
    assert!(facts.iter().all(|fact| fact["state"] != "unknown"));

    // ABI facts: `@link_name` overrides the native symbol and `mut` data is
    // recorded, sorted by (module, name, symbol).
    let externs = result["extern_items"].as_array().unwrap();
    assert_eq!(externs.len(), 2);
    assert_eq!(externs[0]["name"], "add");
    assert_eq!(externs[0]["symbol"], "add");
    assert_eq!(externs[0]["kind"], "function");
    assert_eq!(externs[0]["direction"], "import");
    assert_eq!(externs[0]["mutable"], false);
    assert_eq!(externs[1]["name"], "count");
    assert_eq!(externs[1]["symbol"], "counter");
    assert_eq!(externs[1]["kind"], "value");
    assert_eq!(externs[1]["mutable"], true);

    // Repeated queries return byte-identical facts.
    assert_eq!(result, call(&sai, "code.check", params));
}

#[test]
fn accepts_code_check_reports_no_facts_when_none_are_established() {
    let project = temp_project("", "let one() { return 1; }");
    let sai = sai(&project);
    let result = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    assert_eq!(result["diagnostics"], json!([]));
    assert_eq!(result["safety_facts"], json!([]));
    assert_eq!(result["extern_items"], json!([]));
}

#[test]
fn accepts_imports_from_a_file_with_a_parse_error() {
    let project = TempProject::new("sai-broken-import");
    project.write(
        "src/helpers.sr",
        "export let one(): i32 { return 1; }\nlet broken(): i32 { let a = (1 + ; return 0; }\n",
    );
    project.write(
        "src/main.sr",
        "import helpers(one);\nlet main(): i32 { return one(); }\n",
    );
    let sai = sai(&project);
    let codes = codes(&call(&sai, "code.check", json!({})));
    assert!(
        codes.iter().all(|(_, path)| path == "src/helpers.sr")
            && codes.iter().any(|(code, _)| code.starts_with('P')),
        "only the parse error, in helpers.sr {codes:?}"
    );
}

#[test]
fn rejects_a_parse_error_without_follow_on_errors() {
    let types = "type Point = { x: i32; y: i32; }";
    let project = temp_project(types, BROKEN_STATEMENT);
    let sai = sai(&project);
    let codes = codes(&call(&sai, "code.check", json!({})));
    assert!(
        !codes.is_empty() && codes.iter().all(|(code, _)| code.starts_with('P')),
        "only the parse error, not `missing`'s {codes:?}"
    );
}
