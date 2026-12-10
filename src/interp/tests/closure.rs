use super::*;

#[test]
fn accepts_closures_that_capture_by_copy_borrow_and_move() {
    let got = returns(
        "type Bin = { value: i32; }",
        "let apply<F: Fn(i32) -> i32>(move f: F, x: i32): i32 { return f(x); }\
         let main(): i32 {\
           let k = 10;\
           let add = (x: i32) => { return x + k; };\
           let owned = Bin { value: 7; };\
           let take = move () => { return owned.value; };\
           let mut count = 0;\
           let bump = () => { count += 1; };\
           bump();\
           bump();\
           return apply(move add, 1) + take() + count;\
         }",
    );
    assert_eq!(got, "20", "11 + 7 + 2 {got:?}");
}

#[test]
fn accepts_a_move_capture_or_record_update_that_copies_a_copy_record() {
    let got = returns(
        "type In = { a: i32; } impl Copy for In = {}\
         type P = { x: i32; i: In; } impl Copy for P = {}",
        "let main(): i32 {\
           let p = P { x: 1; i: In { a: 5; }; };\
           let f = move () => { return p.x; };\
           let q = P { x: 2; ...p };\
           return f() + q.i.a + p.i.a + p.x;\
         }",
    );
    assert_eq!(got, "12", "1 + 5 + 5 + 1 {got:?}");
}

#[test]
fn accepts_a_destructor_that_sees_its_value_and_a_move_closure_that_owns_its_capture() {
    let (_, log) = drops(
        "",
        "let main(): i32 {\
           let a = Guard { id: 1; };\
           let keep = move () => { return a.id; };\
           let b = Guard { id: 2; };\
           return keep();\
         }",
    );
    assert_eq!(log, ["Guard { id: 2 }", "Guard { id: 1 }"], "{log:?}");
}

#[test]
fn accepts_a_called_move_closure_that_destroys_its_capture_when_it_goes() {
    let (_, log) = drops(
        "",
        "let make(): i32 { let g = Guard { id: 1; }; let n = 0 |> (move (x: i32) => { return g.id + x; }); let after = Guard { id: 3; }; return n; }\
         let main(): i32 { let n = make(); let after = Guard { id: 2; }; return n; }",
    );
    assert_eq!(
        log,
        ["Guard { id: 1 }", "Guard { id: 3 }", "Guard { id: 2 }"],
        "{log:?}"
    );
}

#[test]
fn accepts_a_loop_condition_whose_temporaries_go_each_time_it_is_tested() {
    let (_, log) = drops(
        "impl Guard = { let below(this, limit: i32): bool; }",
        "impl Guard = { let below(this, limit) { return this.id < limit; } }\
         let main(): i32 {\
           let mut n = 0;\
           while (Guard { id: n; }.below(2)) { n += 1; }\
           return n;\
         }",
    );
    assert_eq!(
        log,
        ["Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }"],
        "{log:?}"
    );
}

#[test]
fn accepts_a_record_update_that_destroys_replaced_fields_in_reverse_base_order() {
    let (_, log) = drops(
        "type Trio = { a: Guard; b: Guard; c: i32; }",
        "let main(): i32 {\
           let base = Trio { a: Guard { id: 1; }; b: Guard { id: 2; }; c: 0; };\
           let next = Trio { b: Guard { id: 3; }; a: Guard { id: 4; }; ...base };\
           return 0;\
         }",
    );
    assert_eq!(
        log,
        [
            "Guard { id: 2 }",
            "Guard { id: 1 }",
            "Guard { id: 3 }",
            "Guard { id: 4 }"
        ],
        "{log:?}"
    );
}

#[test]
fn accepts_a_tuple_typed_lambda_parameter_and_destructuring_an_owned_for_element() {
    let (outcome, log) = drops(
        "",
        "@effects(alloc) let main(): i32 {\
           let first = (move p: (Guard, i32)) => { let (g, k) = p; return g.id * 10 + k; };\
           let mut q: Vec<(Guard, i32)> = Vec.new();\
           Vec.push(mut q, (Guard { id: 1; }, 2)); Vec.push(mut q, (Guard { id: 3; }, 4));\
           let mut total = first((Guard { id: 5; }, 6));\
           for (let p in Vec.drain(mut q)) { let (g, k) = p; total = total * 100 + g.id * 10 + k; }\
           return total;\
         }",
    );
    assert_eq!(outcome, Outcome::Returned("561234".into()), "{outcome:?}");
    assert_eq!(
        log,
        ["Guard { id: 5 }", "Guard { id: 1 }", "Guard { id: 3 }"],
        "{log:?}"
    );
}
