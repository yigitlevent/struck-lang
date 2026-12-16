//! 01 §05.03 "Cheap variants" and "`is` expressions", 06 §15.05
//! "Or-patterns" and "Guards": the rules the conformance fixtures don't
//! pin.

use crate::driver::test_helpers::check_codes;
use crate::project::load_project;
use crate::resolver::resolve_project;
use crate::test_support::TempProject;

/// The codes resolving `source` alone gives.
fn resolution_codes(source: &str) -> Vec<String> {
    let project = TempProject::with_source("resolve", source);
    let loaded = load_project(project.path()).unwrap();
    resolve_project(&loaded)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

const SHAPES: &str =
    "type Shape = | Circle { r: i32 } | Square { side: i32 } | Label { text: String } | Dot;\n\
                      type Pair = | Both { a: i32; b: i32 } | Neither;";

#[test]
fn rejects_or_pattern_bindings_of_different_types() {
    let codes = check_codes(
        SHAPES,
        "let f(s: Shape): i32 {\
            return match (s) {\
                .Circle { r: x } | .Label { text: x } => { 1 }\
                .Square { side: _ } | .Dot => { 0 }\
            };\
         }",
    );
    assert!(codes == ["T0087"], "{codes:?}");
}

#[test]
fn rejects_a_positional_pattern_on_a_variant_of_two_fields() {
    let codes = check_codes(
        SHAPES,
        "let f(p: Pair): i32 {\
            return match (p) {\
                Both(a) => { a }\
                .Neither => { 0 }\
            };\
         }",
    );
    // The arm with the error covers nothing, so `Both` is missing too.
    assert!(codes == ["T0025", "T0093"], "{codes:?}");
}

#[test]
fn accepts_a_dot_variant_as_an_argument_a_field_and_a_return() {
    let codes = check_codes(
        &format!("{SHAPES}\ntype Holder = {{ shape: Shape; }}"),
        "let area(s: Shape): i32 { return 0; }\
         let make(): Shape { return .Circle { r: 2 }; }\
         let main(): i32 {\
            let h = Holder { shape: .Dot };\
            return area(.Square { side: 3 }) + area(make());\
         }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_an_is_binding_under_not_or_after_or() {
    for condition in ["!(o is .Some(n)) && n > 0", "o is .None || n > 0"] {
        let codes = resolution_codes(&format!(
            "let f(o: Option<i32>): i32 {{\
                    if ({condition}) {{ return 1; }}\
                    return 0;\
                 }}"
        ));
        assert!(codes == ["R0005"], "{condition}: {codes:?}");
    }
}

#[test]
fn rejects_an_is_binding_that_shadows_a_local() {
    let codes = resolution_codes(
        "let f(o: Option<i32>): i32 {\
            let n = 1;\
            if (o is .Some(n)) { return n; }\
            return 0;\
         }",
    );
    assert!(codes == ["R0010"], "{codes:?}");
}

#[test]
fn accepts_two_is_tests_in_a_chain_without_the_lint() {
    let codes = check_codes(
        "",
        "let f(o: Option<i32>): i32 {\
            if (o is .Some(n)) { return n; } else { if (o is .None) { return 0; } }\
            return 1;\
         }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_equality_on_a_union_whose_variants_hold_values() {
    let codes = check_codes(SHAPES, "let f(s: Shape): bool { return s == .Dot; }");
    assert!(codes.is_empty(), "derived `Eq` (01 §05.04.07): {codes:?}");
}

// `Full` holds an `UnorderedSet`, which has no `Ord`, so `Bag` has none.
#[test]
fn rejects_ordering_a_union_with_a_part_without_ord() {
    let codes = check_codes(
        "type Bag = | Full { items: UnorderedSet<i32> } | Empty;",
        "let f(s: Bag, t: Bag): bool { return s < t; }",
    );
    assert!(codes == ["T0051"], "{codes:?}");
}

// 01 §05.03 "Cheap variants": a dot variant no branch can guide is one
// diagnostic; the later `match` over the value it left reports nothing.
#[test]
fn rejects_a_dot_variant_with_no_union_once() {
    let codes = check_codes(
        "",
        "let main(): i32 {\
            let target: Option<i32> = .Some(8);\
            let goal = match (target) { .Some(n) => { .None } .None => { .None } };\
            return match (goal) { .Some(n) => { n } .None => { 0 } };\
         }",
    );
    assert!(codes == ["T0092", "T0092"], "{codes:?}");
}

// 01 §05.03 "Cheap variants": an arm that never ends gives a later arm no
// type, so the one after takes the first arm's.
#[test]
fn accepts_a_dot_variant_after_an_arm_that_never_ends() {
    let codes = check_codes(
        "type Way = | Keep | Stop | Drop;",
        "let pick(way: Way, v: Option<i32>): Option<i32> {\
            let goal = match (way) { .Keep => { v } .Stop => { panic(\"stop\") } .Drop => { .None } };\
            return goal;\
         }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// 01 §05.03 "Cheap variants", rule 2: an `if` branch that nothing outside
// types takes the earlier branch's type.
#[test]
fn accepts_a_later_if_branch_typed_by_the_earlier_one() {
    let codes = check_codes(
        "",
        "let main(): i64 {
  let flag = true;
  let small = if (flag) { 5i64 } else { 1 };
  let negative = if (flag) { 5i64 } else { -1 };
  let none = if (flag) { Option.Some { value: 3i64 } } else { .None };
  return small + negative;
}",
    );
    assert!(codes.is_empty(), "{codes:?}");
}
