use super::*;

fn format_error(sai: &Sai, params: Value) -> SaiError {
    match sai.dispatch("code.format", params) {
        Err(SaiCallError::Operation(error)) => error,
        other => panic!("expected a refused format, got {other:?}"),
    }
}

const MESSY_TYPES: &str = "type Point = { x: i32; y: i32; }\n";
const MESSY_SOURCE: &str = "let main(): i32 {   return 0; }\n";

// 06 §15.15: `code.format` writes each file in the canonical layout.
#[test]
fn accepts_formatting_the_project_in_place() {
    let project = TempProject::with_files("sai", MESSY_TYPES, MESSY_SOURCE);
    let sai = sai(&project);
    let result = call(&sai, "code.format", json!({}));
    let types = read(&project, "types/main.srd");
    let code = read(&project, "src/main.sr");
    assert!(
        types == "type Point = {\n  x: i32;\n  y: i32;\n}\n",
        "types {types:?}"
    );
    assert!(code == "let main(): i32 { return 0; }\n", "code {code:?}");
    assert!(
        result["edits"]
            .as_array()
            .is_some_and(|edits| edits.len() == 2),
        "{result}"
    );
    assert!(result["skipped"] == json!([]), "{result}");
    let again = call(&sai, "code.format", json!({}));
    assert!(
        again["edits"] == json!([]),
        "formatting twice changes nothing {again}"
    );
}

#[test]
fn accepts_a_format_dry_run_with_overlays_writing_nothing() {
    let project = TempProject::with_files("sai", MESSY_TYPES, MESSY_SOURCE);
    let sai = sai(&project);
    let result = call(
        &sai,
        "code.format",
        json!({
            "path": "src/main.sr",
            "dry_run": true,
            "sources": [{ "path": "src/main.sr", "source": "let main(): i32 { return 1 ; }" }]
        }),
    );
    let edits = result["edits"].as_array().cloned().unwrap_or_default();
    assert!(edits.len() == 1, "one file asked for {result}");
    assert!(
        edits[0]["replacement"] == "let main(): i32 { return 1; }\n",
        "the overlay's text is formatted {result}"
    );
    assert!(
        read(&project, "src/main.sr") == MESSY_SOURCE,
        "nothing written"
    );
}

#[test]
fn rejects_formatting_a_file_with_a_parse_error() {
    let project = TempProject::with_files("sai", MESSY_TYPES, "let main(): i32 { return 0 }\n");
    let sai = sai(&project);
    let error = format_error(&sai, json!({ "path": "src/main.sr" }));
    assert!(error.sai_code == "format.unavailable", "{error:?}");
    assert!(error.details["reason"] == "syntax_error", "{error:?}");
    let result = call(&sai, "code.format", json!({}));
    assert!(
        result["skipped"] == json!([{ "path": "src/main.sr", "reason": "syntax_error" }]),
        "the whole project skips it {result}"
    );
    assert!(
        read(&project, "src/main.sr") == "let main(): i32 { return 0 }\n",
        "left alone"
    );
}

#[test]
fn rejects_format_overlays_without_dry_run() {
    let project = TempProject::with_files("sai", MESSY_TYPES, MESSY_SOURCE);
    let sai = sai(&project);
    let error = sai.dispatch(
        "code.format",
        json!({ "sources": [{ "path": "src/main.sr", "source": "" }] }),
    );
    assert!(
        matches!(&error, Err(SaiCallError::InvalidParams(message)) if message.contains("dry_run")),
        "{error:?}"
    );
}

// 05 §13.08: a test file is formatted with the project's other modules.
#[test]
fn accepts_formatting_a_test_file() {
    let project = TempProject::with_source("sai", "let main(): i32 {\n    return 0;\n}\n");
    project.write(
        "tests/main.tests.sr",
        "test   \"main\" { let x = main(); }\n",
    );
    let sai = sai(&project);
    let result = call(&sai, "code.format", json!({}));
    let tests = read(&project, "tests/main.tests.sr");
    assert!(
        tests == "test \"main\" {\n  let x = main();\n}\n",
        "the test file in the canonical layout {tests:?} {result}"
    );
}

// 04 §11.03.10: with `dry_run`, a `path` that is no project source path
// and that an overlay names is formatted alone, as an editor's text.
#[test]
fn accepts_formatting_an_overlay_that_is_no_module() {
    let project = TempProject::with_files("sai", MESSY_TYPES, MESSY_SOURCE);
    let sai = sai(&project);
    let result = call(
        &sai,
        "code.format",
        json!({
            "path": "stl/src/core/core.sr",
            "dry_run": true,
            "sources": [{ "path": "stl/src/core/core.sr", "source": "let one(): i32 {   return 1; }" }]
        }),
    );
    let edits = result["edits"].as_array().cloned().unwrap_or_default();
    assert!(
        edits.len() == 1
            && edits[0]["range"]["path"] == "stl/src/core/core.sr"
            && edits[0]["replacement"] == "let one(): i32 { return 1; }\n",
        "the overlay's text alone, at its path {result}"
    );
    assert!(
        read(&project, "src/main.sr") == MESSY_SOURCE,
        "nothing written"
    );
}

#[test]
fn rejects_formatting_a_path_that_is_no_module_and_no_overlay() {
    let project = TempProject::with_files("sai", MESSY_TYPES, MESSY_SOURCE);
    let sai = sai(&project);
    let error = sai.dispatch(
        "code.format",
        json!({ "path": "stl/src/core/core.sr", "dry_run": true, "sources": [] }),
    );
    assert!(error.is_err(), "{error:?}");
}

// 02 §08.02: every layer file of the prelude lays out alone.
#[test]
fn accepts_formatting_every_prelude_layer_file_alone() {
    let stl = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("compiler/assets/stl");
    for layer in crate::project::PRELUDE_LAYERS {
        for file in [
            format!("types/core/{layer}.srd"),
            format!("src/core/{layer}.sr"),
        ] {
            let Ok(text) = std::fs::read_to_string(stl.join(&file)) else {
                continue;
            };
            let source = crate::source::SourceFile::new(format!("stl/{file}"), text)
                .expect("a layer file fits a source file");
            let formatted = crate::format::format(&source);
            assert!(formatted.is_ok(), "{file}: {formatted:?}");
        }
    }
}
