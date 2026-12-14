use super::*;

// `Option` and `Result` are in the prelude.
#[test]
fn accepts_prelude_option_and_result() {
    let diagnostics = check_source(
        "",
        "let find(value: i32, wanted: bool): Option<i32> {\
            if (wanted) { return Option.Some { value: value; }; }\
            return Option.None;\
         }\
         let parse(text: i32): Result<i32, bool> {\
            if (text > 0) { return Result.Ok { value: text; }; }\
            return Result.Err { error: false; };\
         }\
         let main(n: i32): i32 {\
            let found = find(n, true);\
            let value = match (parse(n)) { Result.Ok ok => { ok.value } Result.Err e => { 0 } };\
            return match (found) { Option.Some s => { s.value + value } Option.None => { value } };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// The minimum `Option` API, called qualified so it pipes.
#[test]
fn accepts_the_prelude_option_api() {
    let diagnostics = check_source(
        "",
        "let main(n: i32): i32 {\
            let o = Option.Some { value: n; };\
            let some: bool = Option.isSome(o);\
            let none: bool = Option.isNone(o);\
            let doubled: Option<i32> = Option.map(o, (x) => { return x * 2; });\
            let flagged: Option<bool> = Option.andThen(doubled, (x) => { return Option.Some { value: x > 0; }; });\
            let result: Result<bool, str> = Option.okOr(flagged, \"empty\");\
            let piped: i32 = Option.Some { value: n; } |> Option.unwrapOr(0);\
            return piped;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// The minimum `Result` API.
#[test]
fn accepts_the_prelude_result_api() {
    let diagnostics = check_source(
        "",
        "let main(n: i32): i32 {\
            let r: Result<i32, bool> = Result.Ok { value: n; };\
            let ok: bool = Result.isOk(r);\
            let err: bool = Result.isErr(r);\
            let named: Result<i32, str> = Result.mapErr(r, (e) => { return \"bad\"; });\
            let wide: Result<i64, str> = Result.map(named, (x) => { return 1i64; });\
            let chained: Result<bool, str> = Result.andThen(wide, (x) => { return Result.Ok { value: x > 0i64; }; });\
            let value: Option<bool> = Result.ok(chained);\
            let r2: Result<i32, bool> = Result.Err { error: true; };\
            let reason: Option<bool> = Result.err(r2);\
            let r3: Result<i32, bool> = Result.Err { error: true; };\
            return r3 |> Result.unwrapOr(0);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `try` unwraps an `Ok` or `Some` and returns early with
// an `Err` or `None` when the function's error type is the same.
#[test]
fn accepts_try_with_the_functions_error_type() {
    let diagnostics = check_source(
        "",
        "let parse(n: i32): Result<i32, str> { return Result.Ok { value: n; }; }\
         let twice(n: i32): Result<i32, str> {\
            let a = parse(n) |> try;\
            let b: i32 = parse(a) |> try;\
            return Result.Ok { value: a + b; };\
         }\
         let flag(n: i32): Result<bool, str> {\
            return Result.Ok { value: (parse(n) |> try) > 0; };\
         }\
         let widen(n: i32): Result<i32, bool> {\
            let a = Result.mapErr(parse(n), (e) => { return true; }) |> try;\
            return Result.Ok { value: a; };\
         }\
         let next(o: Option<i32>): Option<bool> {\
            let v = o |> try;\
            return Option.Some { value: v > 0; };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `try` needs an `Option` or `Result`, and a function
// returning the same kind with exactly the same error type.
#[test]
fn rejects_try_with_another_error_type_or_kind() {
    let parse = "let parse(n: i32): Result<i32, str> { return Result.Ok { value: n; }; }";
    for (code, expected) in [
        (
            "let g(n: i32): Result<i32, bool> { let a = parse(n) |> try; return Result.Ok { value: a; }; }",
            "T0057",
        ),
        (
            "let g(n: i32): Option<i32> { let a = parse(n) |> try; return Option.Some { value: a; }; }",
            "T0057",
        ),
        (
            "let g(o: Option<i32>): Result<i32, str> { let a = o |> try; return Result.Ok { value: a; }; }",
            "T0057",
        ),
        ("let g(n: i32): i32 { return parse(n) |> try; }", "T0057"),
        (
            "let g(n: i32): Result<i32, str> { let a = n |> try; return Result.Ok { value: a; }; }",
            "T0056",
        ),
    ] {
        let diagnostics = check_source("", &format!("{parse}{code}"));
        assert_eq!(codes(&diagnostics), [expected], "{code}: {diagnostics:?}");
    }
}

// A `Result` can't be dropped silently; `let _ =`
// discards it. An unused `Option` is allowed (03 §09.05 names `Result`).
#[test]
fn rejects_an_unused_result() {
    let parse = "let parse(n: i32): Result<i32, str> { return Result.Ok { value: n; }; }\
                 let find(n: i32): Option<i32> { return Option.None; }";
    let diagnostics = check_source("", &format!("{parse}let main() {{ parse(1); }}"));
    assert_eq!(codes(&diagnostics), ["T0058"], "{diagnostics:?}");
    let repair = &diagnostics[0].repairs[0];
    assert_eq!(
        repair.edits[0].replacement, "let _ = ",
        "{:?}",
        diagnostics[0].repairs
    );
    let diagnostics = check_source(
        "",
        &format!(
            "{parse}let main() {{ let _ = parse(1); find(1); let r = parse(2); Result.isOk(r); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// The API is typed; a wrong default or a `this` call is
// rejected.
#[test]
fn rejects_misuse_of_the_prelude_option_api() {
    let diagnostics = check_source(
        "",
        "let main(o: Option<i32>): i32 { return Option.unwrapOr(o, true); }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

// `panic(message)` returns `never` (03 §09.05), which
// meets any type, so it can be a match arm's value or end a function.
#[test]
fn accepts_panic_as_a_value_of_any_type() {
    let diagnostics = check_source(
        "",
        "let get(o: Option<i32>): i32 {\
            return match (o) { Option.Some s => { s.value } Option.None => { panic(\"none\") } };\
         }\
         let fail(message: str): never { return panic(message); }\
         let first(o: Option<bool>): bool {\
            return match (o) { Option.None => { fail(\"none\") } Option.Some s => { s.value } };\
         }\
         let stop(): i32 { panic(\"stop\"); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Process.exit` returns `never` (02 §07.06.10): it ends a function
// with no `return` after it, as `panic` does.
#[test]
fn accepts_a_function_that_ends_in_process_exit() {
    let diagnostics = check_source(
        "",
        "let stop(code: i32): i32 {\
            if (code == 0) { return 1; }\
            Process.exit(code);\
         }\
         let pick(o: Option<i32>): i32 {\
            return match (o) { Option.Some s => { s.value } Option.None => { Process.exit(3) } };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_panic_with_a_non_string_message() {
    let diagnostics = check_source("", "let f(): i32 { return panic(1); }");
    assert!(
        diagnostics.iter().any(|d| d.code == "T0002"),
        "{diagnostics:?}"
    );
}

// `unwrap` and `expect` on `Option` and `Result`.
#[test]
fn accepts_unwrap_and_expect_typed_as_the_value() {
    let diagnostics = check_source(
        "",
        "let main(n: i32): i32 {\
            let a: i32 = Option.unwrap(Option.Some { value: n; });\
            let b: i32 = Option.Some { value: n; } |> Option.expect(\"no value\");\
            let r: Result<i32, bool> = Result.Ok { value: n; };\
            let c: i32 = Result.unwrap(r);\
            let r2: Result<i32, bool> = Result.Ok { value: n; };\
            let d: i32 = r2 |> Result.expect(\"failed\");\
            return a + b + c + d;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_returning_a_value_from_a_never_function() {
    let diagnostics = check_source(
        "",
        "let bad(): never { return 1; }\
         let empty(): never { return; }",
    );
    let mismatches = diagnostics.iter().filter(|d| d.code == "T0002").count();
    assert_eq!(mismatches, 2, "{diagnostics:?}");
}

// `never` is written only as a result: nothing else can expect it, so a
// value never has to fit it (03 §09.05).
#[test]
fn rejects_never_written_outside_a_result_type() {
    let diagnostics = check_source(
        "type Holder = { value: never; }",
        "let a(): i32 { let x: never = 1; return 1; }\
         let f(x: never): i32 { return 1; }\
         let g(o: Option<never>): i32 { return 1; }\
         let h(r: dyn Fn(i32) -> never): i32 { return 1; }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes.iter().filter(|c| **c == "T0060").count(),
        4,
        "{diagnostics:?}"
    );
}

// `never` fixes no unknown (01 §05: an unknown is never guessed), so a
// `panic` passed for a type parameter needs the argument written.
#[test]
fn rejects_inferring_a_type_argument_from_panic_alone() {
    let guessed = check_source(
        "",
        "let id<T>(move x: T): T { return x; }\
         let a(): i32 { let y = id(panic(\"m\")); return 1; }",
    );
    assert!(guessed.iter().any(|d| d.code == "T0003"), "{guessed:?}");
    let written = check_source(
        "",
        "let id<T>(move x: T): T { return x; }\
         let a(): i32 { return id::<i32>(panic(\"m\")); }",
    );
    assert!(written.is_empty(), "{written:?}");
}

// 03 §09.05 rule 2: a variant's errors are its union's, so `try` passes an
// error built from a variant to a function that returns the union.
#[test]
fn accepts_try_on_an_error_built_from_a_variant() {
    let diagnostics = check_source(
        "type ShelfError = | NoSuchBook | TooLong { pages: i32 }",
        "let f(o: Option<i32>): Result<i32, ShelfError> {\
           let v = Option.okOr(o, ShelfError.NoSuchBook) |> try;\
           let w = Option.okOr(o, ShelfError.TooLong { pages: 3 }) |> try;\
           return Result.Ok { value: v + w };\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
