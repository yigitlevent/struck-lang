use super::*;

#[test]
fn rejects_using_a_value_moved_into_a_partial_application() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let weigh(move bin: Bin, extra: i32): i32 { return bin.value + extra; }\
     let main(): i32 {\
         let bin = Bin { value: 1 };\
         let later = weigh(move bin, $);\
         let again = bin.value;\
         return later(2);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_mutating_a_value_a_partial_application_borrows() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let peek(bin: Bin, extra: i32): i32 { return bin.value + extra; }\
     let main(): i32 {\
         let mut bin = Bin { value: 1 };\
         let later = peek(bin, $);\
         bin.value = 2;\
         return later(1);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_calling_a_partial_application_more_than_once() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let peek(bin: Bin, extra: i32): i32 { return bin.value + extra; }\
     let main(): i32 {\
         let bin = Bin { value: 1 };\
         let later = peek(bin, $);\
         return later(1) + later(2);\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_returning_a_partial_application_that_borrows_a_local() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let peek(bin: Bin, extra: i32): i32 { return bin.value + extra; }\
     let main(): i32 {\
         let make = () => {\
             let bin = Bin { value: 1 };\
             return peek(bin, $);\
         };\
         let later = make();\
         return later(1);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_returning_a_bound_partial_application_that_borrows_a_local() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let peek(bin: Bin, extra: i32): i32 { return bin.value + extra; }\
     let main(): i32 {\
         let make = () => {\
             let bin = Bin { value: 1 };\
             let later = peek(bin, $);\
             return later;\
         };\
         let later = make();\
         return later(1);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_mutating_the_receiver_a_method_partial_application_borrows() {
    let diagnostics = check_source(
        "type Point = { value: i32; }\
     impl Point = { let plus(this, extra: i32): i32; }",
        "impl Point = {\
         let plus(this, extra: i32): i32 { return this.value + extra; }\
     }\
     let main(): i32 {\
         let mut point = Point { value: 1 };\
         let later = point.plus($);\
         point.value = 2;\
         return later(1);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_returning_a_method_partial_application_that_borrows_a_local() {
    let diagnostics = check_source(
        "type Point = { value: i32; }\
     impl Point = { let plus(this, extra: i32): i32; }",
        "impl Point = {\
         let plus(this, extra: i32): i32 { return this.value + extra; }\
     }\
     let main(): i32 {\
         let make = () => {\
             let point = Point { value: 1 };\
             return point.plus($);\
         };\
         let later = make();\
         return later(1);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}

// 03 §09.04: a stage passes its input as the call
// `f(input, …)` would, so its input is lent like an argument.
#[test]
fn accepts_pipeline_stages_that_carry_references() {
    let diagnostics = checked(
        "let peek(b: Bin): i32 { return b.value; }\
         let add(n: i32, b: Bin): i32 { return n + b.value; }\
         let main(mut p: Bin) {\
             let mut bin = Bin { value: 1; };\
             bin |> touch(mut $);\
             let shared: View<Bin> = bin;\
             let a = shared |> peek;\
             let b = bin |> add(1, $);\
             p |> touch;\
             p |> touch;\
             bin.value = a + b;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_stage_whose_arguments_conflict_like_the_call() {
    let diagnostics = checked(
        "let both(mut a: Bin, b: Bin) { }\
         let main() { let mut bin = Bin { value: 1; }; bin |> both(mut $, bin); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("borrow"),
        "a borrow conflict, as for `both(mut bin, bin)`: {diagnostics:?}"
    );
}

// A partial application that holds an owned argument is called once
// (03 §09.01).

#[test]
fn rejects_a_second_call_of_a_partial_application_that_holds_an_owned_value() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let keep(move bin: Bin, n: i32): i32 { return bin.value + n; }\
         let main(): i32 {\
         let held = keep(Bin { value: 1 }, $);\
         return held(1) + held(2);\
     }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_one_call_of_a_partial_application_that_holds_an_owned_value() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let keep(move bin: Bin, n: i32): i32 { return bin.value + n; }\
         let main(): i32 {\
         let held = keep(Bin { value: 1 }, $);\
         return held(1);\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_two_calls_of_a_partial_application_that_holds_copies_and_references() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let read(bin: Bin, base: i32, n: i32): i32 { return bin.value + base + n; }\
         let main(): i32 {\
         let bin = Bin { value: 1 };\
         let held = read(bin, 10, $);\
         return held(1) + held(2);\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
