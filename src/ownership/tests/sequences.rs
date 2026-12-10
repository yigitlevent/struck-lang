use super::*;

// A sequence borrows its source for its whole lifetime
// (02 §07.06), through every stage built on it, so the source can't change
// while the sequence exists; consumed, the borrow ends.
#[test]
fn rejects_changing_the_source_while_a_sequence_exists() {
    for source in [
        "@effects(alloc) let f(mut v: Vec<i32>): usize { let q = Slice.sequence(v); Vec.push(v, 1); return Sequence.count(move q); }",
        "@effects(alloc) let f(mut v: Vec<i32>): usize { let q = Slice.sequence(v) |> Sequence.map((x: i32) => { let y: i32 = x; return y; }); \
         Vec.push(v, 1); return Sequence.count(move q); }",
        "@effects(alloc) let f(mut v: Vec<i32>): usize { let q = Vec.drain(v); Vec.push(v, 1); return Sequence.count(move q); }",
        "@effects(alloc) let f(mut s: String): usize { let q = String.chars(s); String.push(s, \"x\"); return Sequence.count(move q); }",
        "let f(mut t: Table<Player>): usize { let q = Table.rows(t); t.health[0] = 1.0; return Sequence.count(move q); }",
    ] {
        let diagnostics = check_source(TABLES, source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source}: {diagnostics:?}");
    }
}

// A sequence is consumed once: a second use is a use after move.
#[test]
fn rejects_a_sequence_used_after_it_is_consumed() {
    let source = "let f(v: Vec<i32>): usize { let q = Slice.sequence(v); let a = Sequence.count(move q); return a + Sequence.count(move q); }";
    let diagnostics = check_source("", source);
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_sequences_consumed_by_for_loops_and_consumers() {
    let source = "@effects(alloc) let f(mut v: Vec<i32>, s: String, mut t: Table<Player>): i32 {\
           let mut total = 0;\
           for (let x in Slice.sequence(v) |> Sequence.filter((x: i32) => { return x > 0; })) { total = total + x; }\
           for (let x in Slice.sequenceMut(v)) { x = x + 1; }\
           for (let c in Slice.chunks(v, 2)) { total = total + c[0]; }\
           for (let c in Slice.chunksMut(v, 2)) { c[0] = 0; }\
           let n = String.bytes(s) |> Sequence.count();\
           let found = String.chars(s) |> Sequence.any((c: char) => { return c == 'a'; });\
           for (let r in Table.rowsMut(t)) { r.health = 1.0; }\
           let h = Table.rows(t) |> Sequence.fold(0.0, (acc: f32, r: Row<Player>) => { return acc + r.health; });\
           let pairs = Vec.drain(v) |> Sequence.enumerate() |> Sequence.zip(String.bytes(s)) |> Sequence.count();\
           Vec.push(v, 1);\
           let all: Vec<i32> = Slice.sequence(v) |> Sequence.map((x: i32) => { return x * 2; }) |> Sequence.collect();\
           return total + (found ? 1 : 0) + Slice.sum(all); }";
    let diagnostics = check_source(TABLES, source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A step keeps its function until the sequence is consumed, so what the
// function borrows stays borrowed for as long as the sequence lives.
#[test]
fn rejects_changing_what_a_sequence_step_captures() {
    for source in [
        "@effects(alloc) let f(v: Vec<i32>): usize { let mut w: Vec<i32> = Vec.new(); \
         let q = Slice.sequence(v) |> Sequence.filter((x: i32) => { return Vec.len(w) > 0; }); \
         Vec.push(mut w, 2); return Sequence.count(move q); }",
        "@effects(alloc) let f(v: Vec<i32>): usize { let mut w: Vec<i32> = Vec.new(); \
         let keep = (x) => { return Vec.len(w) > 0; }; let q = Sequence.filter(Slice.sequence(v), move keep); \
         Vec.push(mut w, 2); return Sequence.count(move q); }",
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source}: {diagnostics:?}");
    }
}

// A named sequence passed to a step passes its
// borrow on; a `for` loop consumes a sequence and keeps its source
// borrowed for the whole loop; a returned sequence's step function can't
// borrow a local.
#[test]
fn rejects_sequence_borrows_lost_through_names_loops_and_returns() {
    for (source, code) in [
        ("@effects(alloc) let f(mut v: Vec<i32>): usize { let q = Slice.sequence(v); let r = q |> Sequence.enumerate(); \
          Vec.push(v, 1); return Sequence.count(move r); }", "O0004"),
        ("@effects(alloc) let f(mut v: Vec<i32>): usize { let q = Slice.sequence(v); let r = Sequence.map(move q, (x: i32) => { let y: i32 = x; return y; }); \
          Vec.push(v, 1); return Sequence.count(move r); }", "O0004"),
        ("@effects(alloc) let f(mut v: Vec<i32>): usize { let a = Slice.sequence(v); let b = String.chars(\"ab\"); let r = Sequence.zip(move a, move b); \
          Vec.push(v, 1); return Sequence.count(move r); }", "O0004"),
        ("let f(v: Vec<i32>): usize { let q = Slice.sequence(v); for (let x in q) { } return Sequence.count(move q); }", "O0001"),
        ("let f(v: Vec<i32>) { let q = Slice.sequence(v); for (let k in 0..2) { for (let x in q) { } } }", "O0001"),
        ("@effects(alloc) let f(mut v: Vec<i32>) { for (let x in Slice.sequence(v)) { Vec.push(v, 1); } }", "O0004"),
        ("@effects(alloc) let f(mut v: Vec<i32>) { let q = Slice.sequence(v); for (let x in q) { Vec.push(v, 1); } }", "O0004"),
        ("@effects(alloc) let f(mut v: Vec<i32>) { for (let x in Vec.drain(v)) { Vec.push(v, x); } }", "O0004"),
        ("@effects(alloc) let g(v: Vec<i32>): Sequence<usize> { let w: Vec<i32> = Vec.new(); \
          return Slice.sequence(v) |> Sequence.map((x: i32) => { return Vec.len(w); }); }", "O0005"),
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(count_code(&diagnostics, code), 1, "{source}: {diagnostics:?}");
    }
}

#[test]
fn accepts_a_for_loop_over_a_sequence_then_changing_its_source() {
    let source = "@effects(alloc) let f(mut v: Vec<i32>): i32 { let mut t = 0;\
           let q = Slice.sequence(v); for (let x in q) { t = t + x; } Vec.push(v, 1);\
           for (let x in Vec.drain(v)) { t = t + x; } Vec.push(v, 2); return t; }\
         let g(v: Vec<i32>): Sequence<i32> { return Slice.sequence(v) |> Sequence.map((x: i32) => { let y: i32 = x; return y; }); }";
    let diagnostics = check_source("", source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
