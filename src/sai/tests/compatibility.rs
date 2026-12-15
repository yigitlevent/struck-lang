//! `change.analyze`'s compatibility rules (05 §13.07 "Compatibility").

use super::*;

const MAIN: &str = "let main(): i32 { return 0; }\n";

/// The project of `types` and `source` against a base of `base_types` and
/// `base_source`.
fn analyze(base_types: &str, base_source: &str, types: &str, source: &str) -> Value {
    let project = temp_project(types, source);
    call(
        &sai(&project),
        "change.analyze",
        json!({ "base": { "sources": [
            { "path": "types/main.srd", "source": base_types },
            { "path": "src/main.sr", "source": base_source }
        ] } }),
    )
}

/// The rule of `name`'s change of `kind`, and whether it breaks.
fn rule(result: &Value, name: &str, kind: &str) -> (String, bool) {
    let change = result["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["symbol"]["name"] == name && change["change"] == kind)
        .unwrap_or_else(|| panic!("a {kind} change of {name} {result}"));
    (
        change["rule"].as_str().unwrap().to_owned(),
        change["breaking"].as_bool().unwrap(),
    )
}

fn assert_rule(result: &Value, name: &str, kind: &str, expected: &str, breaking: bool) {
    assert_eq!(
        rule(result, name, kind),
        (expected.to_owned(), breaking),
        "{result}"
    );
    if breaking {
        assert_eq!(result["api_compatible"], false, "{result}");
    }
}

fn functions(text: &str) -> String {
    format!("{MAIN}{text}")
}

#[test]
fn rejects_an_export_made_private() {
    let result = analyze(
        "",
        &functions("export let f(): i32 { return 1; }\n"),
        "",
        &functions("let f(): i32 { return 1; }\n"),
    );
    assert_rule(&result, "f", "visibility", "export_removed", true);
}

#[test]
fn rejects_a_removed_export() {
    let result = analyze(
        "",
        &functions("export let f(): i32 { return 1; }\n"),
        "",
        MAIN,
    );
    assert_rule(&result, "f", "removed", "export_removed", true);
}

#[test]
fn rejects_a_retyped_parameter() {
    let result = analyze(
        "",
        &functions("export let f(a: i32): i32 { return 1; }\n"),
        "",
        &functions("export let f(a: i64): i32 { return 1; }\n"),
    );
    assert_rule(&result, "f", "signature", "parameter_changed", true);
}

#[test]
fn rejects_a_changed_result() {
    let result = analyze(
        "",
        &functions("export let f(): i32 { return 1; }\n"),
        "",
        &functions("export let f(): i64 { return 1; }\n"),
    );
    assert_rule(&result, "f", "signature", "result_changed", true);
}

#[test]
fn rejects_a_retyped_value() {
    let result = analyze(
        "",
        &functions("export let v: i32 = 1;\n"),
        "",
        &functions("export let v: i64 = 1;\n"),
    );
    assert_rule(&result, "v", "signature", "signature_changed", true);
}

#[test]
fn rejects_a_parameter_made_mut() {
    let types = "type Point = { x: i32; }\n";
    let result = analyze(
        types,
        &functions("export let f(p: Point): i32 { return p.x; }\n"),
        types,
        &functions("export let f(mut p: Point): i32 { p.x = 1; return p.x; }\n"),
    );
    assert_rule(&result, "f", "ownership", "ownership_changed", true);
}

#[test]
fn rejects_an_added_effect() {
    let result = analyze(
        "",
        &functions("export let f(): i32 { return 1; }\n"),
        "",
        &functions("export let f(): i32 { let b = Box.new(1); return b; }\n"),
    );
    assert_rule(&result, "f", "effects", "effect_added", true);
}

#[test]
fn rejects_a_changed_nominal_base() {
    let result = analyze(
        "type Meters = nominal i32;\n",
        MAIN,
        "type Meters = nominal i64;\n",
        MAIN,
    );
    assert_rule(&result, "Meters", "definition", "definition_changed", true);
}

#[test]
fn rejects_an_added_field() {
    let result = analyze(
        "type Point = { x: i32; }\n",
        MAIN,
        "type Point = { x: i32; y: i32; }\n",
        MAIN,
    );
    assert_rule(&result, "Point", "fields", "field_changed", true);
}

#[test]
fn rejects_reordered_fields_of_a_type_that_derives_ord() {
    let result = analyze(
        "type Point = { x: i32; y: i32; }\n",
        MAIN,
        "type Point = { y: i32; x: i32; }\n",
        MAIN,
    );
    assert_rule(&result, "Point", "fields", "derived_order_changed", true);
}

#[test]
fn rejects_an_added_variant() {
    let result = analyze(
        "type Shape = | Dot | Line { length: i32 }\n",
        MAIN,
        "type Shape = | Dot | Line { length: i32 } | Square { side: i32 }\n",
        MAIN,
    );
    assert_rule(&result, "Shape", "variants", "variant_added", true);
    assert_rule(&result, "Shape.Square", "added", "variant_added", true);
}

#[test]
fn rejects_a_removed_variant() {
    let result = analyze(
        "type Shape = | Dot | Ring | Line { length: i32 }\n",
        MAIN,
        "type Shape = | Dot | Line { length: i32 }\n",
        MAIN,
    );
    assert_rule(&result, "Shape", "variants", "variant_changed", true);
}

#[test]
fn rejects_a_trait_method_without_a_default_body() {
    let result = analyze(
        "trait Measure = { let area(this): i32; }\n",
        MAIN,
        "trait Measure = { let area(this): i32; let perimeter(this): i32; }\n",
        MAIN,
    );
    assert_rule(
        &result,
        "Measure.perimeter",
        "added",
        "trait_method_added",
        true,
    );
}

#[test]
fn accepts_a_trait_method_with_a_default_body() {
    let result = analyze(
        "trait Measure = { let area(this): i32; }\n",
        MAIN,
        "trait Measure = { let area(this): i32; let twice(this): i32 { return this.area() * 2; } }\n",
        MAIN,
    );
    assert_rule(&result, "Measure.twice", "added", "export_added", false);
    assert_eq!(result["api_compatible"], true, "{result}");
}

const NAMED: &str = "trait Named = { let code(this): i32 { return 1; } }\n\
     type Square = { side: i32; }\n";

#[test]
fn rejects_a_removed_impl() {
    let result = analyze(
        &format!("{NAMED}impl Square = {{ when Named; }}\n"),
        MAIN,
        NAMED,
        MAIN,
    );
    assert_rule(&result, "Square", "traits", "impl_removed", true);
}

#[test]
fn accepts_an_added_impl() {
    let result = analyze(
        NAMED,
        MAIN,
        &format!("{NAMED}impl Square = {{ when Named; }}\n"),
        MAIN,
    );
    assert_rule(&result, "Square", "traits", "impl_added", false);
}

#[test]
fn rejects_a_lost_derived_impl() {
    let result = analyze(
        "type Point = { x: i32; }\n",
        MAIN,
        "type Point = { x: i32; items: Vec<i32>; }\n",
        MAIN,
    );
    assert_rule(&result, "Point", "derived_impls", "derived_impl_lost", true);
}

#[test]
fn accepts_a_gained_derived_impl() {
    let result = analyze(
        "type Point = { x: i32; items: Vec<i32>; }\n",
        MAIN,
        "type Point = { x: i32; }\n",
        MAIN,
    );
    assert_rule(
        &result,
        "Point",
        "derived_impls",
        "derived_impl_added",
        false,
    );
}

#[test]
fn rejects_a_changed_layout_of_a_repr_c_type() {
    let result = analyze(
        "@repr(C)\ntype Bin = { a: i32; }\n",
        MAIN,
        "@repr(C)\ntype Bin = { a: i64; }\n",
        MAIN,
    );
    assert_rule(&result, "Bin", "layout", "repr_c_layout_changed", true);
}

#[test]
fn accepts_a_changed_layout_of_a_struck_type() {
    let result = analyze(
        "type Bin = { a: i32; }\n",
        MAIN,
        "type Bin = { a: i64; }\n",
        MAIN,
    );
    assert_rule(&result, "Bin", "layout", "layout_changed", false);
}

#[test]
fn accepts_a_new_export() {
    let result = analyze(
        "",
        &functions("let f(): i32 { return 1; }\n"),
        "",
        &functions("export let f(): i32 { return 1; }\nexport let g(): i32 { return 2; }\n"),
    );
    assert_rule(&result, "f", "visibility", "export_added", false);
    assert_rule(&result, "g", "added", "export_added", false);
    assert_eq!(result["api_compatible"], true, "{result}");
}

#[test]
fn accepts_a_removed_effect() {
    let result = analyze(
        "",
        &functions("export let f(): i32 { let b = Box.new(1); return b; }\n"),
        "",
        &functions("export let f(): i32 { return 1; }\n"),
    );
    assert_rule(&result, "f", "effects", "effect_removed", false);
    assert_rule(&result, "f", "allocations", "body_changed", false);
    assert_eq!(result["api_compatible"], true, "{result}");
}

#[test]
fn accepts_any_change_of_a_private_function() {
    let result = analyze(
        "",
        &functions("let f(a: i32): i32 { return 1; }\n"),
        "",
        &functions("let f(a: i64): i32 { let b = Box.new(1); return b; }\n"),
    );
    assert_rule(&result, "f", "signature", "private", false);
    assert_rule(&result, "f", "effects", "private", false);
    assert_eq!(result["api_compatible"], true, "{result}");
}

#[test]
fn accepts_no_changes_as_compatible() {
    let result = analyze("", MAIN, "", MAIN);
    assert_eq!(result["api_compatible"], true, "{result}");
}
