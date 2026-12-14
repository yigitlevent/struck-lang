use super::*;

#[test]
fn accepts_option_and_result_through_the_prelude() {
    let got = returns(
        "",
        "let half(n: i32): Result<i32, i32> {\
           return if (n % 2 == 0) { Result.Ok { value: n / 2; } } else { Result.Err { error: n; } };\
         }\
         let twice(n: i32): Result<i32, i32> { let h = half(n) |> try; return half(h); }\
         let main(): i32 {\
           let some = Option.Some { value: 4; };\
           let none: Option<i32> = Option.None;\
           let a = some |> Option.unwrapOr(0);\
           let b = Option.unwrapOr(none, 100);\
           let c = twice(8) |> Result.unwrapOr(0);\
           let d = twice(6) |> Result.unwrapOr(-1);\
           return a + b + c + d;\
         }",
    );
    assert_eq!(got, "105", "4 + 100 + 2 - 1 {got:?}");
}

#[test]
fn accepts_an_explicit_panic_as_an_abort_with_its_message() {
    let (abort, report) = aborts(
        "",
        "let pick(n: i32): i32 { return if (n == 0) { panic(\"no zero\") } else { n }; }\n\
         let main(): i32 { return pick(1) + pick(0); }",
    );
    assert!(
        matches!(&abort, Abort::Panic { message, .. } if message == "no zero"),
        "{abort:?}"
    );
    assert_eq!(report, "panic at src/main.sr:1:46: no zero", "{report:?}");
}

#[test]
fn accepts_an_abort_that_ends_the_program_from_a_nested_call() {
    let (abort, _) = aborts(
        "",
        "let inner(): i32 { panic(\"deep\"); }\
         let outer(): i32 { let value = inner(); return value + 1; }\
         let main(): i32 { let mut total = 0; while (true) { total += outer(); } return total; }",
    );
    assert!(matches!(abort, Abort::Panic { .. }), "{abort:?}");
}

#[test]
fn accepts_a_try_early_return_that_destroys_only_what_was_initialized() {
    let (_, log) = drops(
        "",
        "let check(ok: bool): Result<i32, i32> { return if (ok) { Result.Ok { value: 1; } } else { Result.Err { error: 0; } }; }\
         let work(ok: bool): Result<i32, i32> {\
           let first = Guard { id: 1; };\
           let n = check(ok) |> try;\
           let second = Guard { id: 2; };\
           return Result.Ok { value: n; };\
         }\
         let main(): i32 { let failed = work(false); let passed = work(true); return 0; }",
    );
    assert_eq!(
        log,
        ["Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 1 }"],
        "{log:?}"
    );
}

#[test]
fn accepts_a_try_inside_a_record_that_destroys_the_fields_already_built() {
    let (_, log) = drops(
        "type Pair = { a: Guard; b: Guard; }",
        "let fail(): Result<Guard, i32> { return Result.Err { error: 0; }; }\
         let build(): Result<Pair, i32> {\
           return Result.Ok { value: Pair { a: Guard { id: 1; }; b: fail() |> try; }; };\
         }\
         let main(): i32 { let built = build(); return 0; }",
    );
    assert_eq!(log, ["Guard { id: 1 }"], "{log:?}");
}

#[test]
fn accepts_a_global_with_a_destructor_that_is_never_destroyed() {
    let (outcome, log) = drops(
        "impl Guard = { let look(this): i32; }",
        "impl Guard = { let look(this) { return this.id; } }\
         let KEEPER = Guard { id: 9; };\
         let main(): i32 { return KEEPER.look() + KEEPER.id; }",
    );
    assert_eq!(outcome, Outcome::Returned("18".into()), "{outcome:?}");
    assert!(log.is_empty(), "{log:?}");
}

#[test]
fn accepts_a_try_after_a_consuming_receiver_or_piped_value_that_destroys_it() {
    let (_, log) = drops(
        "impl Guard = { let consume(move this: Self, n: i32): i32; }",
        "impl Guard = { let consume(this, n) { return this.id + n; } }\
         let fail(): Result<i32, i32> { return Result.Err { error: 0; }; }\
         let pass(move guard: Guard, n: i32): i32 { return n; }\
         let viaReceiver(): Result<i32, i32> { let g = Guard { id: 1; }; return Result.Ok { value: g.consume(fail() |> try); }; }\
         let viaPipe(): Result<i32, i32> { let g = Guard { id: 2; }; return Result.Ok { value: g |> pass(move $, fail() |> try); }; }\
         let main(): i32 { let a = viaReceiver(); let b = viaPipe(); return 0; }",
    );
    assert_eq!(log, ["Guard { id: 1 }", "Guard { id: 2 }"], "{log:?}");
}

// `Box.tryNew` and `Box.tryNewIn` give the value back in `AllocError`
// instead of aborting (02 §06.03).
#[test]
fn accepts_a_failed_try_allocation_returning_the_value() {
    let run = run_with_budget(
        "type Bin = { value: i32; }",
        "let main(): i32 {\
           let held = Box.new(1);\
           let arena = Arena.new();\
           let a = match (Box.tryNew(Bin { value: 7; })) { Ok ok => { 0 } Err err => { err.error.value.value } };\
           let b = match (Box.tryNewIn(Bin { value: 8; }, arena)) { Ok ok => { 0 } Err err => { err.error.value.value } };\
           return a * 10 + b;\
         }",
        1,
    );
    assert_eq!(run.outcome, Outcome::Returned("78".into()), "{run:?}");
}

// A union's numeric codes round-trip through
// `toRepr` and `tryFromRepr`; an unknown code gives `None`.
#[test]
fn accepts_to_repr_and_try_from_repr_round_trips() {
    let got = returns(
        "@repr(u16) type Status = | Ok = 200 | Created | NotFound = 404 | 500;",
        "let code(n: u16): u16 { return match (Status.tryFromRepr(n)) { Some { value: s } => { Status.toRepr(s) } None => { 0 } }; }\
         let main(): u16 { return code(201) + code(500) + code(404) * 0 + code(7); }",
    );
    assert_eq!(got, "701", "201 + 500 + 0 + 0: {got}");
    let literal = returns(
        "type Code = | 1 | 2 | A;",
        "let main(): i32 { return match (Code.tryFromRepr(2)) { Some { value: c } => { Code.toRepr(c) * 10 + Code.toRepr(Code.A) } None => { 0 } }; }",
    );
    assert_eq!(literal, "23", "2 * 10 + 3: {literal}");
}
