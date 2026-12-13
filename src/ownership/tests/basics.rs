use super::*;

// Builtin trait methods and conversions by name pass
// the ownership checker; a borrowed argument ends with the call.
#[test]
fn accepts_builtin_methods_and_conversions_by_name() {
    let diagnostics = check_source(
        "",
        "let main(a: i32, n: i32): i64 {\
            let mut total = a.add(n);\
            total.addAssign(1);\
            let o = a.cmp(n);\
            let same = n.eq(total);\
            let wide = i64.from(total.clone());\
            return wide;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Wrapping<T>` of a copy type is copied, so a value
// is used again after an operator.
#[test]
fn accepts_wrapping_values_used_twice() {
    let diagnostics = check_source(
        "",
        "let main(a: u8): u8 {\
            let w = Wrapping { value: a; };\
            let sum = w + w;\
            let again = w * sum;\
            return again.value.wrappingAdd(w.value);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_calls_of_an_effectful_function_without_stating_effects() {
    let diagnostics = check_source(
        "",
        &format!(
            "{PUTS}\
         let log(n: i32) {{ unsafe {{ puts(n); }} }}\
         let twice(n: i32) {{ log(n); log(n); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `-x` and `!x` are values made for the read: lent for the call
// (02 §06.01.06 "Lending at a call").
#[test]
fn accepts_a_negation_lent_to_a_read_parameter() {
    let diagnostics = check_source(
        "",
        "let main(x: i32, flag: bool): i32 {\
            let line = \"{-x} {!flag} {!x}\";\
            print(line);\
            return 0;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
