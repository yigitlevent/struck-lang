use super::*;

#[test]
fn accepts_an_overflow_as_an_abort_with_its_report() {
    let (abort, report) = aborts(
        "",
        "let main(): i32 { let big = 2147483647; return big + 1; }",
    );
    assert!(matches!(abort, Abort::Overflow { .. }), "{abort:?}");
    assert_eq!(report, "overflow at src/main.sr:1:48", "{report:?}");
}

#[test]
fn accepts_a_negation_or_unsigned_subtraction_that_overflows_as_an_abort() {
    let (abort, _) = aborts("", "let main(): i8 { let low = -128i8; return -low; }");
    assert!(matches!(abort, Abort::Overflow { .. }), "{abort:?}");
    let (abort, _) = aborts("", "let main(): u8 { let zero = 0u8; return zero - 1u8; }");
    assert!(matches!(abort, Abort::Overflow { .. }), "{abort:?}");
}

#[test]
fn accepts_division_or_remainder_by_zero_as_an_abort() {
    let (abort, report) = aborts("", "let main(): i32 { let zero = 0; return 7 / zero; }");
    assert!(matches!(abort, Abort::DivisionByZero { .. }), "{abort:?}");
    assert_eq!(report, "division by zero at src/main.sr:1:40", "{report:?}");
    let (abort, _) = aborts("", "let main(): i32 { let zero = 0; return 7 % zero; }");
    assert!(matches!(abort, Abort::DivisionByZero { .. }), "{abort:?}");
}

// Out of memory aborts like a panic (03 §09.05); freeing a box gives its
// allocation back, and an arena gives back all of its own when destroyed.
#[test]
fn accepts_an_allocation_past_the_budget_as_an_abort() {
    let over = run_with_budget(
        "",
        "@effects(alloc) let main(): i32 { let a = Box.new(1); let b = Box.new(2); return a + b; }",
        1,
    );
    assert!(
        matches!(over.outcome, Outcome::Aborted(Abort::OutOfMemory { .. })),
        "{over:?}"
    );
    assert_eq!(
        over.report.as_deref(),
        Some("out of memory at src/main.sr:1:63"),
        "{over:?}"
    );
    let reused = run_with_budget(
        "",
        "@effects(alloc) let one(): i32 { let a = Box.new(1); return a; }\
         @effects(alloc) let main(): i32 {\
           let first = one();\
           if (true) { let arena = Arena.new(); let x = Box.newIn(2, arena); let y = Box.newIn(3, arena); }\
           let last = Box.new(4);\
           return first + last;\
         }",
        2,
    );
    assert_eq!(reused.outcome, Outcome::Returned("5".into()), "{reused:?}");
}

// A buffer is one allocation: past the budget `push` aborts and `tryPush`
// gives the element back (02 §06.03); an arena frees its collections' buffers.
#[test]
fn accepts_vec_try_push_past_the_budget_returning_the_element() {
    let source = "type P = { x: i32; }";
    let given_back = run_with_budget(
        source,
        "@effects(alloc) let main(): i32 { let mut v: Vec<P> = Vec.new();\
           let r = Vec.tryPush(mut v, P { x: 7; });\
           return match (r) { Result.Ok ok => { 0 } Result.Err err => { err.error.value.x } }; }",
        0,
    );
    assert_eq!(
        given_back.outcome,
        Outcome::Returned("7".into()),
        "{given_back:?}"
    );
    let aborted = run_with_budget(
        source,
        "@effects(alloc) let main() { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); }",
        0,
    );
    assert!(
        matches!(aborted.outcome, Outcome::Aborted(Abort::OutOfMemory { .. })),
        "{aborted:?}"
    );
    // One buffer each, freed with its owner: two in turn fit a budget of 1.
    let reused = run_with_budget(
        source,
        "@effects(alloc) let fill(): usize { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2); return Vec.len(v); }\
         @effects(alloc) let main(): usize { let a = fill(); let b = fill(); \
           let arena = Arena.new(); let mut s = String.newIn(arena); String.push(mut s, \"x\"); return a + b + String.len(s); }",
        1,
    );
    assert_eq!(reused.outcome, Outcome::Returned("5".into()), "{reused:?}");
}

#[test]
fn accepts_a_loop_over_a_range_of_indexes() {
    let got = returns(
        "",
        "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.withCapacity(3);\
           Vec.push(mut v, 5); Vec.push(mut v, 6); Vec.push(mut v, 7);\
           let mut sum = 0; for (let i in 1..Vec.len(v)) { sum = sum + v[i]; }\
           for (let i in 2..2) { sum = 100; }\
           return sum; }",
    );
    assert_eq!(got, "13", "{got}");
}

#[test]
fn accepts_a_retired_slot_when_its_generation_would_overflow() {
    let mut handles = Handles::default();
    let (slot, first) = handles.insert(0);
    handles.slots[slot].0 = u32::MAX;
    let worn = handles.slots[slot].0;
    assert_eq!(
        handles.remove(slot, worn),
        Some(0),
        "the live handle removes its row"
    );
    assert!(
        handles.free.is_empty(),
        "a slot at the last generation is retired"
    );
    let (next, _) = handles.insert(0);
    assert_ne!(next, slot, "a retired slot is never reused");
    assert_eq!(
        handles.find(slot, first),
        None,
        "the old handle stays stale"
    );
}

// Past the budget, a `try` form gives the row (or rows) back and leaves
// the table unchanged; the plain form aborts.
#[test]
fn accepts_table_try_forms_past_the_budget_giving_the_rows_back() {
    let given_back = run_with_budget(
        TABLES,
        &format!(
            "{TABLE_IDS}\
             @effects(alloc) let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let a = match (Table.tryPush(mut t, make(1))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let b = match (Table.tryPushHandle(mut t, make(2))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let c = match (Table.tryInsert(mut t, 0, make(3))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let d = match (Table.tryReserve(mut t, 1)) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ 4 }} }};\
               let list: Vec<Player> = Vec.new();\
               let e = match (Table.tryExtendRows(mut t, move list)) {{ Result.Ok ok => {{ 5 }} Result.Err err => {{ 0 }} }};\
               let n: usize = Table.len(t);\
               return n == 0 ? a * 10000 + b * 1000 + c * 100 + d * 10 + e : 0;\
             }}"
        ),
        0,
    );
    assert_eq!(
        given_back.outcome,
        Outcome::Returned("12345".into()),
        "{given_back:?}"
    );
    let aborted = run_with_budget(
        TABLES,
        &format!("{TABLE_IDS} @effects(alloc) let main() {{ let mut t: Table<Player> = Table.new(); Table.insert(mut t, 0, make(1)); }}"),
        0,
    );
    assert!(
        matches!(aborted.outcome, Outcome::Aborted(Abort::OutOfMemory { .. })),
        "{aborted:?}"
    );
}

/// Runs `main` within `limits`.
fn run_limited(source: &str, limits: Limits) -> Run {
    run_project_with(&TempProject::with_files("interp", "", source), limits)
}

#[test]
fn rejects_a_loop_past_the_step_limit() {
    let run = run_limited(
        "let main(): i32 { while (true) {} return 0; }",
        Limits {
            steps: Some(1_000),
            ..Limits::default()
        },
    );
    assert_eq!(run.outcome, Outcome::Limit(Limit::Steps), "{run:?}");
}

#[test]
fn rejects_a_recursion_past_the_depth_limit() {
    let run = run_limited(
        "let down(n: i32): i32 { return down(n); }\nlet main(): i32 { return down(1); }",
        Limits {
            depth: Some(64),
            ..Limits::default()
        },
    );
    assert_eq!(run.outcome, Outcome::Limit(Limit::Depth), "{run:?}");
}

#[test]
fn accepts_a_run_with_no_limits_as_before() {
    let source =
        "let count(n: i32): i32 { let mut i = 0; while (i < n) { i = i + 1; } return i; }\n\
                  let main(): i32 { return count(5000); }";
    let run = run_limited(source, Limits::default());
    assert_eq!(run.outcome, Outcome::Returned("5000".into()), "{run:?}");
    let within = run_limited(
        source,
        Limits {
            steps: Some(100_000),
            depth: Some(8),
            ..Limits::default()
        },
    );
    assert_eq!(
        within.outcome,
        Outcome::Returned("5000".into()),
        "{within:?}"
    );
}
