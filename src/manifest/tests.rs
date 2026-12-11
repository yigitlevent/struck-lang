use std::collections::BTreeMap;

use super::{
    bless, changed_fixtures, declared_effects_pins, effects_pin_target, missing_effects_pins,
    FixtureActual,
};
use serde_json::json;

/// A minimal manifest with one valid and one invalid fixture, already in
/// the stable blessed form (2-space indent, trailing newline).
fn sample_manifest() -> String {
    let manifest = json!({
        "schema_version": 1,
        "projects": [
            {
                "id": "sample-valid",
                "concern": "run",
                "mode": "valid",
                "source": "tests/fixtures/conformance/run/valid/returns-value/src/main.sr",
                "diagnostics": [],
                "safety_fact_pairs": ["initialize:initialized", "destroy:initialized"],
                "extern_items": [],
                "run": { "returns": "110", "destroyed": [] },
                "effects": {
                    "main.main": { "status": "known", "names": [] },
                    "main.sample.main": { "status": "unknown", "names": [] }
                }
            },
            {
                "id": "sample-invalid",
                "concern": "borrow",
                "mode": "invalid",
                "source": "tests/fixtures/conformance/borrow/invalid/moved/src/main.sr",
                "diagnostics": [
                    {
                        "code": "O0001",
                        "rule": "ownership.use_after_move",
                        "message": "use of moved value `owned`",
                        "range": [151, 156],
                        "related": [[131, 136]],
                        "related_messages": ["the value was moved here"]
                    }
                ],
                "safety_fact_pairs": ["initialize:initialized", "read:moved"],
                "extern_items": []
            }
        ]
    });
    let mut text = serde_json::to_string_pretty(&manifest).unwrap();
    text.push('\n');
    text
}

/// The pins of the sample fixture as they already are in the manifest.
fn actual_matching_the_manifest() -> BTreeMap<String, FixtureActual> {
    let mut actual = BTreeMap::from([(
        "sample-valid".to_owned(),
        FixtureActual {
            safety_fact_pairs: Some(json!(["initialize:initialized", "destroy:initialized"])),
            ..Default::default()
        },
    )]);
    actual.insert(
        "sample-invalid".to_owned(),
        FixtureActual {
            diagnostics: Some(json!([{
                "code": "O0001",
                "rule": "ownership.use_after_move",
                "message": "use of moved value `owned`",
                "range": [151, 156],
                "related": [[131, 136]],
                "related_messages": ["the value was moved here"]
            }])),
            safety_fact_pairs: Some(json!(["initialize:initialized", "read:moved"])),
            ..Default::default()
        },
    );
    actual
}

#[test]
fn accepts_blessing_an_up_to_date_manifest_unchanged() {
    let manifest = sample_manifest();
    let blessed = bless(&manifest, &actual_matching_the_manifest());
    assert_eq!(blessed, manifest, "got {blessed:?}");
    assert!(
        changed_fixtures(&manifest, &blessed).is_empty(),
        "an up-to-date manifest must report no changed fixtures"
    );
}

#[test]
fn accepts_blessing_a_stale_fact_list() {
    let manifest = sample_manifest();
    let mut actual = actual_matching_the_manifest();
    actual.insert(
        "sample-valid".to_owned(),
        FixtureActual {
            safety_fact_pairs: Some(json!(["initialize:initialized", "destroy:initialized"])),
            effects: Some(json!({
                "main.main": { "status": "known", "names": [] },
                "main.sample.main": { "status": "unknown", "names": [] }
            })),
            ..Default::default()
        },
    );
    actual.get_mut("sample-invalid").unwrap().safety_fact_pairs = Some(json!([
        "initialize:initialized",
        "read:moved",
        "move:moved"
    ]));
    let blessed = bless(&manifest, &actual);
    let parsed: serde_json::Value = serde_json::from_str(&blessed).unwrap();
    assert_eq!(
        parsed["projects"][0]["safety_fact_pairs"],
        json!(["initialize:initialized", "destroy:initialized"]),
        "blessing touches only the stale fixture: {blessed}"
    );
    assert_eq!(
        parsed["projects"][1]["safety_fact_pairs"],
        json!(["initialize:initialized", "read:moved", "move:moved"])
    );
    assert_eq!(changed_fixtures(&manifest, &blessed), ["sample-invalid"]);
}

#[test]
fn accepts_blessing_a_run_pin_from_the_interpreter() {
    let manifest = sample_manifest();
    let mut actual = BTreeMap::new();
    actual.insert(
        "sample-valid".to_owned(),
        FixtureActual {
            run: Some(json!({ "aborts": "overflow at src/main.sr:6:12", "destroyed": ["Guard { id: 1 }"] })),
            ..Default::default()
        },
    );
    let blessed = bless(&manifest, &actual);
    let parsed: serde_json::Value = serde_json::from_str(&blessed).unwrap();
    assert_eq!(
        parsed["projects"][0]["run"],
        json!({ "aborts": "overflow at src/main.sr:6:12", "destroyed": ["Guard { id: 1 }"] }),
        "blessing a run pin: {blessed}"
    );
    assert_eq!(changed_fixtures(&manifest, &blessed), ["sample-valid"]);
}

#[test]
fn accepts_blessing_a_stale_effects_pin() {
    let manifest = sample_manifest();
    let mut actual = BTreeMap::new();
    actual.insert(
        "sample-valid".to_owned(),
        FixtureActual {
            effects: Some(json!({
                "main.main": { "status": "known", "names": ["alloc"] },
                "main.sample.main": { "status": "unknown", "names": [] }
            })),
            ..Default::default()
        },
    );
    let blessed = bless(&manifest, &actual);
    let parsed: serde_json::Value = serde_json::from_str(&blessed).unwrap();
    assert_eq!(
        parsed["projects"][0]["effects"]["main.main"],
        json!({ "status": "known", "names": ["alloc"] }),
        "blessing rewrites the stale effects pin: {blessed}"
    );
    assert_eq!(
        parsed["projects"][0]["run"],
        json!({ "returns": "110", "destroyed": [] }),
        "blessing the effects leaves the run pin alone"
    );
}

#[test]
fn rejects_blessing_a_valid_fixture_into_diagnostics() {
    let manifest = sample_manifest();
    let mut actual = BTreeMap::new();
    actual.insert(
        "sample-valid".to_owned(),
        FixtureActual {
            diagnostics: Some(json!([{
                "code": "O0004",
                "rule": "ownership.borrow_conflict",
                "message": "cannot borrow a moved value",
                "range": [150, 156],
                "related": [],
                "related_messages": []
            }])),
            ..Default::default()
        },
    );
    let result = std::panic::catch_unwind(|| bless(&manifest, &actual));
    let error = result
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        error.contains("valid fixture cannot gain diagnostics"),
        "bless must reject the shape change, got {error:?}"
    );
}

#[test]
fn rejects_blessing_an_invalid_fixture_out_of_diagnostics() {
    let manifest = sample_manifest();
    let mut actual = BTreeMap::new();
    actual.insert(
        "sample-invalid".to_owned(),
        FixtureActual {
            diagnostics: Some(json!([])),
            ..Default::default()
        },
    );
    let result = std::panic::catch_unwind(|| bless(&manifest, &actual));
    let error = result
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    assert!(
        error.contains("invalid fixture cannot lose its last violation"),
        "bless must reject the shape change, got {error:?}"
    );
}

#[test]
fn rejects_blessing_a_fixture_the_manifest_does_not_list() {
    let manifest = sample_manifest();
    let mut actual = BTreeMap::new();
    actual.insert("sample-missing".to_owned(), FixtureActual::default());
    let result = std::panic::catch_unwind(|| bless(&manifest, &actual));
    assert!(
        result.is_err(),
        "bless must reject an actual entry with no fixture"
    );
}

// Effects pins.

/// A source in the suite's fixture style: annotated top-level functions,
/// an impl block with methods, bindings, generics and a loop.
fn sample_source() -> String {
    [
        "let make(value: i32): i32 {",
        "    let held = Box.new(value);",
        "    return value;",
        "};",
        "",
        "impl Bin = {",
        "    let drop(mut this) {",
        "        let n = make(this.value);",
        "    };",
        "};",
        "",
        "let apply<F>(f: F): i32 { return f(1); }",
        "",
        "let main(): i32 {",
        "    for (let mut i = 1; i <= 2; i = i + 1) {",
        "        let x = make(i);",
        "    };",
        "    return apply(make);",
        "};",
    ]
    .join("\n")
}

#[test]
fn accepts_the_let_name_scan_for_effects_pins() {
    assert_eq!(
        declared_effects_pins("main", &sample_source()),
        ["main.make", "main.Bin.drop", "main.apply", "main.main"],
        "the scan finds every top-level function and impl method"
    );
}

#[test]
fn accepts_effects_pin_targets_of_functions_and_methods() {
    assert_eq!(
        effects_pin_target("main.make"),
        Some(("main".to_owned(), "make".to_owned(), "function")),
        "a plain function key targets a function symbol"
    );
    assert_eq!(
        effects_pin_target("main.Bin.drop"),
        Some(("main".to_owned(), "Bin.drop".to_owned(), "method")),
        "an impl method's key targets a method symbol"
    );
    assert_eq!(effects_pin_target("bare"), None, "a key needs a module");
}

#[test]
fn rejects_a_closure_fixture_that_leaves_one_function_out_of_its_pins() {
    let source = [
        "let apply<F>(f: F): i32 { return f(1); }",
        "let main(): i32 { return apply((x: i32) => x); };",
    ]
    .join("\n");
    let pins = json!({
        "main.main": { "status": "known", "names": [] }
    });
    let missing = missing_effects_pins(Some(&pins), "main", &source);
    assert_eq!(
        missing,
        ["main.apply"],
        "the missing function must be named, got {missing:?}"
    );
    let complete = json!({
        "main.apply": { "status": "known", "names": [] },
        "main.main": { "status": "known", "names": [] }
    });
    assert!(
        missing_effects_pins(Some(&complete), "main", &source).is_empty(),
        "a fully pinned fixture reports nothing missing"
    );
    assert_eq!(
        missing_effects_pins(None, "main", &source),
        ["main.apply", "main.main"],
        "an unpinned fixture misses everything the scan finds"
    );
}

#[test]
fn rejects_a_pure_pin_on_a_function_that_allocates() {
    let project = crate::test_support::TempProject::with_source(
        "manifest-effects",
        &[
            "let make(value: i32): i32 {",
            "    let held = Box.new(value);",
            "    return value;",
            "}",
            "let main(): i32 { return make(1); }",
        ]
        .join("\n"),
    );
    let sai = crate::sai::Sai::new(project.path());
    let inspected = sai
        .dispatch(
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": "make", "kind": "function" } }),
        )
        .expect("symbol.inspect must find `make`");
    let pure = json!({ "status": "known", "names": [] });
    assert_ne!(
        inspected["effects"], pure,
        "a function that calls Box.new must not compare equal to a pure pin: {:?}",
        inspected["effects"]
    );
    assert_eq!(
        inspected["effects"]["names"],
        json!(["alloc"]),
        "the allocation is a known effect"
    );
}

#[test]
fn rejects_pinning_a_nested_function_as_a_top_level_one() {
    let source = [
        "let main(): i32 {",
        "    let twice(x: i32): i32 { return x * 2; }",
        "    return twice(1);",
        "};",
        "impl Bin = {",
        "    let drop(mut this) {",
        "        let inner(): i32 { return 1; }",
        "    };",
        "};",
    ]
    .join("\n");
    let pins = declared_effects_pins("main", &source);
    assert_eq!(
        pins,
        ["main.main", "main.Bin.drop"],
        "a function nested in a body is not a declaration to pin, got {pins:?}"
    );
}

#[test]
fn accepts_the_owner_of_a_generic_impl() {
    let source = [
        "impl<T> Pair<T> = {",
        "    let first(this): T { return this.a; }",
        "};",
        "impl<T: Show> Pair<T> = {",
        "    when Show {",
        "        let show(this): i32 { return 1; }",
        "    }",
        "};",
        "impl<T> Wrap<T> where T: From<i32> = { let get(this): i32 { return 1; }; };",
    ]
    .join("\n");
    let pins = declared_effects_pins("main", &source);
    assert_eq!(
        pins,
        ["main.Pair.first", "main.Pair.show", "main.Wrap.get"],
        "a generic impl's owner is its target type, got {pins:?}"
    );
}

#[test]
fn accepts_a_let_scan_that_skips_comments_and_strings() {
    let source = [
        "// let commented(): i32 { return 1; };",
        "/* let blocked(): i32 { return 1; }; */",
        "let main(): i32 { return 1; }",
    ]
    .join("\n");
    let pins = declared_effects_pins("main", &source);
    assert_eq!(
        pins,
        ["main.main"],
        "comments declare nothing, got {pins:?}"
    );
}
