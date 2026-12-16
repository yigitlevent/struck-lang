//! `change.analyze`: the semantic diff (05 §13.07).

use super::*;

const TYPES: &str = "type Point = { x: i32; y: i32; }\n";
const SOURCE: &str = "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
     let measure(point: Point, scale: i32): i32 { return point.x * scale; }\n";

/// The project of `TYPES` and `SOURCE` analyzed against a base of other
/// text for `types/main.srd` and `src/main.sr`.
fn against(types: &str, source: &str) -> Value {
    let project = temp_project(TYPES, SOURCE);
    analyze(&project, types, source)
}

fn analyze(project: &TempProject, types: &str, source: &str) -> Value {
    call(
        &sai(project),
        "change.analyze",
        json!({ "base": { "sources": [
            { "path": "types/main.srd", "source": types },
            { "path": "src/main.sr", "source": source }
        ] } }),
    )
}

/// Each change as `name kind`.
fn changes(result: &Value) -> Vec<String> {
    result["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| {
            format!(
                "{} {}",
                change["symbol"]["name"].as_str().unwrap(),
                change["change"].as_str().unwrap()
            )
        })
        .collect()
}

/// The one change of `name` and `kind`.
fn change<'r>(result: &'r Value, name: &str, kind: &str) -> &'r Value {
    result["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["symbol"]["name"] == name && change["change"] == kind)
        .unwrap_or_else(|| panic!("a {kind} change of {name} {result}"))
}

#[test]
fn accepts_no_changes_against_itself() {
    let project = temp_project(TYPES, SOURCE);
    let result = call(&sai(&project), "change.analyze", json!({ "base": {} }));
    assert_eq!(result["changes"], json!([]), "{result}");
    assert_eq!(result["base_diagnostics"], json!([]), "{result}");
    assert_eq!(result["diagnostics"], json!([]), "{result}");
}

#[test]
fn accepts_no_changes_against_another_root_with_the_same_text() {
    let project = temp_project(TYPES, SOURCE);
    let base = temp_project(TYPES, SOURCE);
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({ "base": { "root": base.path().to_string_lossy() } }),
    );
    assert_eq!(result["changes"], json!([]), "{result}");
}

#[test]
fn accepts_no_changes_for_a_reformatted_file() {
    let result = against(
        TYPES,
        "let main(): i32 {\n    return measure(Point { x: 1; y: 2; }, 3);\n}\n\n\n\
         let measure(point: Point, scale: i32): i32 {\n    return point.x * scale;\n}\n",
    );
    assert_eq!(result["changes"], json!([]), "{result}");
}

#[test]
fn accepts_an_added_and_a_removed_function() {
    let result = against(
        TYPES,
        "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         let measure(point: Point, scale: i32): i32 { return point.x * scale; }\n\
         let gone(): i32 { return 0; }\n",
    );
    assert_eq!(changes(&result), ["gone removed"], "{result}");
    let gone = change(&result, "gone", "removed");
    assert!(gone["after"].is_null(), "{result}");
    assert_eq!(
        gone["before"]["declaration"]["path"], "src/main.sr",
        "{result}"
    );
    let added = against(TYPES, "let main(): i32 { return 0; }\n");
    assert_eq!(changes(&added), ["measure added"], "{added}");
    assert!(
        change(&added, "measure", "added")["before"].is_null(),
        "{added}"
    );
}

#[test]
fn accepts_a_retyped_parameter_as_a_signature_change() {
    let result = against(
        TYPES,
        "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         let measure(point: Point, scale: i64): i32 { return point.x; }\n",
    );
    assert_eq!(changes(&result), ["measure signature"], "{result}");
    let signature = change(&result, "measure", "signature");
    assert_eq!(
        signature["before"]["parameters"][1]["type"]["name"], "i64",
        "{result}"
    );
    assert_eq!(
        signature["after"]["parameters"][1]["type"]["name"], "i32",
        "{result}"
    );
}

#[test]
fn accepts_a_renamed_parameter_as_no_signature_change() {
    let result = against(
        TYPES,
        "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         let measure(point: Point, factor: i32): i32 { return point.x * factor; }\n",
    );
    assert_eq!(result["changes"], json!([]), "{result}");
}

#[test]
fn accepts_a_parameter_made_mut_as_an_ownership_change() {
    let project = temp_project(
        TYPES,
        "let main(): i32 { let mut p = Point { x: 1; y: 2; }; return measure(mut p, 3); }\n\
         let measure(mut point: Point, scale: i32): i32 { point.x = 0; return point.x * scale; }\n",
    );
    let result = analyze(&project, TYPES, SOURCE);
    assert_eq!(result["diagnostics"], json!([]), "{result}");
    let ownership = change(&result, "measure", "ownership");
    assert_eq!(
        ownership["before"]["parameters"][0]["passing"], "shared_borrow",
        "{result}"
    );
    assert_eq!(
        ownership["after"]["parameters"][0]["passing"], "mutable_borrow",
        "{result}"
    );
    assert!(
        !changes(&result).contains(&"measure signature".to_owned()),
        "{result}"
    );
}

#[test]
fn accepts_an_allocation_as_an_effect_and_an_allocation_change() {
    let project = temp_project(
        TYPES,
        "@effects(alloc) let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         let measure(point: Point, scale: i32): i32 { let b = Box.new(scale); return point.x * b; }\n",
    );
    let result = analyze(&project, TYPES, SOURCE);
    assert_eq!(result["diagnostics"], json!([]), "{result}");
    let effects = change(&result, "measure", "effects");
    assert_eq!(effects["before"]["names"], json!([]), "{result}");
    assert_eq!(effects["after"]["names"], json!(["alloc"]), "{result}");
    let allocations = change(&result, "measure", "allocations");
    assert_eq!(allocations["before"], 0, "{result}");
    assert_eq!(allocations["after"], 1, "{result}");
}

#[test]
fn accepts_an_export_as_a_visibility_change() {
    let project = temp_project(
        TYPES,
        "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         export let measure(point: Point, scale: i32): i32 { return point.x * scale; }\n",
    );
    let result = analyze(&project, TYPES, SOURCE);
    assert_eq!(changes(&result), ["measure visibility"], "{result}");
    let visibility = change(&result, "measure", "visibility");
    assert_eq!(visibility["before"], false, "{result}");
    assert_eq!(visibility["after"], true, "{result}");
}

#[test]
fn accepts_a_field_without_ord_as_a_derived_impl_change() {
    let project = temp_project(
        "type Point = { x: i32; y: i32; items: UnorderedMap<i32, i32>; }\n",
        "let main(): i32 { return 0; }\n",
    );
    let result = analyze(&project, TYPES, "let main(): i32 { return 0; }\n");
    let derived = change(&result, "Point", "derived_impls");
    let before = derived["before"].as_array().unwrap();
    let after = derived["after"].as_array().unwrap();
    assert!(before.contains(&json!("Ord")), "{result}");
    assert!(!after.contains(&json!("Ord")), "{result}");
    change(&result, "Point", "fields");
}

#[test]
fn accepts_reordered_fields_as_a_field_change() {
    let project = temp_project(
        "type Point = { y: i32; x: i32; }\n",
        "let main(): i32 { return 0; }\n",
    );
    let result = analyze(&project, TYPES, "let main(): i32 { return 0; }\n");
    let fields = change(&result, "Point", "fields");
    assert_eq!(fields["before"][0]["name"], "x", "{result}");
    assert_eq!(fields["after"][0]["name"], "y", "{result}");
}

#[test]
fn accepts_a_wider_field_as_a_layout_change() {
    let project = temp_project(
        "type Point = { x: i64; y: i32; }\n",
        "let main(): i32 { return 0; }\n",
    );
    let result = analyze(&project, TYPES, "let main(): i32 { return 0; }\n");
    let layout = change(&result, "Point", "layout");
    assert_eq!(layout["before"]["size"], 8, "{result}");
    assert_eq!(layout["after"]["size"], 16, "{result}");
}

#[test]
fn accepts_an_added_variant_as_a_variant_change() {
    let project = temp_project(
        "type Shape = | Dot | Line { length: i32 } | Square { side: i32 }\n",
        "let main(): i32 { return 0; }\n",
    );
    let result = analyze(
        &project,
        "type Shape = | Dot | Line { length: i32 }\n",
        "let main(): i32 { return 0; }\n",
    );
    let variants = change(&result, "Shape", "variants");
    assert_eq!(variants["before"].as_array().unwrap().len(), 2, "{result}");
    assert_eq!(variants["after"].as_array().unwrap().len(), 3, "{result}");
}

#[test]
fn accepts_a_base_with_errors_as_its_diagnostics() {
    let result = against(
        TYPES,
        "let main(): i32 { return measure(Point { x: 1; y: 2; }, 3); }\n\
         let measure(point: Point, scale: i32): i32 { return true; }\n",
    );
    assert!(
        !result["base_diagnostics"].as_array().unwrap().is_empty(),
        "{result}"
    );
    assert_eq!(result["diagnostics"], json!([]), "{result}");
}

#[test]
fn accepts_the_same_changes_twice() {
    let project = temp_project(
        "type Point = { y: i32; x: i64; }\n",
        "export let main(): i32 { return 0; }\nlet extra(): i32 { return 1; }\n",
    );
    let first = analyze(&project, TYPES, SOURCE);
    let second = analyze(&project, TYPES, SOURCE);
    assert!(!changes(&first).is_empty(), "{first}");
    assert_eq!(first["changes"], second["changes"], "{first} {second}");
}

#[test]
fn accepts_bounded_changes_with_a_continuation() {
    let project = temp_project(
        "type Point = { y: i32; x: i64; }\n",
        "export let main(): i32 { return 0; }\nlet extra(): i32 { return 1; }\n",
    );
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({
            "base": { "sources": [
                { "path": "types/main.srd", "source": TYPES },
                { "path": "src/main.sr", "source": SOURCE }
            ] },
            "output_budget": { "max_items": 1 }
        }),
    );
    assert_eq!(result["changes"].as_array().unwrap().len(), 1, "{result}");
    assert!(result["meta"]["continuation"].is_string(), "{result}");
}

#[test]
fn rejects_a_base_root_that_is_not_there() {
    let project = temp_project(TYPES, SOURCE);
    let error = sai(&project)
        .dispatch(
            "change.analyze",
            json!({ "base": { "root": "/nowhere/at/all" } }),
        )
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "project.not_found", "{error:?}");
}

#[test]
fn rejects_a_relative_base_root() {
    let project = temp_project(TYPES, SOURCE);
    let error = sai(&project)
        .dispatch("change.analyze", json!({ "base": { "root": "base" } }))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}
