//! Argument marks against parameter modes (02 §06.01.06).

use super::*;

const POINT: &str = "type P = { v: i32; }";

fn codes_of(source: &str) -> Vec<String> {
    check_source(POINT, source)
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect()
}

#[test]
fn rejects_a_missing_mut_mark() {
    let codes = codes_of(
        "let bump(mut p: P) { p.v = 2; }\
         let main() { let mut b = P { v: 1; }; bump(b); }",
    );
    assert_eq!(codes, ["T0083"], "the call changes `b` {codes:?}");
}

#[test]
fn rejects_a_mark_on_a_read_parameter() {
    for call in ["read(mut b)", "read(move b)"] {
        let codes = codes_of(&format!(
            "let read(p: P): i32 {{ return p.v; }}\
             let main(): i32 {{ let mut b = P {{ v: 1; }}; return {call}; }}"
        ));
        assert_eq!(codes, ["T0083"], "{call}: {codes:?}");
    }
}

#[test]
fn rejects_a_mut_mark_on_a_by_value_parameter() {
    let codes = codes_of(
        "let take(move p: P): i32 { return p.v; }\
         let main(): i32 { let mut b = P { v: 1; }; return take(mut b); }",
    );
    assert_eq!(codes, ["T0083"], "{codes:?}");
}

#[test]
fn rejects_a_mut_argument_that_cant_be_written() {
    let codes = codes_of(
        "let bump(mut p: P) { p.v = 2; }\
         let main() { let b = P { v: 1; }; bump(mut b); }",
    );
    assert_eq!(codes, ["T0013"], "`b` is not `mut` {codes:?}");
}

#[test]
fn rejects_a_write_through_a_read_parameter() {
    let codes = codes_of("let set(p: P) { p.v = 2; }");
    assert_eq!(codes, ["T0013"], "{codes:?}");
}

#[test]
fn accepts_a_bare_parameter_whose_type_isnt_copy_as_a_read() {
    let codes = codes_of(
        "let read(p: P): i32 { return p.v; }\
         let main(): i32 { let b = P { v: 1; }; let n = read(b); return n + read(b); }",
    );
    assert!(codes.is_empty(), "`read` reads `b`, so `b` stays {codes:?}");
}

#[test]
fn rejects_a_move_mark_on_a_bare_parameter_whose_type_isnt_copy() {
    let codes = codes_of(
        "let read(p: P): i32 { return p.v; }\
         let main(): i32 { let b = P { v: 1; }; return read(move b); }",
    );
    assert_eq!(codes, ["T0083"], "a bare parameter reads {codes:?}");
}

#[test]
fn accepts_a_bare_generic_parameter_and_function_type_parameter_as_reads() {
    let codes = codes_of(
        "let look<T>(x: T): i32 { return 1; }\
         let apply<F: Fn(P) -> i32>(f: F, p: P): i32 { return f(p); }\
         let main(): i32 {\
           let b = P { v: 1; };\
           let n = look(b) + look(b);\
           return n + apply((q: P) => { return q.v; }, b) + b.v;\
         }",
    );
    assert!(codes.is_empty(), "each bare parameter reads {codes:?}");
}

#[test]
fn rejects_returning_a_bare_parameter_whose_type_isnt_copy_as_owned() {
    let codes = codes_of("let keep(p: P): P { return p; }");
    assert!(
        !codes.is_empty(),
        "`p` is read, so it can't be returned owned {codes:?}"
    );
}

#[test]
fn accepts_an_impl_taking_by_value_a_copy_type_the_trait_reads() {
    let codes = check_source(
        "type Meters = { value: f32; }\
         trait Conv<T> = { let conv(value: T): Self; }\
         impl Meters = { when Conv<f32> { let conv(value: f32): Meters; } }",
        "impl Meters = { when Conv<f32> { let conv(value: f32): Meters { return Meters { value: value; }; } } }\
         let make<S: Conv<U>, U>(u: U): S { return S.conv(u); }\
         let main(): f32 { let m: Meters = make(2.0); return m.value + Meters.conv(1.0).value; }",
    )
    .iter()
    .map(|diagnostic| diagnostic.code.clone())
    .collect::<Vec<_>>();
    let mut codes = codes;
    codes.sort_unstable();
    // The signature and the body's types say what the trait's do, so they
    // are W0007 and W0009, and no T0042 (01 §05.04.06).
    assert_eq!(
        codes,
        ["W0007", "W0009", "W0009"],
        "a read of `f32` is its copy"
    );
}

#[test]
fn accepts_a_typed_lambda_parameter_taking_the_mode_of_its_function_type() {
    let codes = codes_of(
        "let main(): i32 {\
           let o = Option.Some { value: P { v: 4; } };\
           return Option.map(move o, (p: P) => { return p.v; }) |> Option.unwrapOr($, 0);\
         }",
    );
    assert!(
        codes.is_empty(),
        "`map` gives the value, so `p` takes it {codes:?}"
    );
}

// 01 §05.07: nominal types that are each other's base are T0030, and a
// `let` of one still checks: whether it is `Copy` ends at the cycle.
#[test]
fn rejects_nominal_types_that_are_each_others_base() {
    let codes = crate::driver::test_helpers::check_codes(
        "type A = nominal B;\ntype B = nominal A;",
        "let f(a: A): unit { let c = a; }",
    );
    assert!(codes.contains(&"T0030".to_owned()), "{codes:?}");
}

// 06 §15.06 "The declaration decides the call form": a function without `this` is called
// through its type.
#[test]
fn rejects_a_function_without_this_called_on_a_value() {
    let diagnostics = check_source(
        "type Rect = { w: f32; }\nimpl Rect = { let unit(): Rect; let area(this): f32; }",
        "impl Rect = { let unit() { return Rect { w: 1.0; }; } let area(this) { return this.w; } }\n\
         let main(): f32 { let r = Rect.unit(); let s = r.unit(); return s.area() + Rect.area(r); }",
    );
    let found: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0099").collect();
    assert!(found.len() == 1, "one T0099, at `r.unit` {diagnostics:?}");
    let repair = &found[0].repairs[0];
    assert!(
        repair.edits[0].replacement == "Rect",
        "the repair writes the type {repair:?}"
    );
}

#[test]
fn rejects_a_missing_move_mark_with_a_repair() {
    let diagnostics = check_source(
        POINT,
        "let take(move p: P): i32 { return p.v; }\
         let main(): i32 { let b = P { v: 1; }; return take(b); }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["T0083"], "the call takes `b` {codes:?}");
    let repair = &diagnostics[0].repairs[0];
    assert!(
        repair.edits.len() == 1 && repair.edits[0].replacement == "move ",
        "the repair writes `move` {repair:?}"
    );
}

#[test]
fn accepts_a_by_value_argument_that_is_a_temporary_or_copy() {
    let codes = codes_of(
        "let take(move p: P): i32 { return p.v; }\
         let twice(move n: i32): i32 { return n * 2; }\
         let main(): i32 { let n = 3; return take(P { v: 1; }) + twice(n); }",
    );
    assert!(
        codes.is_empty(),
        "a temporary and a `Copy` value need no mark {codes:?}"
    );
}
