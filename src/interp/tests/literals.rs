use super::*;

#[test]
fn accepts_integer_arithmetic_and_calls() {
    let got = returns(
        "",
        "let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 { return add(2, 3) * 4 - 6 / 2 % 2; }",
    );
    assert_eq!(got, "19", "(2 + 3) * 4 - 1 {got:?}");
}

#[test]
fn accepts_mutable_locals_loops_and_conditions() {
    let got = returns(
        "",
        "let main(): i32 {\
           let mut total = 0;\
           for (let mut i = 0; i < 5; i = i + 1) { total += i; }\
           let mut n = 3;\
           while (n > 0) { n -= 1; total = total + 10; }\
           if (total == 40) { total = total * 2; }\
           let parity = if (total % 2 == 0) { 1 } else { 0 };\
           return if (parity == 1) { total } else { 0 };\
         }",
    );
    assert_eq!(got, "80", "0+1+2+3+4 + 30, doubled {got:?}");
}

#[test]
fn accepts_floats_and_booleans() {
    let got = returns(
        "",
        "let main(): f64 {\
           let half = 1.0 / 2.0;\
           let both = true && !false;\
           return if (both) { half * 3.0 } else { 0.0 };\
         }",
    );
    assert_eq!(got, "1.5", "{got:?}");
}

#[test]
fn accepts_records_field_access_and_assignment() {
    let got = returns(
        "type Point = { x: i32; y: i32; }",
        "let main(): i32 {\
           let mut p = Point { x: 1; y: 2; };\
           p.y = 10;\
           let q = Point { x: 5; ...p };\
           return q.x + q.y;\
         }",
    );
    assert_eq!(got, "15", "{got:?}");
}

#[test]
fn accepts_wrapping_and_saturating_at_the_widest_types() {
    let got = returns(
        "",
        "let main(): bool {\
           let a = 18446744073709551615u64;\
           let zero = 0i128;\
           let max = 170141183460469231731687303715884105727i128;\
           let low = zero.saturatingSub(max).saturatingSub(5i128);\
           return a.wrappingMul(a) == 1u64 && low == zero - max - 1i128;\
         }",
    );
    assert_eq!(got, "true", "{got:?}");
}

#[test]
fn accepts_nan_as_unordered() {
    let got = returns(
        "",
        "let main(): bool {\
           let z = 0.0; let n = z / z;\
           return !(n < 1.0) && !(n <= 1.0) && !(n >= 1.0) && n != n && !(n == n);\
         }",
    );
    assert_eq!(got, "true", "{got:?}");
}

#[test]
fn accepts_checked_arithmetic_that_overflows_without_an_abort() {
    let got = returns(
        "",
        "let main(): bool {\
           let big = 2147483647;\
           let none = match (big.checkedAdd(1)) { Some s => { false } None => { true } };\
           return none && big.wrappingAdd(1) == -2147483648;\
         }",
    );
    assert_eq!(got, "true", "{got:?}");
}

#[test]
fn accepts_a_returning_run_without_a_report() {
    let run = run_main("", "let main(): i32 { return 1; }");
    assert_eq!(run.report, None, "{run:?}");
}

#[test]
fn accepts_locals_destroyed_in_reverse_declaration_order() {
    let (outcome, log) = drops(
        "",
        "let main(): i32 { let a = Guard { id: 1; }; let b = Guard { id: 2; }; return 0; }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    assert_eq!(log, ["Guard { id: 2 }", "Guard { id: 1 }"], "{log:?}");
}

// A float `sum` adds in the balanced-tree order of 03 §10.02:
// (1e16 + 1) + (-1e16 + 1) is 0, where left to right gives 1.
#[test]
fn accepts_a_float_sum_in_balanced_tree_order() {
    let got = returns(
        "",
        "let main(): f64 { let mut v: Vec<f64> = Vec.new();\
           Vec.push(mut v, 10000000000000000.0); Vec.push(mut v, 1.0);\
           Vec.push(mut v, -10000000000000000.0); Vec.push(mut v, 1.0);\
           let folded: f64 = Slice.fold(v, 0.0, (acc: f64, x: f64) => { return acc + x; });\
           return Slice.sum(v) * 10.0 + folded; }",
    );
    assert_eq!(got, "1", "tree sum 0, left-to-right fold 1: {got}");
}

// The number conversions run. `from` widens exactly,
// `fromLossy` wraps an integer and truncates a float toward zero, and
// `tryFrom` is `None` outside the target's range.
#[test]
fn accepts_number_conversions_run_to_their_values() {
    let got = returns(
        "",
        "let main(): i64 {\
           let x: i32 = -7;\
           let wide = i64.from(x);\
           let lossy = u8.fromLossy(300);\
           let thousand: i64 = 1000;\
           let zero: i64 = 0;\
           let none = match (u8.tryFrom(300)) { Some { value: v } => { i64.from(v) } None => { thousand } };\
           let some = match (u8.tryFrom(200)) { Some { value: v } => { i64.from(v) } None => { zero } };\
           let cut = i32.fromLossy(-2.75);\
           let big = u8.fromLossy(1000.5);\
           let h: f32 = 2.5;\
           let back = i64.fromLossy(f64.from(h) * 4.0);\
           return wide + i64.from(lossy) * 10 + none + some + i64.from(cut) * 10000 + i64.from(big) * 100000 + back;\
         }",
    );
    // -7 + 44*10 + 1000 + 200 - 20000 + 255*100000 + 10
    let expected: i64 = -7 + 440 + 1000 + 200 - 20000 + 25_500_000 + 10;
    assert_eq!(got, expected.to_string(), "{got}");
}

// `Vec.sortBy` with a key whose `Ord` is a user impl: here a reversed one,
// so the sort is descending, and equal keys keep their order.
#[test]
fn accepts_sort_by_a_key_with_a_user_ord() {
    let got = returns(
        "type Key = { major: i32; }\
         impl Key = { when Ord; }\
         type P = { id: i32; k: i32; }",
        "impl Key = { when Ord { let cmp(this, other) {\
           return if (this.major > other.major) { Ordering.Less } else if (this.major < other.major) { Ordering.Greater } else { Ordering.Equal };\
         } } }\
         let main(): i32 {\
           let mut ps: Vec<P> = Vec.new();\
           Vec.push(mut ps, P { id: 1; k: 2; }); Vec.push(mut ps, P { id: 2; k: 5; });\
           Vec.push(mut ps, P { id: 3; k: 2; }); Vec.push(mut ps, P { id: 4; k: 5; });\
           Vec.sortBy(mut ps, (p: P) => { return Key { major: p.k; }; });\
           return Vec.fold(move ps, 0, (acc: i32, move p: P) => { return acc * 10 + p.id; });\
         }",
    );
    assert_eq!(got, "2413", "descending by k, stable within a key {got:?}");
}

// `f16.fromLossy` rounds once to the nearest `f16`, ties to even, and
// `f32.from` and `f64.from` take it back exactly (06 §15.09.06).
#[test]
fn accepts_f16_rounding_to_the_nearest_half() {
    let got = returns(
        "type Pair = { a: f16; b: f16; }",
        "let r(x: f64): f64 { return f64.from(f16.fromLossy(x)); }\
         let bit(c: bool): i64 { return if (c) { 1 } else { 0 }; }\
         let main(): i64 {\
           let zero: f64 = 0.0;\
           let nan = zero / zero;\
           let inf = 1.0 / zero;\
           let mut v: Vec<f16> = Vec.new();\
           Vec.push(mut v, f16.fromLossy(0.5));\
           let p = Pair { a: v[0]; b: f16.fromLossy(-2.0); };\
           return bit(r(65504.0) == 65504.0)\
             + bit(r(65519.0) == 65504.0) * 10\
             + bit(r(65520.0) == inf) * 100\
             + bit(r(1.00048828125) == 1.0) * 1000\
             + bit(r(1.00146484375) == 1.001953125) * 10000\
             + bit(r(0.000000059604644775390625) == 0.000000059604644775390625) * 100000\
             + bit(r(0.0000000298023223876953125) == 0.0) * 1000000\
             + bit(r(0.00000004470348358154296875) == 0.000000059604644775390625) * 10000000\
             + bit(r(nan) != r(nan)) * 100000000\
             + bit(1.0 / r(-0.0) == -inf) * 1000000000\
             + bit(r(1.00048828125 + 0.0000000000009094947017729282379150390625) == 1.0009765625) * 10000000000\
             + bit(f32.from(p.a) + f32.from(p.b) == -1.5) * 100000000000;\
         }",
    );
    assert_eq!(got, "111111111111", "each digit is one edge value: {got}");
}

// 02 §07.06.15: a `str` parameter given a `String` runs the `str` methods on
// its text.
#[test]
fn accepts_str_methods_on_a_parameter_given_a_string() {
    let got = returns(
        "",
        "let has(t: str): bool { return t.contains(\":\") && t.startsWith(\"a\"); }\
         let main(): bool { let s = String.from(\"a:b\"); return has(s); }",
    );
    assert_eq!(got, "true", "{got:?}");
}

// The lexer decodes a character literal, so a backslash is one character
// when it is run (06 §15.16).
#[test]
fn accepts_a_backslash_character_literal() {
    let got = returns("", "let main(): u32 { return u32.from('\\\\'); }");
    assert!(got == "92", "the backslash's code: {got}");
}
