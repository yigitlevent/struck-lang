use super::*;

#[test]
fn accepts_integer_arithmetic_and_calls_natively() {
    returns(
        "let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 { return add(2, 3) * 4 - 6 / 2 % 2; }",
        "19",
    );
}

#[test]
fn accepts_loops_conditions_and_compound_assignment_natively() {
    returns(
        "let main(): i32 {\
           let mut total = 0;\
           for (let mut i = 0; i < 5; i = i + 1) { total += i; }\
           for (let mut j = 0; j < 3; j += 1) { total = total + 100; }\
           let mut n = 3;\
           while (n > 0) { n -= 1; total = total + 10; }\
           if (total == 340) { total = total * 2; } else { total = 0; }\
           let parity = if (total % 2 == 0) { 1 } else { 0 };\
           return total + parity;\
         }",
        "681",
    );
}

#[test]
fn accepts_a_for_loop_over_a_range_natively() {
    returns(
        "let main(): usize {\
           let mut sum: usize = 0;\
           for (let i in 1..5) { sum = sum + i * 10; }\
           for (let i in 3..3) { sum = 999; }\
           return sum;\
         }",
        "100",
    );
}

#[test]
fn accepts_recursion_and_nested_functions_natively() {
    returns(
        "let fact(n: i64): i64 { return if (n <= 1) { 1 } else { n * fact(n - 1) }; }\
         let main(): i64 {\
           let thrice(x: i64): i64 { let twice = x * 2; return twice + x; }\
           return fact(20) / 1000000 + thrice(7);\
         }",
        "2432902008197",
    );
}

#[test]
fn accepts_an_early_return_from_a_loop_natively() {
    returns(
        "let find(limit: i32): i32 {\
           let mut i = 0;\
           while (true) { if (i * i > limit) { return i; } i += 1; }\
           return -1;\
         }\
         let main(): i32 { return find(50); }",
        "8",
    );
}

#[test]
fn accepts_an_overflow_abort_natively() {
    aborts(
        "let main(): i32 { let big = 2147483647; return big + 1; }",
        "overflow at src/main.sr:1:48",
    );
    aborts(
        "let main(): i8 { let a: i8 = 64; return a * 2; }",
        "overflow at src/main.sr:1:41",
    );
    aborts(
        "let main(): u32 { let a: u32 = 1; return a - 2; }",
        "overflow at src/main.sr:1:42",
    );
}

#[test]
fn accepts_a_negation_overflow_abort_natively() {
    aborts(
        "let main(): i64 { let low = -9223372036854775807 - 1; return -low; }",
        "overflow at src/main.sr:1:62",
    );
}

#[test]
fn accepts_division_aborts_natively() {
    aborts(
        "let main(): i32 { let zero = 0; return 7 / zero; }",
        "division by zero at src/main.sr:1:40",
    );
    aborts(
        "let main(): u8 { let zero: u8 = 0; return 7 % zero; }",
        "division by zero at src/main.sr:1:43",
    );
    aborts(
        "let main(): i32 { let low = -2147483647 - 1; let m = -1; return low / m; }",
        "overflow at src/main.sr:1:65",
    );
    aborts(
        "let main(): i32 { let low = -2147483647 - 1; let m = -1; return low % m; }",
        "overflow at src/main.sr:1:65",
    );
}

#[test]
fn accepts_a_compound_assignment_overflow_at_its_value_natively() {
    aborts(
        "let main(): i16 { let mut a: i16 = 32000; a += 1000; return a; }",
        "overflow at src/main.sr:1:48",
    );
}

#[test]
fn accepts_short_circuiting_natively() {
    returns(
        "let boom(): bool { panic(\"evaluated\"); }\
         let main(): i32 {\
           let a = false && boom();\
           let b = true || boom();\
           let c = true && !false;\
           return (if (a) { 1 } else { 0 }) + (if (b) { 10 } else { 0 }) + (if (c) { 100 } else { 0 });\
         }",
        "110",
    );
}

#[test]
fn accepts_left_to_right_evaluation_natively() {
    aborts(
        "let first(): i32 { panic(\"first\"); }\
         let second(): i32 { panic(\"second\"); }\
         let main(): i32 { return first() + second(); }",
        "panic at src/main.sr:1:20: first",
    );
}

#[test]
fn accepts_number_conversions_natively() {
    returns(
        "let main(): i64 {\
           let x: i32 = -7;\
           let wide = i64.from(x);\
           let lossy = u8.fromLossy(300);\
           let cut = i32.fromLossy(-2.75);\
           let big = u8.fromLossy(1000.5);\
           let low = u8.fromLossy(-5.0);\
           let nan = i32.fromLossy(0.0 / 0.0);\
           let h: i32 = 3;\
           let back = i64.fromLossy(f64.from(h) * 4.0);\
           return wide + i64.from(lossy) * 10 + i64.from(cut) * 10000 + i64.from(big) * 100000 + i64.from(low) + i64.from(nan) + back;\
         }",
        "25480445",
    );
    returns(
        "let main(): f32 { let n: i64 = 16777217; return f32.fromLossy(n); }",
        "16777216",
    );
    returns(
        "let main(): f64 { let n: f32 = 0.1; return f64.from(n); }",
        "0.10000000149011612",
    );
}

#[test]
fn accepts_float_arithmetic_and_comparisons_natively() {
    returns(
        "let main(): f64 { let a = 7.5; let b = 2.0; return a % b + a / b * -1.0; }",
        "-2.25",
    );
    returns(
        "let main(): f32 { let a: f32 = 0.1; let b: f32 = 0.2; return a + b; }",
        "0.3",
    );
    returns(
        "let main(): i32 { let nan = 0.0 / 0.0;\
           return (if (nan == nan) { 1 } else { 0 }) + (if (nan != nan) { 10 } else { 0 }) + (if (nan < 1.0) { 100 } else { 0 }) + (if (nan >= 1.0) { 1000 } else { 0 }); }",
        "10",
    );
}

#[test]
fn accepts_bool_char_and_unit_results_natively() {
    returns(
        "let main(): bool { return 'a' != 'b' && true != false; }",
        "true",
    );
    returns("let main(): char { let c = '\\n'; return c; }", "'\\n'");
    returns("let main(): char { return 'é'; }", "'é'");
    returns(
        "let tick(n: i32) { let m = n + 1; }\nlet main() { tick(1); }",
        "unit",
    );
}

#[test]
fn accepts_wide_integers_natively() {
    returns(
        "let main(): i128 { let a: i128 = -170141183460469231731687303715884105727; return a - 1; }",
        "-170141183460469231731687303715884105728",
    );
    returns(
        "let main(): u64 { let a: u64 = 18446744073709551615; return a / 3; }",
        "6148914691236517205",
    );
    returns(
        "let main(): isize { let a: isize = -4; return a * 3; }",
        "-12",
    );
}

#[test]
fn accepts_global_constants_natively() {
    returns(
        "let LIMIT: i32 = 40;\
         let OFFSET = -2;\
         let ALIAS = LIMIT;\
         let main(): i32 { return LIMIT + OFFSET + ALIAS; }",
        "78",
    );
}

// ----- Data and drops -------------------------------------

#[test]
fn accepts_records_fields_and_record_updates_natively() {
    if let Some((did, _)) = compare_project(&TempProject::with_files(
        "native",
        "type Point = { x: i32; y: i64; } type Line = { head: Point; tail: Point; tag: u8; }",
        "let shift(move p: Point, by: i32): Point { return Point { y: p.y + 1; x: p.x + by; }; }\
         let main(): Line {\
           let mut a = Point { x: 1; y: 2; };\
           a.x = a.x * 10;\
           a.y += 5;\
           let b = shift(move a, 3);\
           let mut line = Line { tag: 7; tail: b; head: Point { x: 0; y: 0; }; };\
           line.head.y = line.tail.y - 1;\
           let other = Line { tag: 9; ...line };\
           return other;\
         }",
    )) {
        assert_eq!(
            did,
            Did::Returned(
                "Line { head: Point { x: 0, y: 7 }, tail: Point { x: 13, y: 8 }, tag: 9 }".into()
            ),
            "{did:?}"
        );
    }
}

/// The methods of numbers, and through them the
/// prelude's `Wrapping<T>` and `Saturating<T>`, as the interpreter runs
/// them.
#[test]
fn accepts_methods_of_numbers_and_wrapping_and_saturating_natively() {
    returns(
        "let rank(move o: Ordering): i64 { return match (o) { Less => { 1 } Equal => { 2 } Greater => { 3 } }; }\
         let biggest<T: Ord + Copy>(a: T, b: T): T { return match (a.cmp(b)) { Less => { b } Equal => { a } Greater => { a } }; }\
         let some(o: Option<i32>): i64 { return match (o) { Some { value: v } => { i64.from(v) } None => { -1 } }; }\
         let main(): i64 {\
             let a: i32 = 7; let nine: i32 = 9; let seven: i32 = 7; let eight: i32 = 8; let low: u64 = 3;\
             let order = rank(a.cmp(nine)) * 100 + rank(a.cmp(seven)) * 10 + rank(nine.cmp(a)) + rank(low.cmp(low)) * 1000;\
             let same = a.eq(seven) && !a.eq(eight) && a.clone() == 7;\
             let x: u8 = 250;\
             let y: i8 = -100;\
             let wraps = i64.from(x.wrappingAdd(10)) + i64.from(y.wrappingSub(100)) + i64.from(x.wrappingMul(3)) + i64.from(y.wrappingNeg());\
             let sats = i64.from(x.saturatingAdd(10)) + i64.from(x.saturatingSub(251)) + i64.from(y.saturatingSub(100)) + i64.from(y.saturatingMul(-2)) + i64.from(y.saturatingMul(2));\
             let min: i32 = -2147483648; let top: i32 = 2147483647;\
             let checks = some(a.checkedAdd(1)) + some(top.checkedAdd(1)) + some(min.checkedDiv(-1)) + some(a.checkedRem(0)) + some(a.checkedDiv(2)) + some(min.checkedRem(-1)) + some(a.checkedMul(3));\
             let mut w = Wrapping { value: x };\
             w += Wrapping { value: 10u8 };\
             let w2 = w * Wrapping { value: 100u8 } - Wrapping { value: 1u8 };\
             let mut s = Saturating { value: y };\
             s -= Saturating { value: 100i8 };\
             let s2 = s + Saturating { value: 1i8 };\
             let flags = (if (w == Wrapping { value: 4u8 }) { 1i64 } else { 0i64 }) * 10 + (if (w < w2) { 1i64 } else { 0i64 });\
             return ((order * 10 + (if (same) { 1i64 } else { 0i64 })) * 1000000 + wraps * 1000 + sats) * 1000000 + (checks + 100) * 10000 + i64.from(w2.value) * 10 + i64.from(s2.value) * 0 + flags + i64.from(biggest(3, 9));\
         }",
        "21231398127281450",
    );
}

#[test]
fn accepts_a_char_converted_into_an_integer_natively() {
    returns(
        "let main(): u64 { return u64.from('A') + u64.from('é') * 1000 + u64.from('😀') * 1000000; }",
        "128512233065",
    );
}

/// `checkedNeg` is `None` where `-a` doesn't fit (06 §15.09).
#[test]
fn accepts_checked_neg_on_integers() {
    returns(
        "let some32(o: Option<i32>): i64 { return match (o) { Some { value: v } => { i64.from(v) } None => { 1000 } }; }\
         let some8(o: Option<u8>): i64 { return match (o) { Some { value: v } => { i64.from(v) } None => { 1000 } }; }\
         let main(): i64 {\
             let min: i32 = -2147483648; let five: i32 = 5; let zero: u8 = 0; let one: u8 = 1;\
             return some32(min.checkedNeg()) * 1000000000 + (some32(five.checkedNeg()) + 10) * 1000000 + some8(zero.checkedNeg()) * 1000 + some8(one.checkedNeg());\
         }",
        "1000005001000",
    );
}

// A `u128` holds every value up to 2^128 - 1 (06 §15.09.06).
#[test]
fn accepts_the_largest_u128_literal() {
    returns(
        "let main(): u128 { return 340282366920938463463374607431768211455u128; }",
        "340282366920938463463374607431768211455",
    );
}

#[test]
fn accepts_u128_arithmetic_across_2_pow_127() {
    returns(
        "let half(): u128 { return 170141183460469231731687303715884105727u128; }\
         let main(): u128 {\
           let big = half() + half() + 1;\
           let back = big - half();\
           let product = big / 2 * 2;\
           let wrapped = big.wrappingAdd(1);\
           let more = big > half() && product == big - 1 && wrapped == 0 && big % 2 == 1;\
           return if (more) { back } else { 0 };\
         }",
        "170141183460469231731687303715884105728",
    );
}

#[test]
fn rejects_u128_overflow_at_the_real_bound() {
    aborts(
        "let top(): u128 { return 340282366920938463463374607431768211455u128; }\
         let main(): u128 { let near = 170141183460469231731687303715884105727u128 + 1; return near + top(); }",
        "overflow at src/main.sr:1:158",
    );
}

#[test]
fn accepts_literals_typed_by_a_later_use_natively() {
    returns(
        "let total(values: Slice<i64>): i64 {\
           return Slice.fold(values, 0, (sum: i64, x: i64) => { return sum + x; });\
         }\
         let main(): i64 {\
           let v = Option.Some { value: 4000000000; };\
           let wide: Option<i64> = v;\
           let f = () => { return 3000000000; };\
           let called: i64 = f();\
           let mut list: Vec<i64> = Vec.new(); Vec.push(mut list, 1); Vec.push(mut list, 2); Vec.push(mut list, 3);\
           let first = match (wide) { Option.Some { value } => { value } Option.None => { 0 } };\
           return first + called + total(list);\
         }",
        "7000000006",
    );
}

#[test]
fn accepts_a_literal_from_a_spawned_closure_typed_by_its_join_natively() {
    returns(
        "let main(): i64 {\
           let h = Thread.spawn(move () => { return 5000000000; });\
           return JoinHandle.join(move h);\
         }",
        "5000000000",
    );
}

// `()` is the `unit` value in both backends (06 §15.16).
#[test]
fn accepts_a_unit_literal_natively() {
    returns(
        "let check(n: i32): Result<unit, i32> {\
           if (n < 0) { return .Err(n); }\
           let nothing: unit = ();\
           return .Ok(());\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           Vec.push(mut v, -2);\
           let each = Slice.tryForEach(v, (x: i32) => { return check(x); });\
           let first = match (check(5)) { .Ok(done) => { 10 } .Err(bad) => { bad } };\
           return match (each) { .Ok(done) => { first } .Err(bad) => { first + bad } };\
         }",
        "8",
    );
}

// 06 §15.05.01 "Text": a known word, an unknown one, a word that differs
// only in case, and the round trip.
#[test]
fn accepts_a_string_literal_union_from_and_to_text_natively() {
    prints_project(
        "type Keyword = | \"star\" | \"ship\";\n",
        "let describe(word: str): str {\n\
         \x20 return match (Keyword.tryFromText(word)) {\n\
         \x20   .Some(k) => { Keyword.toText(k) }\n\
         \x20   .None => { \"unknown\" }\n\
         \x20 };\n\
         }\n\
         let main(): i32 {\n\
         \x20 print(describe(\"ship\"));\n\
         \x20 print(describe(\"moon\"));\n\
         \x20 print(describe(\"Star\"));\n\
         \x20 print(describe(\"star\"));\n\
         \x20 print(Keyword.toText(\"ship\"));\n\
         \x20 return 0;\n\
         }\n",
        &["ship", "unknown", "unknown", "star", "ship"],
    );
}

// 06 §15.09 "Float to integer": each rounding, natively and interpreted.
#[test]
fn accepts_float_to_integer_rounding_natively() {
    prints(
        include_str!(
            "../../../tests/fixtures/conformance/conversions/valid/float-to-integer-rounding/src/main.sr"
        ),
        &["floor 2 -3 0", "ceil 3 -2 0", "round 3 -3 0", "trunc 2 -2 0"],
    );
}

// The bounds of each integer type, from both float widths: the last value
// in range rounds, and the first past it is `None`.
#[test]
fn accepts_roundings_at_the_bounds_of_each_integer_type_natively() {
    returns(
        "let count(value: Option<i64>): i64 {
  return match (value) {
    .Some(n) => { 1 }
    .None => { 0 }
  };
}

let wide(value: Option<u64>): i64 {
  return match (value) {
    .Some(n) => { 10 }
    .None => { 0 }
  };
}

let main(): i64 {
  let low: f64 = -9223372036854775808.0;
  let high: f64 = 9223372036854775808.0;
  let small: f32 = -0.4;
  let half: f64 = 0.5;
  let below: f64 = 255.5;
  let top: f64 = 18446744073709551615.0;
  let byte = match (u8.tryRound(below)) {
    .Some(n) => { i64.from(n) }
    .None => { -1 }
  };
  let signed = match (i8.tryFloor(-128.9)) {
    .Some(n) => { i64.from(n) }
    .None => { -1000 }
  };
  return count(i64.tryFloor(low)) + count(i64.tryCeil(high)) + count(i64.tryRound(small))
    + wide(u64.tryTrunc(top)) + wide(u64.tryCeil(-0.5)) + i64.round(half) + i64.round(-half)
    + byte * 100 + signed;
}",
        "-1088",
    );
}

#[test]
fn rejects_rounding_infinity_natively() {
    aborts(
        "let main(): u16 {
  let one: f32 = 1.0;
  let zero: f32 = 0.0;
  return u16.ceil(one / zero);
}",
        "panic at src/main.sr:4:10: `u16.ceil`: the float is NaN, infinite or past the range of `u16`",
    );
}

// `f16` is LLVM's `half`: `fptrunc` rounds once, as the interpreter does
// (06 §15.09.06).
#[test]
fn accepts_f16_rounding_natively() {
    returns_project(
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
        "111111111111",
    );
}

// 06 §15.09.05 rule 7: a temporary `String` given to a read `str`
// parameter is lent for the call and destroyed after it, so a loop of
// such calls never holds more than one at once.
#[test]
fn accepts_a_temporary_string_lent_as_str_natively() {
    let project = TempProject::with_source(
        "native",
        "let width(text: str): i32 { return i32.fromLossy(String.len(text)); }\
         let make(n: i32): String { return \"n{n}\"; }\
         let main(): i32 {\
           let mut total = 0;\
           for (let mut i = 0; i < 100; i += 1) {\
             total += width(\"at {i}\");\
             total += width(make(i));\
           }\
           print(\"total {total}\");\
           return total;\
         }",
    );
    if let Some((did, _, printed)) = compare_printing(&project, Some(4)) {
        assert_eq!(did, Did::Returned("780".to_owned()), "{did:?}");
        assert_eq!(printed, ["total 780"], "{printed:?}");
    }
}
