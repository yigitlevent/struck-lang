//! Text operations (02 §07.06.15), natively and interpreted: each
//! `text/valid/` fixture returns, natively, the text its manifest entry pins
//! for the interpreter.

use super::{aborts, returns, returns_project};

/// Runs the fixture natively and compares with its pinned run.
fn returns_pinned(name: &str) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let source = std::fs::read_to_string(root.join(format!(
        "tests/fixtures/conformance/text/valid/{name}/src/main.sr"
    )))
    .unwrap();
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("tests/fixtures/conformance/manifest.json")).unwrap(),
    )
    .unwrap();
    let id = format!("text-valid-{name}");
    let returns = manifest["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id.as_str())
        .and_then(|entry| entry["run"]["returns"].as_str())
        .unwrap_or_else(|| panic!("no pinned run for {id}"))
        .to_string();
    returns_project("", &source, &returns);
}

#[test]
fn accepts_trim_and_slice_natively() {
    returns_pinned("trim-and-slice");
}

#[test]
fn accepts_split_and_lines_natively() {
    returns_pinned("split-and-lines");
}

#[test]
fn accepts_str_methods_on_a_string_natively() {
    returns_pinned("string-receiver");
}

// A byte of a text in constant time, which `slice` checks its ends with
// (02 §07.06.05).
#[test]
fn accepts_the_byte_at_an_offset_natively() {
    returns_project(
        "",
        "let main(): u32 { let t = \"aé\"; \
         return u32.from(String.byteAt(t, 0)) * 65536 + u32.from(String.byteAt(t, 1)) * 256 \
         + u32.from(String.byteAt(t, 2)); }",
        &(97 * 65536 + 0xC3 * 256 + 0xA9).to_string(),
    );
}

#[test]
fn rejects_a_byte_past_the_end_natively() {
    if let Some((did, _)) = super::compare("let main(): u8 { return String.byteAt(\"ab\", 2); }") {
        assert!(
            matches!(&did, super::Did::Aborted(text) if text.contains("index") && text.contains("1:")),
            "{did:?}"
        );
    }
}

#[test]
fn rejects_an_empty_separator_natively() {
    aborts(
        "let main(): usize { return \"ab\".split(\"\") |> Sequence.count(); }",
        "panic at src/main.sr:1:28: an empty separator",
    );
}

#[test]
fn rejects_an_empty_pattern_natively() {
    aborts(
        "let main(): String { return \"ab\".replace(\"\", \"x\"); }",
        "panic at src/main.sr:1:29: an empty separator",
    );
}

#[test]
fn accepts_searches_natively() {
    returns_pinned("searches");
}

#[test]
fn accepts_replace_repeat_case_and_join_natively() {
    returns_pinned("replace-and-join");
}

#[test]
fn accepts_integer_parsing_natively() {
    returns_pinned("parse-integers");
}

#[test]
fn accepts_float_parsing_natively() {
    returns_pinned("parse-floats");
}

#[test]
fn accepts_a_float_round_trip_natively() {
    returns_pinned("float-round-trip");
}

/// 10,000 bit patterns of each type, natively only: the interpreter runs
/// the fixture's 200.
#[test]
fn accepts_a_float_round_trip_of_ten_thousand_patterns_natively() {
    if !crate::native::clang_available() {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = std::fs::read_to_string(
        root.join("tests/fixtures/conformance/text/valid/float-round-trip/src/main.sr"),
    )
    .unwrap();
    let source = fixture.replace("let count: u32 = 200;", "let count: u32 = 10000;");
    assert!(source != fixture, "the fixture names its count");
    let project = crate::test_support::TempProject::with_source("float-round-trip", &source);
    let loaded = crate::project::load_project(project.path()).unwrap();
    let returned = crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(loaded);
        let native = crate::native::build_and_run(&checked, "main", "-O2", None).unwrap();
        super::Did::of_native(&native)
    });
    assert_eq!(
        returned,
        Some(super::Did::Returned("\"19948 0\"".to_owned())),
        "every pattern reads back {returned:?}"
    );
}

#[test]
fn accepts_utf8_decoding_of_valid_invalid_and_truncated_bytes_natively() {
    returns_pinned("utf8-decoding");
}

#[test]
fn accepts_a_matched_optional_view_natively() {
    returns(
        "let make(text: str): Option<str> { return Option.Some { value: text }; }\
         let cut(text: str): str {\
           return match (make(text)) {\
             | Option.Some some => { some.value }\
             | Option.None => { \"\" }\
           };\
         }\
         let main(): usize { return String.len(cut(\"bcd\")); }",
        "3",
    );
}
