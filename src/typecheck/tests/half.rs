//! `f16` (06 §15.09.06): a 16-bit float for storage, converted to and from
//! `f32` and `f64` and never computed with.

use super::*;

const VERTEX: &str = "type Vertex = { u: f16; v: f16; }";

#[test]
fn accepts_storing_and_converting_an_f16() {
    let source = "let pack(u: f32, v: f64): Vertex {\
                    return Vertex { u: f16.fromLossy(u); v: f16.fromLossy(v); };\
                  }\
                  let width(a: Vertex): f32 {\
                    let first = a.u;\
                    let again = a.u;\
                    let wide: f64 = f64.from(again);\
                    return f32.from(first) + f32.fromLossy(wide);\
                  }\
                  let main(): i32 {\
                    let mut halves: Vec<f16> = Vec.new();\
                    Vec.push(mut halves, f16.fromLossy(0.5));\
                    let w = width(pack(1.5, 2.5));\
                    return 0;\
                  }";
    let codes = check_codes(VERTEX, source);
    assert!(codes.is_empty(), "f16 is stored and converted {codes:?}");
}

#[test]
fn rejects_arithmetic_on_an_f16() {
    for expression in ["a.u + a.v", "a.u * a.v", "-a.u"] {
        let source = format!("let f(a: Vertex): f16 {{ return {expression}; }}");
        let codes = check_codes(VERTEX, &source);
        assert_eq!(codes, vec!["T0019"], "{expression}: {codes:?}");
    }
}

#[test]
fn rejects_comparing_an_f16() {
    for expression in ["a.u < a.v", "a.u == a.v"] {
        let source = format!("let f(a: Vertex): bool {{ return {expression}; }}");
        let codes = check_codes(VERTEX, &source);
        assert_eq!(codes, vec!["T0019"], "{expression}: {codes:?}");
    }
}

#[test]
fn rejects_a_float_literal_as_an_f16() {
    let codes = check_codes("", "let f(): f16 { return 1.5; }");
    assert_eq!(codes, vec!["T0002"], "{codes:?}");
}

#[test]
fn rejects_a_lossy_from_into_an_f16() {
    let codes = check_codes("", "let f(x: f32): f16 { return f16.from(x); }");
    assert_eq!(codes, vec!["T0059"], "{codes:?}");
}

#[test]
fn rejects_an_f16_to_or_from_an_integer() {
    for body in [
        "let f(h: f16): i32 { return i32.fromLossy(h); }",
        "let f(h: f16): i32 { return i32.floor(h); }",
        "let f(n: i32): f16 { return f16.fromLossy(n); }",
        "let f(h: f16): Option<f16> { return f16.tryFrom(h); }",
    ] {
        let codes = check_codes("", body);
        assert_eq!(codes, vec!["T0059"], "{body}: {codes:?}");
    }
}

#[test]
fn rejects_printing_an_f16() {
    let codes = check_codes(
        "",
        "let f(h: f16): unit { let line = \"{h}\"; print(line); }",
    );
    assert_eq!(codes, vec!["T0037"], "an f16 has no Show: {codes:?}");
}
