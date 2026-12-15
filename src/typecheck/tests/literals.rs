use super::*;

#[test]
fn accepts_validating_numeric_constraints_after_parameter_inference() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let negate(value) { return -value; }\
         let main() { return negate(true); }",
    );
    let checked = project.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.rule == "type.numeric_required"));
}

#[test]
fn rejects_compound_assignment_on_non_numeric_types() {
    let boolean = check_source(
        "",
        "let main(): bool { let mut flag = true; flag += true; return flag; }",
    );
    assert_eq!(codes(&boolean), ["T0019"], "{boolean:?}");

    let record = check_source(
        "type Bin = { value: i32; }",
        "let main(): i32 { let mut a = Bin { value: 1; }; a += Bin { value: 2; }; return a.value; }",
    );
    // A user type needs `impl AddAssign`.
    assert_eq!(codes(&record), ["T0051"], "{record:?}");
}

#[test]
fn accepts_compound_assignment_on_mutable_numeric_places() {
    let diagnostics = check_source(
        // The signature lives in `.srd`, the body in `.sr`.
        "type Counter = { count: i32; } impl Counter = { let bump(mut this): unit; }",
        "let main(): i32 { let mut total = 1; total += 2; total *= 3; return total; }\
         impl Counter = { let bump(mut this) { this.count += 1; } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §06.01.07 rule 2: the right side of a compound assignment reads a
// view as its value, as an operand of the matching operator does.
#[test]
fn accepts_a_view_on_the_right_of_a_compound_assignment() {
    for op in ["+=", "-=", "*=", "/=", "%="] {
        let diagnostics = check_source(
            "",
            &format!(
                "let main(): i32 {{ let mut scores: Vec<i32> = Vec.new(); Vec.push(mut scores, 12); \
                 let mut total = 1; for (let s in scores) {{ total {op} s; }} \
                 let mut fixed: i32 = 1; for (let s in scores) {{ fixed {op} s; }} return total + fixed; }}"
            ),
        );
        assert!(diagnostics.is_empty(), "{op}: {diagnostics:?}");
    }
}

#[test]
fn accepts_naming_the_type_range_in_literal_range_errors() {
    let diagnostics = check_source("", "let main() { let value = 300i8; }");
    assert_eq!(
        diagnostics[0].message,
        "integer literal `300i8` is out of range for `i8` (-128 to 127)"
    );
}

// A record that contains itself by value has no finite size.
#[test]
fn rejects_records_that_contain_themselves() {
    let direct = check_source("type L = { v: i32; next: L; }", "");
    assert_eq!(codes(&direct), ["T0030"], "{direct:?}");

    let indirect = check_source("type A = { b: B; } type B = { a: A; }", "");
    assert_eq!(codes(&indirect), ["T0030", "T0030"], "{indirect:?}");
    assert!(
        indirect.iter().all(|d| !d.related.is_empty()),
        "each record in the cycle names the others: {indirect:?}"
    );

    let through_union = check_source("type U = | Leaf | Node { next: U }", "");
    assert_eq!(codes(&through_union), ["T0030"], "{through_union:?}");
}

// An unsuffixed literal takes the expected numeric type
// when its value fits (06 §15.09).
#[test]
fn accepts_unsuffixed_literals_taking_the_expected_type() {
    let diagnostics = check_source(
        "",
        "let take(c: u8): u8 { return c; }\
         let widen(): i64 { return 1; }\
         let main() {\
            let n: u8 = 200;\
            let x: i64 = 1;\
            let f: f64 = 1.5;\
            let negative: i64 = -5;\
            let low: i8 = -128;\
            let byte = take(255);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_literal_that_does_not_fit_the_expected_type() {
    for code in [
        "let main() { let m: u8 = 300; }",
        "let main() { let m: u8 = -1; }",
        "let take(c: u8): u8 { return c; } let main() { let m = take(256); }",
        "let narrow(): i8 { return 128; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0029"], "{code}: {diagnostics:?}");
    }
}

#[test]
fn rejects_an_integer_literal_where_a_float_is_expected() {
    let diagnostics = check_source("", "let main() { let f: f64 = 1; }");
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_operand_taking_the_other_operand_type() {
    let diagnostics = check_source(
        "",
        "let bump(x: u8): u8 { return x + 1; }\
         let below(x: usize): bool { return 0 < x; }\
         let same(x: i64): bool { return x == 3; }\
         let half(x: f64): f64 { return x / 2.0; }\
         let main() { let k: u64 = 2 * 3; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_literal_operand_that_does_not_fit_the_other_operand_type() {
    let diagnostics = check_source("", "let bump(x: u8): u8 { return x + 256; }");
    assert_eq!(codes(&diagnostics), ["T0029"], "{diagnostics:?}");
}

#[test]
fn rejects_a_float_literal_too_large_for_f32() {
    for code in [
        "let main() { let f: f32 = 1e40; }",
        "let main() { let f = 1e40; }",
        "let main() { let f = -1e40f32; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0029"], "{code}: {diagnostics:?}");
    }
    let diagnostics = check_source("", "let main() { let f: f64 = 1e40; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_binding_typed_by_its_first_use() {
    for code in [
        "let count(n: usize) { let mut i = 0; while (i < n) { i = i + 1; } let m: usize = i; }",
        "let count(n: usize) { for (let mut i = 0; i < n; i += 1) { let m: usize = i; } }",
        "let main() { let i = 0; let j = i + 1; let m: u64 = j; }",
        "let main() { let k = 2 * 3; let b: u8 = k; }",
        "let main() { let d = -1; let m: i64 = d; }",
        "let main() { let x = 1.5; let y: f64 = x; }",
        "let main() { let i = 0; let k: i32 = i; }",
        "let main() { let unused = 7; }",
    ] {
        let diagnostics = check_source("", code);
        assert!(diagnostics.is_empty(), "{code}: {diagnostics:?}");
    }
    // The literal itself is recorded with the type its first use gave it.
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let count(n: usize): bool { let i = 0; return i < n; }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let zero = checked
        .expressions
        .iter()
        .find(|expression| {
            expression.range.end_byte - expression.range.start_byte == 1
                && expression.range.start_byte == 36
        })
        .map(|expression| expression.ty.clone());
    assert_eq!(zero, Some(Type::Usize), "{:?}", checked.expressions);
}

#[test]
fn rejects_a_literal_binding_used_as_two_types() {
    for (code, expected) in [
        (
            "let count(n: usize, m: i32) { let i = 0; let a = i < n; let b = i < m; }",
            "T0002",
        ),
        ("let main() { let i = 0; let s: str = i; }", "T0002"),
        ("let main() { let i = 1; let f: f64 = i; }", "T0002"),
        ("let main() { let i = 300; let b: u8 = i; }", "T0029"),
        ("let main() { let i = -1; let m: usize = i; }", "T0029"),
        (
            "let main() { let i = 5; let j = -i; let m: usize = i; }",
            "T0019",
        ),
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), [expected], "{code}: {diagnostics:?}");
    }
}

#[test]
fn rejects_an_integer_literal_sum_where_a_float_is_expected_once() {
    for code in [
        "let main() { let x: f32 = 1 + 2; }",
        "let main() { let x: f32 = 1 + 2.0; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0002"], "{code}: {diagnostics:?}");
    }
}

// Ambiguous and underconstrained expressions are
// reported, once per unknown, and never given a plausible type.
#[test]
fn rejects_an_ambiguous_empty_literal() {
    let diagnostics = check_source(
        INFERENCE,
        &format!("{INFERENCE_BODIES}let main() {{ let v = Maybe.None; }}"),
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Maybe<_>"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_one_unknown_once_across_the_bindings_it_reaches() {
    for code in [
        "let main() { let f = (x) => { return x; }; }",
        "let main() { let f = (x) => { return x; }; let g = (y) => { return f(y); }; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0003"], "{code}: {diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("`x`"),
            "{code}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_unknown_type_arguments_printed_as_underscores() {
    let diagnostics = check_source(
        INFERENCE,
        &format!("{INFERENCE_BODIES}let main(): i32 {{ let v = Maybe.None; return v.value; }}"),
    );
    assert_eq!(codes(&diagnostics), ["T0003", "T0006"], "{diagnostics:?}");
    assert!(
        diagnostics[1].message.contains("Maybe.None<_>"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().all(|d| !d.message.contains('?')),
        "{diagnostics:?}"
    );
}

// A `.srd` declaration is a public signature.
const SIGNATURE_TYPES: &str = "type P = { x: i32; }\
     trait T = { let f(this, k): i32; let g(this): unit; }";

#[test]
fn rejects_an_untyped_parameter_in_a_schema_signature() {
    for (types, code) in [
        (
            "type P = { x: i32; } impl P = { let get(this, k): i32; }",
            "impl P = { let get(this, k) { return k; } }\
             let main(): i32 { let p = P { x: 1; }; return p.get(2); }",
        ),
        (SIGNATURE_TYPES, "let main() { }"),
    ] {
        let diagnostics = check_source(types, code);
        assert_eq!(codes(&diagnostics), ["T0001"], "{diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("parameter `k`"),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_signature_that_leaves_out_unit() {
    for (types, code, code_expected) in [
        (
            "type P = { x: i32; } impl P = { let touch(this); }",
            "impl P = { let touch(this) { } } let main() { }",
            "T0001",
        ),
        ("trait T = { let g(this); }", "let main() { }", "T0001"),
        (
            "",
            "let take<T>(move x: T) { } let main() { take(1); }",
            "T0038",
        ),
        (
            "type Bin = { v: i32; } impl Bin = { let drop(mut this); }",
            "impl Bin = { let drop(mut this) { } } let main() { }",
            "O0009",
        ),
    ] {
        let diagnostics = check_source(types, code);
        assert_eq!(
            codes(&diagnostics),
            [code_expected],
            "{code}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_value_returned_from_a_unit_signature() {
    let diagnostics = check_source(
        "type P = { x: i32; } impl P = { let get(this): unit; }",
        "impl P = { let get(this) { return 1; } }\
         let main() { let p = P { x: 1; }; p.get(); }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

#[test]
fn accepts_signatures_that_write_unit() {
    let diagnostics = check_source(
        "type P = { x: i32; } impl P = { let touch(this): unit; }\
         type Bin = { v: i32; } impl Bin = { let drop(mut this): unit; }\
         trait T = { let g(this): unit; } impl i32 = { when T; }",
        "impl P = { let touch(this) { } }\
         impl Bin = { let drop(mut this) { } }\
         impl i32 = { when T { let g(this) { } } }\
         let take<U>(move x: U): unit { }\
         let main() { let p = P { x: 1; }; let u: unit = p.touch(); let n: i32 = 1; n.g(); take(1); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Numeric conversions are static methods of the number
// types: `from` widens without loss, `fromLossy` converts any number, and
// `tryFrom` returns `Option` of an integer type (06 §15.09).
#[test]
fn accepts_numeric_conversions() {
    let diagnostics = check_source(
        "",
        "let main(x: i32, small: u8, big: i64, wide: f64, n: usize): unit {\
            let a: i64 = i64.from(x);\
            let b: i32 = i32.from(small);\
            let c: f64 = f64.from(x);\
            let d: u64 = u64.from(n);\
            let e: i32 = i32.fromLossy(big);\
            let f: f32 = f32.fromLossy(wide);\
            let g: Option<u8> = u8.tryFrom(300);\
            let h: Option<i32> = i32.tryFrom(wide);\
            let i: u8 = u8.from(200);\
            let j = i16.from(small) + 1i16;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_lossy_or_misused_numeric_conversion() {
    for (code, expected) in [
        ("let r: i32 = i32.from(big);", "T0059"),
        ("let r: u32 = u32.from(x);", "T0059"),
        ("let r: f32 = f32.from(x);", "T0059"),
        ("let r: i32 = i32.from(true);", "T0059"),
        ("let r: Option<f32> = f32.tryFrom(x);", "T0059"),
        ("let r: u8 = u8.tryFrom(300);", "T0002"),
        ("let r: i32 = i32.fromLossy(x, x);", "T0005"),
    ] {
        let diagnostics = check_source(
            "",
            &format!("let main(x: i32, big: i64): unit {{ {code} }}"),
        );
        assert_eq!(codes(&diagnostics), [expected], "{code}: {diagnostics:?}");
    }
    let diagnostics = check_source("", "let main(big: i64): i32 { return i32.from(big); }");
    let repair = &diagnostics[0].repairs[0];
    assert_eq!(repair.edits[0].replacement, "fromLossy", "{diagnostics:?}");
}

// Integers have the named wrapping, saturating and
// checked operations, built in as the prelude's arithmetic traits.
#[test]
fn accepts_named_integer_arithmetic() {
    let diagnostics = check_source(
        "",
        "let main(a: u8, b: u8, i: isize): unit {\
            let w: u8 = a.wrappingAdd(b);\
            let x: u8 = a.wrappingSub(b);\
            let y: u8 = a.wrappingMul(b);\
            let z: u8 = a.wrappingNeg();\
            let s: u8 = a.saturatingAdd(b);\
            let t: isize = i.saturatingSub(i);\
            let u: u8 = a.saturatingMul(b);\
            let c: Option<u8> = a.checkedAdd(b);\
            let d: Option<u8> = a.checkedSub(b);\
            let e: Option<u8> = a.checkedMul(b);\
            let f: Option<u8> = a.checkedDiv(b);\
            let g: Option<u8> = a.checkedRem(b);\
            let n = 5;\
            let m: i32 = n.wrappingAdd(1);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_named_integer_arithmetic_on_a_non_integer() {
    let diagnostics = check_source("", "let main(x: f32): unit { let r = x.wrappingAdd(x); }");
    assert_eq!(codes(&diagnostics), ["T0006"], "{diagnostics:?}");
    let diagnostics = check_source("", "let main(): unit { let r = true.checkedAdd(false); }");
    assert_eq!(codes(&diagnostics), ["T0006"], "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let main(a: u8, b: i32): unit { let r = a.wrappingAdd(b); }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

// `Wrapping<T>` and `Saturating<T>` are prelude types
// whose operators wrap or saturate.
#[test]
fn accepts_wrapping_and_saturating_values() {
    let diagnostics = check_source(
        "",
        "let main(a: u8, b: i64): unit {\
            let w = Wrapping { value: a; };\
            let sum: Wrapping<u8> = w + w;\
            let diff = w - w;\
            let product = w * w;\
            let negated = -w;\
            let mut total = w;\
            total += w;\
            total -= w;\
            total *= w;\
            let same: bool = sum == diff;\
            let less: bool = sum < product;\
            let raw: u8 = total.value;\
            let s = Saturating { value: b; };\
            let capped: Saturating<i64> = s + s - s * s;\
            let mut t = s;\
            t += s;\
            let bigger: bool = t > s;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_wrapping_a_non_integer() {
    let diagnostics = check_source(
        "",
        "let main(x: f32): unit { let w = Wrapping { value: x; }; let r = w + w; }",
    );
    assert_eq!(codes(&diagnostics), ["T0051"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("does not meet the bounds"),
        "{diagnostics:?}"
    );
}

// Every numeric code is known and unique, fits the
// `@repr` integer, and the union gets `toRepr` and `tryFromRepr`.
#[test]
fn rejects_codes_that_clash_with_literal_or_implied_codes() {
    for types in [
        "type S = | A = 1 | 1;",
        "type S = | 1 | A = 1;",
        "type S = | A = 1 | B | C = 2;",
        "type S = | A | B = 0;",
        "type S = | A = 1 | B = 0x1;",
    ] {
        let diagnostics = check_source(types, "let X = 1;");
        let clashes = diagnostics.iter().filter(|d| d.code == "T0032").count();
        assert_eq!(clashes, 1, "{types}: {diagnostics:?}");
    }
    for types in [
        "@repr(u16) type Status = | Ok = 200 | Created | NotFound = 404 | 500;",
        "type S = | A = -1 | B | C;",
        "type S = | 1 | 2 | A;",
    ] {
        let diagnostics = check_source(types, "let X = 1;");
        assert!(diagnostics.is_empty(), "{types}: {diagnostics:?}");
    }
}

// A `char` is a Unicode scalar value: `from` converts it exactly into an
// integer type of at least 32 bits (06 §15.09).
#[test]
fn accepts_a_char_converted_into_a_wide_integer() {
    let diagnostics = check_source(
        "",
        "let main(c: char): unit {\
            let a: u32 = u32.from(c);\
            let b: i32 = i32.from(c);\
            let d: u64 = u64.from(c);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_char_converted_into_a_narrow_integer_or_lossily() {
    for code in [
        "let r: u16 = u16.from(c);",
        "let r: usize = usize.from(c);",
        "let r: u8 = u8.fromLossy(c);",
        "let r: f64 = f64.from(c);",
    ] {
        let diagnostics = check_source("", &format!("let main(c: char): unit {{ {code} }}"));
        assert_eq!(codes(&diagnostics), ["T0059"], "{code}: {diagnostics:?}");
    }
}

// A suffixed literal has its own type: `from` converts it like any value
// of that type (06 §15.09).
#[test]
fn accepts_a_suffixed_literal_converted_from_its_own_type() {
    let codes = check_codes(
        "",
        "let main() { let a: f64 = f64.from(0.1f32); let b = i64.from(5i32); let c: u64 = u64.from(7u8); }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// A literal with a part is a `String` (06 §15.09.05), lent to a read
// `str` parameter for the call like any temporary; a plain literal is a
// `str` and never passes as an owned `String`.
#[test]
fn accepts_an_interpolated_literal_where_a_str_is_read() {
    let diagnostics = check_source(
        "",
        "let make(): String { return String.from(\"made\"); }\
         let main(): i32 { let x = 1; print(\"{x} done\"); print(make()); return 0; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let plain = check_source(
        "",
        "let take(move s: String): unit { } let main(): i32 { take(\"done\"); return 0; }",
    );
    assert!(codes(&plain) == ["T0002"], "{plain:?}");
}

#[test]
fn rejects_checked_neg_on_a_float() {
    let diagnostics = check_source("", "let main(x: f32): unit { let r = x.checkedNeg(); }");
    assert_eq!(codes(&diagnostics), ["T0006"], "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_in_a_variant_fixed_by_a_later_use() {
    let diagnostics = check_source(
        "",
        "let main(): Option<i64> {\
           let v = Option.Some { value: 41; };\
           let y: Option<i64> = v;\
           return y;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_from_a_closure_fixed_by_a_later_call() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let f = () => { return 41; };\
           let y: i64 = f();\
           return y;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_from_a_spawned_closure_fixed_by_its_join() {
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
           let h = Thread.spawn(move () => { return 41; });\
           return JoinHandle.join(move h);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_argument_typed_by_a_closure_parameter() {
    let diagnostics = check_source(
        "",
        "let total(values: Slice<i64>): i64 {\
           return Slice.fold(values, 0, (sum: i64, x: i64) => { return sum + x; });\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_literal_out_of_range_for_its_later_type() {
    let diagnostics = check_source(
        "",
        "let main(): Option<u8> {\
           let v = Option.Some { value: 300; };\
           let y: Option<u8> = v;\
           return y;\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0029"], "{diagnostics:?}");
}

#[test]
fn accepts_a_literal_arm_typed_by_another_arm() {
    let diagnostics = check_source(
        "",
        "let pick(o: Option<i64>): i64 {\
           let got = match (o) { Option.None => { 0 } Option.Some { value } => { value } };\
           return got;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 06 §15.09 "Literal typing", rule 1: a negative literal arm takes its type
// from another arm, as a positive one does.
#[test]
fn accepts_a_negative_literal_arm_after_a_call() {
    let codes = check_codes(
        "",
        "let twice(n: i64): i64 { return n * 2; }
let main(): i64 {
  let flag = true;
  let byte = match (flag) {
    true => { twice(3) }
    false => { -1 }
  };
  let other = match (flag) {
    true => { -2 }
    false => { twice(3) }
  };
  return byte + other;
}",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn accepts_a_literal_expression_lent_to_a_read_of_a_number() {
    // A parameter of an open `T` reads its argument, so it wants `&T`:
    // `-1.0` and `1 + 1` take the number's type, as a bare `1.0` does.
    let codes = check_codes(
        "",
        "let id<T>(x: T): unit { }
let main(): i32 {
  id::<f64>(-1.0);
  id::<f64>(1.0 + 1.0);
  id::<i64>(-1);
  id::<i64>(1 + 1);
  return 0;
}",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_an_integer_where_a_float_is_expected_with_the_conversion() {
    // 02 §07.06.11: the repair writes `from`, or `fromLossy` when some
    // integer of the type is no float of that width.
    let diagnostics = check_source(
        "",
        "let side(area: i32, big: i64): unit { let a: f64 = Math.sqrt(area); let b: f64 = Math.sqrt(big); }",
    );
    let repairs: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "T0002")
        .flat_map(|diagnostic| &diagnostic.repairs)
        .flat_map(|repair| &repair.edits)
        .map(|edit| edit.replacement.as_str())
        .collect();
    assert_eq!(
        repairs,
        ["f64.from(area)", "f64.fromLossy(big)"],
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_an_integer_for_a_float_bound_with_a_hint() {
    let diagnostics = check_source(
        "",
        "let main(): i32 { let n: i32 = 4; let r = Math.sqrt(n); return 0; }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "T0037"
                && diagnostic.message.contains("f64.from(n)")),
        "{diagnostics:?}"
    );
}

// An `if` value whose branches are number literals takes a generic read
// parameter as a lone literal does (06 §15.09), in a call and in a part.
#[test]
fn accepts_literal_if_branches_for_a_generic_read_parameter() {
    let found = check_source(
        "",
        "let main(): i32 {\
           let n = 12;\
           let a = String.of(if (n > 9) { 1 } else if (n > 5) { 2 } else { 0 });\
           let b = \"{if (n > 9) { 1.5 } else { 0.25 }}\";\
           print(a);\
           print(b);\
           return 0;\
         }",
    );
    assert!(found.is_empty(), "{found:?}");
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    // Integer literals must fit their type.
    #[test]
    fn rejects_integer_literals_outside_their_type_range() {
        let literals = [
            "300i8",
            "-129i8",
            "128i8",
            "256u8",
            "0x1FFu8",
            "0b1_0000_0000u8",
            "-1u32",
            "99999999999",
            "2147483648",
            "65536u16",
            "18446744073709551616u64",
            "340282366920938463463374607431768211456u128",
            "9223372036854775808isize",
        ];
        crate::test_support::for_each_fixture(
            &literals,
            |literal| literal.to_string(),
            |literal| {
                let diagnostics =
                    check_source("", &format!("let main() {{ let value = {literal}; }}"));
                assert_eq!(codes(&diagnostics), ["T0029"], "{diagnostics:?}");
            },
        );
    }

    #[test]
    fn accepts_integer_literals_at_their_type_limits() {
        let literals = [
            "127i8",
            "-128i8",
            "255u8",
            "0xFFu8",
            "0b1111_1111u8",
            "0o377u8",
            "-0u32",
            "2147483647",
            "-2147483648",
            "65535u16",
            "-32768i16",
            "4294967295u32",
            "18446744073709551615u64",
            "-9223372036854775808i64",
            "340282366920938463463374607431768211455u128",
            "-170141183460469231731687303715884105728i128",
            "170141183460469231731687303715884105727i128",
            "18446744073709551615usize",
            "-9223372036854775808isize",
        ];
        crate::test_support::for_each_fixture(
            &literals,
            |literal| literal.to_string(),
            |literal| {
                let diagnostics =
                    check_source("", &format!("let main() {{ let value = {literal}; }}"));
                assert!(diagnostics.is_empty(), "{diagnostics:?}");
            },
        );
    }

    #[test]
    fn rejects_the_limits_of_every_integer_type() {
        let types: [(&str, bool, u32); 12] = [
            ("i8", true, 8),
            ("i16", true, 16),
            ("i32", true, 32),
            ("i64", true, 64),
            ("i128", true, 128),
            ("isize", true, 64),
            ("u8", false, 8),
            ("u16", false, 16),
            ("u32", false, 32),
            ("u64", false, 64),
            ("u128", false, 128),
            ("usize", false, 64),
        ];
        let mut cases: Vec<(String, bool)> = Vec::new();
        for (name, signed, bits) in types {
            let max: u128 = if signed {
                (1u128 << (bits - 1)) - 1
            } else if bits == 128 {
                u128::MAX
            } else {
                (1u128 << bits) - 1
            };
            let min_magnitude: u128 = if signed { 1u128 << (bits - 1) } else { 0 };
            let mut accepted = vec![format!("{max}{name}"), format!("-{min_magnitude}{name}")];
            let mut rejected = vec![format!("-{}{name}", min_magnitude + 1)];
            if max < u128::MAX {
                rejected.push(format!("{}{name}", max + 1));
            } else {
                // One past u128::MAX does not fit in 128 bits at all.
                rejected.push(format!("340282366920938463463374607431768211456{name}"));
            }
            accepted.dedup();
            cases.extend(accepted.into_iter().map(|literal| (literal, true)));
            cases.extend(rejected.into_iter().map(|literal| (literal, false)));
        }
        crate::test_support::for_each_fixture(
            &cases,
            |(literal, _)| literal.clone(),
            |(literal, fits)| {
                let diagnostics =
                    check_source("", &format!("let main() {{ let value = {literal}; }}"));
                if *fits {
                    assert!(diagnostics.is_empty(), "{diagnostics:?}");
                } else {
                    assert_eq!(codes(&diagnostics), ["T0029"], "{diagnostics:?}");
                }
            },
        );
    }
}
