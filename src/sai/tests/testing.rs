use super::*;

const TESTED_SOURCE: &str = "let double(n: i32): i32 {\n    return n * 2;\n}\n";
const TESTS: &str = "test \"doubles\" {\n    assert(double(2) == 4);\n}\n\n@effects(alloc)\ntest \"doubles zero\" {\n    let held = Box.new(0);\n    assert(double(0) == 0);\n}\n";

fn tested_project() -> TempProject {
    let project = TempProject::with_source("sai-testing", TESTED_SOURCE);
    project.write("tests/main.tests.sr", TESTS);
    project
}

fn tests_at(sai: &Sai, needle: &str) -> Value {
    let offset = TESTS.find(needle).expect("needle");
    call(
        sai,
        "symbol.at",
        json!({ "path": "tests/main.tests.sr", "offset": offset }),
    )["target"]
        .clone()
}

#[test]
fn accepts_test_blocks_as_document_symbols() {
    let project = tested_project();
    let sai = sai(&project);
    let outline = call(
        &sai,
        "symbol.outline",
        json!({ "path": "tests/main.tests.sr" }),
    );
    let symbols = outline["symbols"].as_array().cloned().unwrap_or_default();
    let names = symbols
        .iter()
        .map(|symbol| (symbol["name"].clone(), symbol["kind"].clone()))
        .collect::<Vec<_>>();
    assert!(
        names
            == vec![
                (json!("doubles"), json!("test")),
                (json!("doubles zero"), json!("test"))
            ],
        "each test by its written name, in order {outline}"
    );
    let name_range = &symbols[0]["name_range"];
    let (start, end) = (
        name_range["start_byte"].as_u64().unwrap() as usize,
        name_range["end_byte"].as_u64().unwrap() as usize,
    );
    assert!(
        &TESTS[start..end] == "\"doubles\"",
        "the name's range is the written name {outline}"
    );
    let range = &symbols[1]["range"];
    assert!(
        TESTS[range["start_byte"].as_u64().unwrap() as usize..].starts_with("@effects(alloc)"),
        "the range holds the attributes {outline}"
    );

    let source = call(&sai, "symbol.outline", json!({ "path": "src/main.sr" }));
    assert!(
        source["symbols"][0]["name"] == "double" && source["symbols"][0]["kind"] == "function",
        "a module's functions {source}"
    );
}

#[test]
fn accepts_go_to_definition_from_a_test_into_its_module() {
    let project = tested_project();
    let sai = sai(&project);
    let target = tests_at(&sai, "double(2)");
    assert!(
        target["kind"] == "function"
            && target["declarations"][0]["path"] == "src/main.sr"
            && target["declarations"][0]["start_byte"] == 0,
        "the mirror's function {target}"
    );
}

#[test]
fn accepts_symbol_at_a_test_name_with_its_effects() {
    let project = tested_project();
    let sai = sai(&project);
    let target = tests_at(&sai, "zero\"");
    assert!(
        target["kind"] == "test"
            && target["name"] == "doubles zero"
            && target["effects"] == json!(["alloc"])
            && target["declarations"][0]["path"] == "tests/main.tests.sr",
        "the test, its written name and its effects {target}"
    );
}

#[test]
fn rejects_symbol_outline_of_a_missing_file() {
    let project = tested_project();
    let sai = sai(&project);
    let error = sai
        .dispatch("symbol.outline", json!({ "path": "src/nowhere.sr" }))
        .expect_err("no such file");
    assert!(
        format!("{error:?}").contains("not_found"),
        "a missing file {error:?}"
    );
}
