use super::*;

#[test]
fn rejects_a_result_that_may_view_two_arguments_keeps_both_borrowed() {
    for written in ["a", "b"] {
        let diagnostics = check_source(
            PICK_TYPES,
            &format!(
            "{PICK_SOURCE} let main() {{ let mut a = P {{ x: 1; }}; let mut b = P {{ x: 2; }}; \
                 let r = pick(a, b, true); {written}.x = 3; read(r); }}"
        ),
        );
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            1,
            "{written}: {diagnostics:?}"
        );
    }
}

// 02 §06.01 reborrowing: a `&mut` reference passed to a call whose result
// borrows from it stays borrowed while the result lives.
#[test]
fn rejects_using_a_mutable_reference_while_a_call_result_reborrows_it() {
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main(mut p: Bin) { let q = pass(p); touch(p); touch(q); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main(mut p: Bin) { let q = pass(p); touch(q); touch(p); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `try` takes its operand by value: a `Result` that isn't `Copy` moves.
#[test]
fn rejects_using_a_result_after_try_moved_it() {
    let project = temp_project(
        "",
        "let parse(n: i32): Result<i32, String> { return Result.Ok { value: n; }; }\
         let twice(n: i32): Result<i32, String> {\
            let r = parse(n);\
            let a = try r;\
            let b = try r;\
            return Result.Ok { value: a + b; };\
         }",
    );
    let codes: Vec<String> = project
        .diagnostics()
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert_eq!(codes, ["O0001"]);
}

// `try` may return early, but the code after it is still
// reachable and checked.
#[test]
fn rejects_a_use_after_move_following_try() {
    let project = temp_project(
        "type Bin = { value: i32; }",
        "let parse(n: i32): Result<i32, str> { return Result.Ok { value: n; }; }\
         let keep(move bin: Bin): i32 { return bin.value; }\
         let run(move bin: Bin): Result<i32, str> {\
            let a = try parse(bin.value);\
            let b = keep(move bin);\
            return Result.Ok { value: keep(move bin) + a + b; };\
         }",
    );
    let codes: Vec<String> = project
        .diagnostics()
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert_eq!(codes, ["O0001"]);
}

#[test]
fn accepts_an_undeclared_panic() {
    let diagnostics = check_source(
        "",
        "@effects(panic) let fail(n: i32) { }\
         let caller(n: i32) { fail(n); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_mutating_a_value_while_a_stage_result_borrows_it() {
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main(mut p: Bin) { let q = p |> pass; touch(p); touch(q); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main() { let mut bin = Bin { value: 1; }; let q = bin |> pass(mut $); bin.value = 2; touch(q); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main(mut p: Bin) { let q = p |> pass; touch(q); touch(p); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A result that holds an arena `Vec` or `String` keeps the arena's borrow.
#[test]
fn rejects_an_arena_collection_escaping_inside_a_result() {
    let diagnostics = check_source(
        "",
        "@effects(alloc) let f(): Result<String<Arena>, Vec<u8, Arena>> { \
         let a = Arena.new(); let v: Vec<u8, Arena> = Vec.newIn(a); \
         return String.fromUtf8(move v); }",
    );
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}

// A box matched out of `Box.tryNewIn`'s `Result` keeps the arena's borrow.
#[test]
fn rejects_a_box_matched_out_of_try_new_in_outliving_its_arena() {
    for (source, code) in [
        (
            "@effects(alloc) let f(): Box<i32, Arena> { let arena = Arena.new(); \
             return match (Box.tryNewIn(1, arena)) { Ok { value: b } => { b } Err { error: e } => { panic(\"no\") } }; }",
            "O0005",
        ),
        (
            "let consume(move a: Arena) { } \
             @effects(alloc) let f(): i32 { let arena = Arena.new(); let r = Box.tryNewIn(1, arena); \
             return match (r) { Ok { value: b } => { consume(move arena); b } Err { error: e } => { 0 } }; }",
            "O0004",
        ),
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(count_code(&diagnostics, code), 1, "{source} {diagnostics:?}");
    }
}
