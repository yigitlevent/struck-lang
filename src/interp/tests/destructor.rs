use super::*;

#[test]
fn accepts_an_abort_that_runs_no_destructors() {
    let (outcome, log) = drops(
        "",
        "let main(): i32 { let a = Guard { id: 1; }; panic(\"stop\"); }",
    );
    assert!(matches!(outcome, Outcome::Aborted(_)), "{outcome:?}");
    assert!(log.is_empty(), "{log:?}");
}

#[test]
fn accepts_an_assignment_that_destroys_the_old_value_first() {
    let (_, log) = drops(
        "",
        "let main(): i32 { let mut g = Guard { id: 1; }; g = Guard { id: 2; }; return 0; }",
    );
    assert_eq!(log, ["Guard { id: 1 }", "Guard { id: 2 }"], "{log:?}");
}

#[test]
fn accepts_a_temporary_destroyed_at_the_end_of_its_statement() {
    let (_, log) = drops(
        "impl Guard = { let look(this): i32; }",
        "impl Guard = { let look(this) { return this.id; } }\
         let main(): i32 {\
           let a = Guard { id: 1; };\
           let seen = Guard { id: 2; }.look();\
           let c = Guard { id: 3; };\
           return seen;\
         }",
    );
    assert_eq!(
        log,
        ["Guard { id: 2 }", "Guard { id: 3 }", "Guard { id: 1 }"],
        "{log:?}"
    );
}

#[test]
fn accepts_a_record_update_that_destroys_the_replaced_fields_of_its_base() {
    let (_, log) = drops(
        "type Pair = { a: Guard; b: Guard; }",
        "let main(): i32 {\
           let p = Pair { a: Guard { id: 1; }; b: Guard { id: 2; }; };\
           let q = Pair { a: Guard { id: 3; }; ...p };\
           return 0;\
         }",
    );
    assert_eq!(
        log,
        ["Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 3 }"],
        "{log:?}"
    );
}

// A consuming step destroys the elements it drops, in index order (03 §09.04).
#[test]
fn accepts_dropped_elements_destroyed_in_index_order() {
    let (outcome, log) = drops(
        "",
        "@effects(alloc) let make(): Vec<Guard> { let mut v: Vec<Guard> = Vec.new();\
           for (let mut k = 0; k < 4; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         @effects(alloc) let main(): i32 {\
           let kept: Vec<Guard> = Vec.filter(make(), (g: Guard) => { return g.id == 1; });\
           let found = match (Vec.find(make(), (g: Guard) => { return g.id == 2; })) { Some { value: g } => { g.id } None => { 9 } };\
           return found; }",
    );
    assert_eq!(outcome, Outcome::Returned("2".into()), "{outcome:?}");
    let expected = [
        // `filter` drops 0, 2 and 3.
        "Guard { id: 0 }",
        "Guard { id: 2 }",
        "Guard { id: 3 }",
        // `find` drops 0, 1 and 3; the found 2 goes at the end of its arm.
        "Guard { id: 0 }",
        "Guard { id: 1 }",
        "Guard { id: 3 }",
        "Guard { id: 2 }",
        // `kept` at the end of `main`.
        "Guard { id: 1 }",
    ];
    assert_eq!(log, expected, "{log:?}");
}
