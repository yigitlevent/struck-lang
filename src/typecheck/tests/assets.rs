//! `Asset.bytes` (02 §08.02.03): a file the manifest lists, built into
//! the program, read by a name the checker knows.

use super::*;

const MANIFEST: &str =
    r#"{ "name": "demo", "version": "0.1.0", "assets": { "greeting": "greeting.txt" } }"#;

fn with_asset(source: &str) -> TempProject {
    let project = TempProject::with_source("assets", source);
    project.write("struck.json", MANIFEST);
    project.write("assets/greeting.txt", "hello");
    project
}

/// Each diagnostic's code and the text of `src/main.sr` it points at.
fn found(project: &TempProject, source: &str) -> Vec<(String, String)> {
    let loaded = load_project(project.path()).expect("loads");
    let checked = crate::driver::check_project(loaded);
    checked
        .analysis
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let range = &diagnostic.primary;
            let text = source
                .get(range.start_byte as usize..range.end_byte as usize)
                .unwrap_or("?");
            (diagnostic.code.clone(), text.to_owned())
        })
        .collect()
}

#[test]
fn accepts_reading_a_listed_asset() {
    let source = "let main(): i32 {\n  let b: Slice<u8> = Asset.bytes(\"greeting\");\n  return i32.from(b[0]) + i32.fromLossy(Slice.len(b));\n}\n";
    let project = with_asset(source);
    let found = found(&project, source);
    assert!(found.is_empty(), "a listed asset reads {found:?}");
}

#[test]
fn accepts_returning_an_asset_from_a_function() {
    let source = "let greeting(): Slice<u8> { return Asset.bytes(\"greeting\"); }\nlet main(): i32 { return i32.from(greeting()[1]); }\n";
    let project = with_asset(source);
    let found = found(&project, source);
    assert!(
        found.is_empty(),
        "the bytes live for the whole program {found:?}"
    );
}

#[test]
fn rejects_an_asset_name_the_manifest_does_not_list() {
    let source = "let main(): i32 { let b = Asset.bytes(\"font\"); return 0; }\n";
    let project = with_asset(source);
    let found = found(&project, source);
    assert_eq!(
        found,
        vec![("T0098".to_owned(), "\"font\"".to_owned())],
        "{found:?}"
    );
}

#[test]
fn rejects_an_asset_name_that_is_not_a_literal() {
    let source =
        "let main(): i32 { let name = \"greeting\"; let b = Asset.bytes(name); return 0; }\n";
    let project = with_asset(source);
    let found = found(&project, source);
    assert_eq!(
        found,
        vec![("T0098".to_owned(), "name".to_owned())],
        "{found:?}"
    );
}

// A value of `Asset.bytes` has no literal name to read.
#[test]
fn rejects_an_asset_read_named_as_a_value() {
    let source = "let ap<F: Fn(str) -> Slice<u8>>(move f: F): usize { return Slice.len(f(\"greeting\")); }\nlet main(): usize { return ap(Asset.bytes); }\n";
    let project = with_asset(source);
    let found = found(&project, source);
    assert_eq!(
        found,
        vec![("T0098".to_owned(), "Asset.bytes".to_owned())],
        "{found:?}"
    );
}

#[test]
fn rejects_an_asset_without_a_manifest() {
    let source = "let main(): i32 { let b = Asset.bytes(\"greeting\"); return 0; }\n";
    let project = TempProject::with_source("assets", source);
    let found = found(&project, source);
    assert_eq!(
        found,
        vec![("T0098".to_owned(), "\"greeting\"".to_owned())],
        "{found:?}"
    );
}
