use super::*;

#[test]
fn rejects_unit_and_record_union_constructors_against_their_union_type() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Shape = | Circle { radius: f32 } | Empty;",
    );
    project.write(
        "src/main.sr",
        "let empty(): Shape { return Shape.Empty; }\
         let circle(): Shape { return Shape.Circle { radius: 1.0; }; }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);

    let invalid = TempProject::new("typecheck");
    invalid.write(
        "types/main.srd",
        "type Shape = | Circle { radius: f32 } | Empty;",
    );
    invalid.write(
        "src/main.sr",
        "let circle(): Shape { return Shape.Circle; }",
    );
    let checked = invalid.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.variant_payload_required"));

    let invalid = TempProject::new("typecheck");
    invalid.write("types/main.srd", "type Shape = | Empty;");
    invalid.write(
        "src/main.sr",
        "let inspect(move shape: Shape) { let value = shape.Empty; }",
    );
    let checked = invalid.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0006"));
}

#[test]
fn accepts_enforcing_record_backed_variant_identity() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type schema Rectangle = { width: f32; }\
         type Shape = | Rectangle | Empty;\
         impl Shape.Rectangle = { let widthValue(this): f32; }",
    );
    project.write(
        "src/main.sr",
        "impl Shape.Rectangle = {\
            let widthValue(this): f32 { return this.width; }\
         }\
         let read(move value: Shape.Rectangle): f32 { return value.widthValue(); }\
         let make(): Shape.Rectangle {\
            return Shape.Rectangle { width: 1.0; };\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);

    let invalid = TempProject::new("typecheck");
    invalid.write(
        "types/main.srd",
        "type schema Rectangle = { width: f32; }\
         type Shape = | Rectangle | Empty;\
         impl Rectangle = { let widthValue(this): f32; }",
    );
    invalid.write(
        "src/main.sr",
        "let make(value: Rectangle): Rectangle {\
            let direct = Rectangle { width: value.width; };\
            return direct;\
         }\
         impl Rectangle = { let widthValue(this): f32 { return this.width; } }",
    );
    let checked = invalid.check();
    assert_eq!(
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.rule == "type.record_backed_requires_variant")
            .count(),
        3,
        "{:?}",
        checked.diagnostics
    );
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.record_backed_impl_target"));
}

#[test]
fn accepts_validating_adt_fields_and_constant_variant_values() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Point = { x: i32; x: i32; }\
         type Shape = | Point { x: i32; x: i32; } | Enabled = true;",
    );
    project.write("src/main.sr", "let X = 1;");
    let checked = project.check();
    assert_eq!(
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.rule == "type.duplicate_field_declaration")
            .count(),
        2,
        "{:?}",
        checked.diagnostics
    );
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.invalid_constant_variant"));

    let same_name = TempProject::new("typecheck");
    same_name.write(
        "types/main.srd",
        "type State = { value: i32; }\
         type Shape = | State = 1;",
    );
    same_name.write(
        "src/main.sr",
        "let state(): Shape { return Shape.State; }\
         let record(): State { return State { value: 1; }; }",
    );
    let checked = same_name.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn rejects_assigning_distinct_codes_to_numeric_record_and_variant_errors() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Point = { x: i32; }\
         type Shape = | Circle { radius: f32 }",
    );
    project.write(
        "src/main.sr",
        "let numeric() { true + true; }\
         let duplicate(): Point { return Point { x: 1; x: 2; }; }\
         let missing(): Shape { return Shape.Circle; }",
    );
    let checked = project.check();
    for code in ["T0019", "T0020", "T0023"] {
        assert!(
            checked
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == code),
            "expected {code}: {:?}",
            checked.diagnostics
        );
    }
}

#[test]
fn accepts_non_callable_values_and_non_record_construction() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Shape = | Circle { radius: f32 }");
    project.write(
        "src/main.sr",
        "let invalid(): Shape {\
            let result = 1();\
            return Shape { radius: 1.0; };\
         }",
    );
    let checked = project.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.not_callable"));
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.not_record"));
}

// ─── Pattern matching and exhaustiveness tests ───

#[test]
fn accepts_exhaustive_match_with_all_variant_refs() {
    // Every variant is matched → no error
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Shape = | Circle { radius: f32 } | Rectangle | Triangle;",
    );
    project.write(
        "src/main.sr",
        "let getArea(move shape: Shape): i32 { \
             match (shape) { \
                 Circle => { return 1; } \
                 Rectangle => { return 2; } \
                 Triangle => { return 3; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn rejects_a_lone_binding_arm() {
    // A top-level name that isn't a variant is an
    // unknown variant, never a catch-all binding.
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Shape = | Circle { radius: f32 } | Rectangle | Triangle;",
    );
    project.write(
        "src/main.sr",
        "let getArea(move shape: Shape): i32 { \
             match (shape) { \
                 s => { 0; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0031"),
        "{:?}",
        checked.diagnostics
    );
}

#[test]
fn accepts_match_unit_only_variant_is_exhaustive() {
    // Unit variants matched explicitly
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 Red => { return 1; } \
                 Green => { return 2; } \
                 Blue => { return 3; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn rejects_match_missing_variant() {
    // Missing one variant → exhaustive match error
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 Red => { 1; } \
                 Green => { 2; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0025"),
        "expected T0025 (inexhaustive match), got {:?}",
        checked.diagnostics
    );
}

#[test]
fn rejects_match_duplicate_variant_arm() {
    // Two arms for the same variant → duplicate error
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 Red => { 1; } \
                 Green => { 2; } \
                 Red => { 3; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0026"),
        "expected T0026 (duplicate arm), got {:?}",
        checked.diagnostics
    );
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0025"),
        "expected T0025 (inexhaustive match), got {:?}",
        checked.diagnostics
    );
}

#[test]
fn rejects_match_binding_arm_between_variants() {
    // `other` is an unknown variant, not a catch-all
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 Red => { 1; } \
                 other => { 0; } \
                 Blue => { 3; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0031"),
        "expected T0031 (unknown variant), got {:?}",
        checked.diagnostics
    );
}

#[test]
fn rejects_match_binding_as_first_arm() {
    // `other` is an unknown variant, not a catch-all
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 other => { 0; } \
                 Red => { 1; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0031")
            && checked.diagnostics.iter().all(|d| d.code != "T0027"),
        "expected T0031 (unknown variant), got {:?}",
        checked.diagnostics
    );
}

#[test]
fn rejects_match_with_a_binding_arm_as_not_exhaustive() {
    // `other` covers nothing, so Green and Blue are missing
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let getColorName(move color: Color): i32 { \
             match (color) { \
                 other => { 0; } \
                 Red => { 1; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0031")
            && checked.diagnostics.iter().any(|d| d.code == "T0025"),
        "expected T0031 (unknown variant), got {:?}",
        checked.diagnostics
    );
}

#[test]
fn accepts_match_in_expression_context() {
    // Match used as an expression (RHS of a binding), not a tail statement
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Shape = | Circle | Rectangle;");
    project.write(
        "src/main.sr",
        "let score(move shape: Shape): i32 { \
             let result: i32 = match (shape) { \
                 Circle => { 1 } \
                 Rectangle => { 2 } \
             }; \
             return result; \
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn accepts_move_pattern() {
    // Move pattern prefix wrapping a variant ref pattern
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Value = | Int | Str;");
    // Use EXACT format from passing test match_unit_only_variant_is_exhaustive
    project.write(
        "src/main.sr",
        "let consume(move value: Value): i32 { \
             match (value) { \
                 move Int => { return 1; } \
                 move Str => { return 2; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn rejects_match_underscore_pattern() {
    // The settled design has no wildcard: `_` is not a pattern
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green;");
    project.write(
        "src/main.sr",
        "let name(move color: Color): i32 { \
             match (color) { \
                 _ => { 0; }; \
                 Green => { 1; }; \
             } \
         };",
    );
    let resolved = project.resolve_only();
    assert!(
        resolved
            .diagnostics
            .iter()
            .any(|d| d.rule == "syntax.wildcard_not_a_pattern"),
        "expected `_` to be rejected as a pattern, got {:?}",
        resolved.diagnostics
    );
}

// A `mut` pattern binding writes into the matched place, which a
// `let mut` binding makes writable.
#[test]
fn accepts_a_mut_pattern_binding_of_a_writable_scrutinee() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green;");
    project.write(
        "src/main.sr",
        "let show(color: Color): i32 { return 0; }\
         let paint(mut color: Color) { }\
         let name(move color: Color): i32 { \
             let mut owned = color; \
             match (owned) { mut c => { paint(c); } }; \
             return show(owned); \
         }",
    );
    let diagnostics = project.check().diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_ref_mut_patterns_on_an_immutable_place() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green;");
    project.write(
        "src/main.sr",
        "let paint(mut color: Color) { }\
         let name(move color: Color) { match (color) { mut c => { paint(c); } }; }",
    );
    let diagnostics = project.check().diagnostics;
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["T0024"],
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_match_arm_early_return() {
    // Every arm early-returns: the match satisfies the function's return
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Dir = | Up | Down;");
    project.write(
        "src/main.sr",
        "let step(move dir: Dir): i32 { \
             match (dir) { \
                 Up => { return 1; } \
                 Down => { return -1; } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn accepts_match_record_pattern_fields_typed() {
    // Schema-backed unit variants: field names from schema should resolve to correct types
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type schema Circle = { radius: f32; } \
         type schema Rectangle = { width: f32; height: f32; } \
         type Shape = | Circle | Rectangle;",
    );
    project.write(
        "src/main.sr",
        "let area(move shape: Shape): f32 { \
             match (shape) { \
                 Circle { radius } => { \
                     return radius * radius; \
                 } \
                 Rectangle { width, height } => { \
                     return width * height; \
                 } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.is_empty(),
        "should accept typed record patterns; got {:?}",
        checked.diagnostics
    );
}

#[test]
fn rejects_match_invalid_payload_pattern() {
    // Record pattern on unit variant should be rejected
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Color = | Red | Green | Blue;");
    project.write(
        "src/main.sr",
        "let describe(move color: Color): i32 { \
             match (color) { \
                 Red {} => { 1 } \
                 Green => { 2 } \
                 Blue => { 3 } \
             }; \
         }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0028"),
        "expected T0028 (match pattern payload mismatch), got {:?}",
        checked.diagnostics
    );
}

// Compound assignment is checked like `x = x op y`.
#[test]
fn rejects_compound_assignment_to_an_immutable_binding() {
    let diagnostics = check_source(
        "",
        "let main(): i32 { let total = 1; total += 2; return total; }",
    );
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
}

const SHAPE_TYPES: &str = "type Shape = | Circle { radius: f32; } | Square { side: f32; } | Dot;";

// A record pattern is checked against the variant it names.
#[test]
fn rejects_a_record_pattern_field_the_variant_lacks() {
    let diagnostics = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle { nope } => { 1.0 } Square { radius } => { 2.0 } Dot => { 0.0 } }; }",
    );
    let missing: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0006").collect();
    assert_eq!(missing.len(), 2, "{diagnostics:?}");
    assert!(missing[0].message.contains("nope") && missing[0].message.contains("radius"));
    assert!(missing[1].message.contains("Square") && missing[1].message.contains("side"));
    assert!(diagnostics.iter().all(|d| !d.message.contains("{}")));
}

// Messages name the variant instead of printing `{}`.
#[test]
fn rejects_naming_the_unit_variant_in_a_payload_mismatch() {
    let diagnostics = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle => { 1.0 } Square => { 2.0 } Dot { x } => { 0.0 } }; }",
    );
    let mismatch = diagnostics
        .iter()
        .find(|d| d.code == "T0028")
        .unwrap_or_else(|| panic!("{diagnostics:?}"));
    assert_eq!(mismatch.rule, "type.match_pattern_payload");
    assert!(mismatch.message.contains("`Dot`"), "{mismatch:?}");
}

// Record fields bind with their declared types.
#[test]
fn rejects_record_pattern_fields_have_their_declared_types() {
    let diagnostics = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): i32 { return match (s) { Circle { radius } => { radius } Square { side: _ } => { 2 } Dot => { 0 } }; }",
    );
    assert!(
        has_code(&diagnostics, "T0002"),
        "f32 is not i32: {diagnostics:?}"
    );
}

// `Rectangle r` binds an adopted schema's value.
#[test]
fn accepts_payload_binding_has_the_adopted_schema_type() {
    let diagnostics = check_source(
        "type schema Rectangle = { width: f32; } type Shape = | Rectangle | Dot;",
        "let f(move s: Shape): f32 { return match (s) { Rectangle r => { r.width } Dot => { 0.0 } }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// No binding arms; the repair lists what's left.
#[test]
fn rejects_a_binding_arm_listing_the_missing_variants() {
    let diagnostics = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle => { 1.0 } other => { 0.0 } }; }",
    );
    let unknown = diagnostics
        .iter()
        .find(|d| d.code == "T0031")
        .unwrap_or_else(|| panic!("{diagnostics:?}"));
    assert!(unknown.message.contains("`other`"), "{unknown:?}");
    let labels: Vec<_> = unknown.repairs.iter().map(|r| r.label.as_str()).collect();
    assert!(
        labels.iter().any(|l| l.contains("Square")) && labels.iter().any(|l| l.contains("Dot")),
        "{labels:?}"
    );
    assert!(labels.iter().all(|l| !l.contains("Circle")), "{labels:?}");
    assert!(has_code(&diagnostics, "T0025"), "{diagnostics:?}");
}

// Literal patterns on an open domain are never exhaustive.
#[test]
fn rejects_literal_patterns_on_an_integer_as_not_exhaustive() {
    let diagnostics = check_source(
        "",
        "let f(n: i32): i32 { return match (n) { 1 => { 10 } 2 => { 20 } }; }",
    );
    assert_eq!(codes(&diagnostics), vec!["T0025"], "{diagnostics:?}");
    let wrong = check_source(
        "",
        "let f(n: i32): i32 { return match (n) { \"a\" => { 10 } }; }",
    );
    assert!(has_code(&wrong, "T0002"), "{wrong:?}");
}

// Anonymous record and literal variants.
const MIXED_TYPES: &str =
    "type Shape = | Circle { radius: f32; } | { side: f32; } | 42 | \"GET\" | Dot;";

#[test]
fn accepts_matching_anonymous_record_and_literal_variants() {
    let diagnostics = check_source(
        MIXED_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle { radius } => { radius } { side } => { side } 42 => { 1.0 } \"GET\" => { 2.0 } Dot => { 0.0 } }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_listing_missing_anonymous_record_and_literal_variants() {
    let diagnostics = check_source(
        MIXED_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle { radius } => { radius } \"GET\" => { 2.0 } Dot => { 0.0 } }; }",
    );
    let missing = diagnostics
        .iter()
        .find(|d| d.code == "T0025")
        .unwrap_or_else(|| panic!("{diagnostics:?}"));
    assert!(
        missing.message.contains("`{ side }`") && missing.message.contains("`42`"),
        "{missing:?}"
    );
    assert_eq!(codes(&diagnostics), ["T0025"], "{diagnostics:?}");
}

#[test]
fn rejects_patterns_no_anonymous_or_literal_variant_has() {
    let diagnostics = check_source(
        MIXED_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle { radius } => { radius } { side, other } => { side } 7 => { 1.0 } 42 => { 1.0 } \"GET\" => { 2.0 } Dot => { 0.0 } }; }",
    );
    assert!(has_code(&diagnostics, "T0028"), "{diagnostics:?}");
    assert!(has_code(&diagnostics, "T0031"), "{diagnostics:?}");
}

#[test]
fn rejects_two_anonymous_variants_with_the_same_fields_or_two_equal_literals() {
    let diagnostics = check_source(
        "type Shape = | { side: f32; } | { side: i32; } | 1 | 1;",
        "let X = 1;",
    );
    let duplicates: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0032").collect();
    assert_eq!(duplicates.len(), 2, "{diagnostics:?}");
}

// Anonymous record and literal variant values are built
// from the expected union type.
#[test]
fn accepts_constructing_anonymous_record_and_literal_variant_values() {
    let accepted = check_source(
        MIXED_TYPES,
        "let f(): Shape { let s: Shape = { side: 1.0 }; return s; } let g(): Shape { let c: Shape = 42; return c; } let h(): Shape { return \"GET\"; }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn rejects_values_no_anonymous_or_literal_variant_has() {
    let rejected = check_source(
        MIXED_TYPES,
        "let f(): Shape { let s: Shape = { other: 1.0 }; return s; } let g(): Shape { let c: Shape = 7; return c; }",
    );
    assert_eq!(codes(&rejected), ["T0008", "T0002"], "{rejected:?}");
    assert!(
        rejected[0].message.contains("no anonymous record variant"),
        "{rejected:?}"
    );
}

#[test]
fn accepts_negative_literal_variants_parse_match_and_construct() {
    let accepted = check_source(
        "type Code = | -1 | 0 | 1;",
        "let f(move c: Code): i32 { return match (c) { -1 => { 0 } 0 => { 1 } 1 => { 2 } }; } let g(): Code { let c: Code = -1; return c; }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn rejects_two_named_variants_with_the_same_numeric_code() {
    let diagnostics = check_source(
        "type Status = | A = 1 | B = 0x1 | C = 2 | D = -2;",
        "let X = 1;",
    );
    let duplicates: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0032").collect();
    assert_eq!(duplicates.len(), 1, "{diagnostics:?}");
    assert!(duplicates[0].message.contains("`B`"), "{diagnostics:?}");
}

// `Circle c` binds the named record variant's payload.
#[test]
fn rejects_payload_binding_has_the_named_record_variant_type() {
    let accepted = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle c => { c.radius } Square q => { q.side } Dot => { 0.0 } }; }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
    let rejected = check_source(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle c => { c.side } Square q => { q.side } Dot => { 0.0 } }; }",
    );
    assert!(has_code(&rejected, "T0006"), "{rejected:?}");
}

// Nested patterns count toward exhaustiveness.
const NESTED_TYPES: &str =
    "type Inner = | A | B; type Outer = | Wrap { inner: Inner; size: i32; } | Empty;";

#[test]
fn rejects_nested_patterns_are_checked_for_exhaustiveness() {
    let missing = check_source(
        NESTED_TYPES,
        "let f(move o: Outer): i32 { return match (o) { Wrap { inner: Inner.A } => { 1 } Empty => { 0 } }; }",
    );
    assert_eq!(codes(&missing), ["T0025"], "{missing:?}");
    assert!(
        missing[0].message.contains("`Wrap { inner: B }`"),
        "{missing:?}"
    );

    let complete = check_source(
        NESTED_TYPES,
        "let f(move o: Outer): i32 { return match (o) { Wrap { inner: Inner.A } => { 1 } Wrap { inner: Inner.B, size } => { size } Empty => { 0 } }; }",
    );
    assert!(complete.is_empty(), "{complete:?}");

    let redundant = check_source(
        NESTED_TYPES,
        "let f(move o: Outer): i32 { return match (o) { Wrap w => { 1 } Wrap { inner: Inner.B } => { 2 } Empty => { 0 } }; }",
    );
    assert_eq!(codes(&redundant), ["T0026"], "{redundant:?}");
}

// A binding can't reuse a variant name.
#[test]
fn rejects_a_binding_named_like_a_variant() {
    let nested = check_source_allowing(
        NESTED_TYPES,
        "let f(move o: Outer): i32 { return match (o) { Wrap { inner: A } => { 1 } Empty => { 0 } }; }",
        "R0031",
    );
    let reused = nested
        .iter()
        .find(|d| d.code == "T0033")
        .unwrap_or_else(|| panic!("{nested:?}"));
    assert_eq!(
        reused.repairs[0].edits[0].replacement, "Inner.A",
        "{reused:?}"
    );

    let payload = check_source_allowing(
        SHAPE_TYPES,
        "let f(move s: Shape): f32 { return match (s) { Circle Dot => { 1.0 } Square { side } => { side } Dot => { 0.0 } }; }",
        "R0031",
    );
    assert!(has_code(&payload, "T0033"), "{payload:?}");
}

#[test]
fn accepts_literal_patterns_taking_the_scrutinee_type() {
    let diagnostics = check_source(
        "",
        "let f(n: u8): i32 { return match (n) { 1 => { 10 } 2 => { 20 } }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0025"], "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let f(n: u8): i32 { return match (n) { 300 => { 10 } }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0025", "T0029"], "{diagnostics:?}");
}

#[test]
fn accepts_match_and_if_values_typed_by_the_expected_type() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let a(move c: Color): u64 {{ let v: u64 = match (c) {{ Red => {{ 1 }} Green => {{ 2 }} }}; return v; }}\
             let b(move c: Color): u64 {{ return match (c) {{ Red => {{ 1 }} Green => {{ 2 }} }}; }}\
             let d(x: bool): u64 {{ let v: u64 = if (x) {{ 1 }} else {{ 2 }}; return v; }}\
             let e(x: bool): u8 {{ return if (x) {{ 1 }} else {{ 2 }}; }}\
             let h(move c: Color): i32 {{\
                let g: Box<dyn Fn(i32) -> i32> = match (c) {{\
                    Red => {{ Box.new((x) => {{ return x; }}) }}\
                    Green => {{ Box.new((x) => {{ return x + 1; }}) }}\
                }};\
                return g(1);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_match_arm_literal_that_does_not_fit_the_expected_type() {
    let diagnostics = check_source(
        INFERENCE,
        &format!("{INFERENCE_BODIES}let main(move c: Color): u8 {{ let v: u8 = match (c) {{ Red => {{ 1 }} Green => {{ 300 }} }}; return v; }}"),
    );
    assert_eq!(codes(&diagnostics), ["T0029"], "{diagnostics:?}");
}

#[test]
fn accepts_variants_of_one_union_joined_across_branches() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let a(move c: Color): i32 {{ let v = match (c) {{ Red => {{ Maybe.None }} Green => {{ Maybe.Some {{ value: 1; }} }} }}; return takeM(move v); }}\
             let b(move c: Color): i32 {{ let v: Maybe<i32> = match (c) {{ Red => {{ Maybe.None }} Green => {{ Maybe.Some {{ value: 1; }} }} }}; return takeM(move v); }}\
             let d(x: bool): i32 {{ let v = if (x) {{ Maybe.None }} else {{ Maybe.Some {{ value: 1; }} }}; return takeM(move v); }}\
             let e(x: bool): i32 {{ return takeM(if (x) {{ Maybe.None }} else {{ Maybe.Some {{ value: 1; }} }}); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_branches_of_inconsistent_types() {
    for code in [
        "let main(move c: Color): i32 { let v = match (c) { Red => { 1 } Green => { true } }; return 0; }",
        "let main(x: bool): i32 { let v = if (x) { Maybe.Some { value: 1; } } else { Other.Thing }; return 0; }",
    ] {
        let diagnostics = check_source(INFERENCE, &format!("{INFERENCE_BODIES}{code}"));
        assert_eq!(codes(&diagnostics), ["T0002"], "{code}: {diagnostics:?}");
    }
}

// A value typed as one variant matches as its union.
#[test]
fn accepts_a_match_on_a_value_typed_as_one_variant() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let main(): i32 {{ let v = Maybe.Some {{ value: 1; }}; let w = v.value;\
             match (v) {{ Some s => {{ return w; }} None => {{ return 0; }} }}; }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Option` and `Result` are ordinary prelude
// unions, so the exhaustiveness checker covers them unchanged.
#[test]
fn rejects_a_match_on_option_or_result_missing_a_variant() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<i32>): i32 { return match (o) { Option.Some s => { s.value } }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0025"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("None"), "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let f(r: Result<i32, bool>): i32 { return match (r) { Result.Ok ok => { ok.value } }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0025"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("Err"), "{diagnostics:?}");
}

#[test]
fn accepts_an_exhaustive_match_on_option_and_result() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<i32>, r: Result<i32, bool>): i32 {\
            let a = match (o) { Option.Some s => { s.value } Option.None => { 0 } };\
            let b = match (r) { Result.Ok ok => { ok.value } Result.Err err => { 1 } };\
            return a + b;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_nested_option_match_missing_an_inner_variant() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<Option<i32>>): i32 { return match (o) {\
            Option.Some { value: Option.Some s } => { s.value }\
            Option.None => { 0 }\
         }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0025"], "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let f(o: Option<Option<i32>>): i32 { return match (o) {\
            Option.Some { value: Option.Some s } => { s.value }\
            Option.Some { value: Option.None } => { 1 }\
            Option.None => { 0 }\
         }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A tuple's type is its elements'; a destructuring `let`
// needs a tuple of the same length.
#[test]
fn rejects_tuple_types_and_destructuring() {
    let accepted = check_source(
        "",
        "let swap(p: (i32, bool)): (bool, i32) { let (a, b) = p; return (b, a); } \
         let main(): i32 { let (x, (y, _)) = (1, (2u8, true)); let (f, n) = swap((x, false)); return n; }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
    for source in [
        "let main(): i32 { let t: (i32, bool) = (1, 2); return 0; }",
        "let main(): i32 { let (a, b) = (1, true, 2); return a; }",
        "let main(): i32 { let (a, b) = 1; return a; }",
        "let main(): (i32, bool) { return (true, 1); }",
    ] {
        let diagnostics = check_source("", source);
        assert!(has_code(&diagnostics, "T0002"), "{source} {diagnostics:?}");
    }
}

#[test]
fn accepts_to_repr_and_try_from_repr_on_a_union_with_codes() {
    let accepted = check_source(
        "@repr(u16) type Status = | Ok = 200 | Created | NotFound = 404 | 500; type Code = | 1 | 2 | A;",
        "let f(move s: Status): u16 { return Status.toRepr(s); }\
         let g(n: u16): Option<Status> { return Status.tryFromRepr(n); }\
         let h(move c: Code): i32 { return c |> Code.toRepr(); }\
         let k(): Option<Code> { return Code.tryFromRepr(3); }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
    let wrong = check_source(
        "@repr(u16) type Status = | Ok = 200 | Created;",
        "let f(move s: Status): i32 { return Status.toRepr(s); }\
         let g(n: i32): Option<Status> { return Status.tryFromRepr(n); }",
    );
    assert_eq!(
        wrong.iter().filter(|d| d.code == "T0002").count(),
        2,
        "{wrong:?}"
    );
}

#[test]
fn rejects_to_repr_on_a_union_without_codes() {
    let diagnostics = check_source(
        "type Shape = | Dot | Circle { radius: f32; } type Verb = | \"GET\";",
        "let f(move s: Shape): i32 { return Shape.toRepr(s); }\
         let g(n: i32): Option<Verb> { return Verb.tryFromRepr(n); }",
    );
    assert_eq!(
        diagnostics.iter().filter(|d| d.code == "T0070").count(),
        2,
        "{diagnostics:?}"
    );
}

// An adopted schema variant is a payload, so its
// union has no codes; one code out of range is reported once, not again for
// every implied code after it.
#[test]
fn rejects_codes_on_a_union_with_an_adopted_schema_and_reports_a_range_once() {
    let adopted = check_source(
        "type schema Rectangle = { w: f32; h: f32; } @repr(u8) type Shape = | Rectangle | Dot;",
        "let f(move s: Shape): u8 { return Shape.toRepr(s); }",
    );
    assert_eq!(
        adopted.iter().filter(|d| d.code == "T0070").count(),
        2,
        "the `@repr(u8)` and the call: {adopted:?}"
    );
    let cascade = check_source("@repr(u8) type S = | A = 300 | B | C;", "let X = 1;");
    assert_eq!(
        cascade.iter().filter(|d| d.code == "T0069").count(),
        1,
        "{cascade:?}"
    );
}

// An arm whose block returns on every path is `never`, so it joins any
// arm type (01 §05.02 "`never`").
#[test]
fn accepts_a_match_arm_that_returns_beside_a_value() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<i32>): i32 { let v = match (o) { .Some(x) => { x + 1 } .None => { return -1; } }; return v; }",
    );
    assert!(
        diagnostics.is_empty(),
        "the `.None` arm leaves {diagnostics:?}"
    );
}

// A let-else before a block's value: the `else` block leaves, so the
// rest of the block gives the value (06 §15.10 "Let-else").
#[test]
fn accepts_let_else_before_a_value() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<i32>, flag: bool): i32 { let v = match (flag) { true => { let .Some(x) = o else { return -1; }; x + 1 } false => { 0 } }; return v; }",
    );
    assert!(
        diagnostics.is_empty(),
        "the rest gives the value {diagnostics:?}"
    );
}

// The `else` block of a let-else that can finish is T0096, and the
// function's missing return isn't reported beside it.
#[test]
fn rejects_let_else_whose_else_block_falls_through() {
    let diagnostics = check_source(
        "",
        "let f(o: Option<i32>): i32 { let .Some(x) = o else { let y = 1; }; return x; }\nlet g(o: Option<i32>): unit { let .Some(x) = o else { }; }",
    );
    assert_eq!(codes(&diagnostics), ["T0096", "T0096"], "{diagnostics:?}");
}

// A let-else whose pattern always matches is no overlap.
#[test]
fn accepts_let_else_with_a_pattern_that_always_matches() {
    let diagnostics = check_source(
        "",
        "let f(p: (i32, i32)): i32 { let (a, b) = p else { return 0; }; return a + b; }",
    );
    assert!(diagnostics.is_empty(), "no overlap {diagnostics:?}");
}

// 02 §06.01.06: matching a read value binds views into it, and a method's
// `this` reads its receiver, so its payload is viewed, not moved.
#[test]
fn accepts_a_match_on_this_viewing_a_payload() {
    let codes = crate::driver::test_helpers::check_codes(
        "type Problem =\n  | Missing { path: String }\n  | Other;\n\
         impl Problem = {\n  let message(this): String;\n  let rename(mut this): unit;\n}",
        "impl Problem = {\
           let message(this): String {\
             return match (this) {\
               | Missing { path } => { String.withText(String.from(\"missing \"), path) }\
               | Other => { String.from(\"other\") }\
             };\
           }\
           let rename(mut this) {\
             match (this) {\
               | Missing { path: mut path } => { String.push(mut path, \"!\"); }\
               | Other => {}\
             };\
           }\
         }",
    );
    assert!(codes.is_empty(), "the payload is viewed {codes:?}");
}
