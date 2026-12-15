use super::*;

const PLAIN: &str = "@dyn trait Area = { let area(this): f32; }\
     type Plain = { value: i32; shape: Box<dyn Area>; }";

/// The message of the one diagnostic with `code`.
fn message(source: &str, code: &str) -> String {
    let diagnostics = check_source(PLAIN, source);
    let found: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == code)
        .collect();
    assert!(found.len() == 1, "one {code} {diagnostics:?}");
    found[0].message.clone()
}

// 01 §05.04.07: a derived trait's method on a type without it names the
// part that blocks it.
#[test]
fn rejects_a_derived_method_on_a_type_without_it() {
    let clone = message("let f(p: Plain): Plain { return p.clone(); }", "T0006");
    assert!(
        clone.ends_with("; `main:Plain` has no `Clone`: its field `shape` (`core:Box<dyn Area, core:Global>`) has none"),
        "{clone}"
    );
    let eq = message(
        "let f(a: Plain, b: Plain): bool { return Plain.eq(a, b); }",
        "T0006",
    );
    assert!(
        eq.contains("`main:Plain` has no `Eq`: its field `shape`"),
        "{eq}"
    );
}

// 01 §05.04.07: a bound a type lacks a derived trait for names the part
// that blocks it.
#[test]
fn rejects_a_derived_bound_a_type_lacks() {
    let bound = message(
        "let largest<T: Ord>(a: T, b: T): bool { return a < b; }\
         let f(a: Plain, b: Plain): bool { return largest(a, b); }",
        "T0037",
    );
    assert!(
        bound.ends_with(
            "of `largest`: its field `shape` (`core:Box<dyn Area, core:Global>`) has none"
        ),
        "{bound}"
    );
}

// A field that is missing, not a derived method, says nothing more.
#[test]
fn rejects_a_missing_field_with_no_derived_note() {
    let missing = message("let f(p: Plain): i32 { return p.count; }", "T0006");
    assert!(
        missing == "type `main:Plain` has no field `count`",
        "{missing}"
    );
}

// 01 §05.04.07: each type's derived trait is decided once, so types that
// share their parts are answered at once.
#[test]
fn accepts_derived_eq_for_types_that_share_their_parts_at_once() {
    let started = std::time::Instant::now();
    let diagnostics = check_source(
        &doubling_types("i32"),
        "let same(a: T40, b: T40): bool { return a == b; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "each type is decided once {:?}",
        started.elapsed()
    );
}

#[test]
fn rejects_derived_eq_for_types_that_share_a_part_without_it() {
    let types = format!(
        "@dyn trait Area = {{ let area(this): f32; }}\n{}",
        doubling_types("Box<dyn Area>")
    );
    let diagnostics = check_source(&types, "let same(a: T40, b: T40): bool { return a == b; }");
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.len() == 1, "one diagnostic {diagnostics:?}");
}
