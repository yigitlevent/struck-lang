//! 06 §15.08 "Pipeline-directed names", on the fixtures of the
//! `pipeline-names` conformance folder.

use crate::driver::test_helpers::{check_source, codes};

fn fixture(mode: &str, name: &str) -> (String, String) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/pipeline-names")
        .join(mode)
        .join(name);
    let types = std::fs::read_to_string(root.join("types/main.srd")).unwrap_or_default();
    let source = std::fs::read_to_string(root.join("src/main.sr")).unwrap();
    (types, source)
}

fn accepts(name: &str) {
    let (types, source) = fixture("valid", name);
    let diagnostics = check_source(&types, &source);
    assert!(
        diagnostics.is_empty(),
        "`{name}` checks with no diagnostic: {diagnostics:#?}"
    );
}

/// The one diagnostic of an invalid fixture, and the text its range covers.
fn rejects(name: &str) -> (String, String, String) {
    let (types, source) = fixture("invalid", name);
    let diagnostics = check_source(&types, &source);
    assert_eq!(
        codes(&diagnostics).len(),
        1,
        "one diagnostic: {diagnostics:#?}"
    );
    let diagnostic = &diagnostics[0];
    let range = &diagnostic.primary;
    let text = source[range.start_byte as usize..range.end_byte as usize].to_owned();
    (diagnostic.code.clone(), diagnostic.message.clone(), text)
}

#[test]
fn accepts_short_stages_on_a_vec_and_a_slice() {
    accepts("collections");
}

#[test]
fn accepts_short_stages_on_an_option_and_a_result() {
    accepts("option-and-result");
}

#[test]
fn accepts_short_stages_on_a_table() {
    accepts("table");
}

#[test]
fn accepts_short_stages_on_a_user_type() {
    accepts("user-type");
}

#[test]
fn accepts_a_local_name_over_the_namespace() {
    accepts("local-name-wins");
}

#[test]
fn accepts_a_stage_whose_value_is_typed_by_a_later_use() {
    accepts("type-from-later-use");
}

#[test]
fn rejects_a_stage_name_in_no_namespace() {
    let (code, message, text) = rejects("name-in-no-namespace");
    assert_eq!(
        (code.as_str(), text.as_str()),
        ("R0005", "total"),
        "{message}"
    );
    assert!(
        message.contains("`Vec` and `Slice` have no function `total`"),
        "the message lists the namespaces searched: {message}"
    );
}

#[test]
fn rejects_a_stage_whose_function_takes_another_value() {
    let (code, message, text) = rejects("function-takes-another-value");
    assert_eq!(
        (code.as_str(), text.as_str()),
        ("T0085", "withCapacity"),
        "{message}"
    );
}

// The example of 06 §15.08 "Pipeline-directed names".
#[test]
fn accepts_a_chain_of_short_stages() {
    let diagnostics = check_source(
        "",
        "let isEven(n: i32): bool { return n % 2 == 0; }\n\
         let double(move n: i32): i32 { return n * 2; }\n\
         let main(): i32 {\n\
           let mut numbers: Vec<i32> = Vec.new();\n\
           numbers |> push(mut $, 4);\n\
           return numbers |> filter(move $, isEven) |> map(double) |> sum;\n\
         }\n",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}
