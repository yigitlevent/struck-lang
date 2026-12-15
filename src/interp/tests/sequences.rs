use super::*;

// `for` over a chain binds each element by value, and a tuple pattern in
// the header destructures it (02 §07.04 "Iteration", 03 §09.04).
#[test]
fn accepts_a_for_loop_over_a_chain_with_a_tuple_pattern() {
    let got = returns(
        "",
        "let main(): usize {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 5); Vec.push(mut v, 7);\
           let mut w: Vec<i32> = Vec.new(); Vec.push(mut w, 1); Vec.push(mut w, 2);\
           let mut total: usize = 0;\
           for (let (i, x) in Slice.enumerate(v)) { let add: usize = if (x == 7) { 10 } else { 1 }; total = total + i * 100 + add; }\
           for (let (a, b) in Slice.zipMut(mut w, v)) { a = a + b; }\
           let ok: usize = if (w[0] == 6 && w[1] == 9) { 1 } else { 0 }; return total * 1000 + ok;\
         }",
    );
    assert_eq!(got, "111001", "(0 + 1 + 100 + 10) * 1000 + 1: {got}");
}

// A fused chain runs one element at a time, and a consumer that can stop
// early stops pulling (03 §09.04): a `map` that would divide by zero on an
// element after the found one never runs, in either namespace.
#[test]
fn accepts_a_fused_find_that_never_maps_later_elements() {
    let got = returns(
        "",
        "let make(): Vec<i32> { let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); return v; }\
         let main(): i32 {\
           let v = make();\
           let found = match (Slice.map(v, (x: i32) => { return 10 / (x - 3); }) |> Vec.find((y: i32) => { return y < 0; })) {\
             Some { value: r } => { r } None => { 0 } };\
           let any = make() |> Vec.map((x: i32) => { return 10 / (x - 3); }) |> Vec.any((y: i32) => { return y < 0; });\
           return if (any) { found } else { 0 }; }",
    );
    assert_eq!(
        got, "-5",
        "10 / (1 - 3), and element 3 is never mapped: {got}"
    );
}

// Fused, `filter` and `find` see each element in turn: 0 passes the filter
// and fails `find`, 1 fails the filter, 2 is found, and 3, never reached,
// is destroyed afterwards. Eager order would be 1, then 0 and 3.
#[test]
fn accepts_a_fused_chain_dropping_elements_as_it_reaches_them() {
    let (outcome, log) = drops(
        "",
        "let make(): Vec<Guard> { let mut v: Vec<Guard> = Vec.new();\
           for (let mut k = 0; k < 4; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let main(): i32 {\
           let chain = make() |> Vec.filter((g: Guard) => { return g.id != 1; }) |> Vec.find((g: Guard) => { return g.id == 2; });\
           return match (chain) { Some { value: g } => { g.id } None => { 9 } }; }",
    );
    assert_eq!(outcome, Outcome::Returned("2".into()), "{outcome:?}");
    let expected = [
        "Guard { id: 0 }",
        "Guard { id: 1 }",
        "Guard { id: 3 }",
        "Guard { id: 2 }",
    ];
    assert_eq!(log, expected, "{log:?}");
}

// A fused chain builds no intermediate collection: with room for one
// allocation, the source fits and the chain needs nothing more. Bound to a
// name, the intermediate needs a second.
#[test]
fn accepts_a_fused_chain_without_allocating() {
    let source = |body: &str| {
        format!(
            "let main(): i32 {{ let mut v: Vec<i32> = Vec.new();\
               Vec.push(mut v, 2); Vec.push(mut v, 3); {body} }}"
        )
    };
    let fused = run_with_budget(
        "",
        &source("return Slice.map(v, (x: i32) => { return x * 10; }) |> Vec.filter((y: i32) => { return y > 20; }) |> Vec.sum();"),
        1,
    );
    assert_eq!(
        fused.outcome,
        Outcome::Returned("30".into()),
        "{:?}",
        fused.outcome
    );
    let bound = |budget| {
        run_with_budget(
            "",
            &source("let m: Vec<i32> = Slice.map(v, (x: i32) => { return x * 10; }); return m |> Vec.sum(move $);"),
            budget,
        )
        .outcome
    };
    let over = bound(1);
    assert!(
        matches!(over, Outcome::Aborted(Abort::OutOfMemory { .. })),
        "{over:?}"
    );
    assert_eq!(bound(2), Outcome::Returned("50".into()));
}

// A fused owned `zip` pairs as it pulls and ends when the shorter side
// runs out; a `for` that returns early leaves the rest to be destroyed in
// index order.
#[test]
fn accepts_a_fused_zip_and_an_early_return_from_a_fused_for() {
    let (outcome, log) = drops(
        "",
        "let make(low: i32, high: i32): Vec<Guard> { let mut v: Vec<Guard> = Vec.new();\
           for (let mut k = low; k < high; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let main(): i32 {\
           let pairs: i32 = if ((make(0, 4) |> Vec.zip(make(10, 12)) |> Vec.count()) == 2) { 200 } else { 0 };\
           for (let (i, g) in make(20, 24) |> Vec.enumerate()) { if (i == 1) { return g.id + pairs; } }\
           return 9; }",
    );
    assert_eq!(outcome, Outcome::Returned("221".into()), "{outcome:?}");
    let expected = [
        // `zip` and `count`, one element at a time (a pair destroys its
        // second element first); 2 finds no partner, and 3 is never
        // reached.
        "Guard { id: 10 }",
        "Guard { id: 0 }",
        "Guard { id: 11 }",
        "Guard { id: 1 }",
        "Guard { id: 2 }",
        "Guard { id: 3 }",
        // The loop: 20 at the end of its pass, 21 as it returns, then the rest.
        "Guard { id: 20 }",
        "Guard { id: 21 }",
        "Guard { id: 22 }",
        "Guard { id: 23 }",
    ];
    assert_eq!(log, expected, "{log:?}");
}

// A sequence's stages run when it is consumed, not when
// it is built (03 §09.04). Built eagerly, the map would destroy 0 and 1
// before the marker 99; lazily, 99 goes first.
#[test]
fn accepts_a_sequence_whose_stages_run_at_consumption() {
    let (outcome, log) = drops(
        "",
        "let mark() { let m = Guard { id: 99; }; }\
         let main(): i32 { let mut v: Vec<Guard> = Vec.new();\
           Vec.push(mut v, Guard { id: 0; }); Vec.push(mut v, Guard { id: 1; });\
           let q = Vec.drain(mut v) |> Sequence.map((move g: Guard) => { return g.id + 5; });\
           mark();\
           return q |> Sequence.sum(move $); }",
    );
    assert_eq!(outcome, Outcome::Returned("11".into()), "{outcome:?}");
    let expected = ["Guard { id: 99 }", "Guard { id: 0 }", "Guard { id: 1 }"];
    assert_eq!(log, expected, "{log:?}");
}

// A sequence never consumed runs no stage (the map would divide by zero),
// and destroys the drained elements in index order when it is destroyed.
#[test]
fn accepts_an_unconsumed_drain_destroying_its_elements_in_order() {
    let (outcome, log) = drops(
        "",
        "let main(): i32 { let mut v: Vec<Guard> = Vec.new();\
           for (let mut k = 0; k < 3; k = k + 1) { Vec.push(mut v, Guard { id: k; }); }\
           let q = Vec.drain(mut v) |> Sequence.map((move g: Guard) => { return g.id / 0; });\
           return 7; }",
    );
    assert_eq!(outcome, Outcome::Returned("7".into()), "{outcome:?}");
    let expected = ["Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }"];
    assert_eq!(log, expected, "{log:?}");
}

// Each creator and consumer: the sums are 1+2+3+4 (sequence), the first of
// each chunk 1+3, 10*(2+3+4+5) after `sequenceMut`, the chars of "hé" (2),
// its bytes past 127 (the two of "é"), a `zip` of an `enumerate` (3
// pairs), a `find`, `all`, and a `collect`.
#[test]
fn accepts_the_sequence_operations() {
    let got = returns(
        "",
        "let main(): usize { let mut v: Vec<usize> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); Vec.push(mut v, 4);\
           let a: usize = Slice.sequence(v) |> Sequence.map((x: usize) => { return x; }) |> Sequence.sum();\
           let mut b: usize = 0; for (let c in Slice.chunks(v, 2)) { b = b + c[0]; }\
           for (let x in Slice.sequenceMut(mut v)) { x = x + 1; }\
           for (let c in Slice.chunksMut(mut v, 3)) { c[0] = c[0] * 1; }\
           let m: Vec<usize> = Slice.sequence(v) |> Sequence.map((x: usize) => { return x * 10; }) |> Sequence.collect();\
           let s = String.from(\"hé\");\
           let chars = String.chars(s) |> Sequence.count();\
           let high = String.bytes(s) |> Sequence.filter((byte: u8) => { return byte > 127; }) |> Sequence.count();\
           let pairs = Slice.sequence(v) |> Sequence.enumerate() |> Sequence.zip(String.chars(\"xyz\")) |> Sequence.count();\
           let found: usize = match (Slice.sequence(v) |> Sequence.find((x: usize) => { return x > 3; })) { Some { value: x } => { x } None => { Vec.len(m) } };\
           let all = Slice.sequence(v) |> Sequence.all((x: usize) => { return x > 1; });\
           return a * 100000 + b * 10000 + Slice.sum(m) + chars * 1000 + high * 100\
             + pairs * 10 + (if (all) { found } else { Vec.len(m) }); }",
    );
    // 10*100000 + 4*10000 + 140 + 2*1000 + 2*100 + 3*10 + 4 (all > 1)
    assert_eq!(got, "1042374", "{got}");
}

// A fused chain destroys its steps' functions when it ends: the `move`
// capture 7 goes after the elements.
#[test]
fn accepts_a_fused_chain_destroying_its_step_functions() {
    let (outcome, log) = drops(
        "",
        "let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1);\
           let g = Guard { id: 7; };\
           return v |> Vec.map(move $, move (x: i32) => { return x + g.id; }) |> Vec.sum(); }",
    );
    assert_eq!(outcome, Outcome::Returned("8".into()), "{outcome:?}");
    assert_eq!(log, ["Guard { id: 7 }"], "{log:?}");
}

/// What `main` of the `sequences/valid/<name>` fixture returns.
fn fixture_returns(name: &str) -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/sequences/valid")
        .join(name);
    let types = std::fs::read_to_string(root.join("types/main.srd")).unwrap_or_default();
    let source = std::fs::read_to_string(root.join("src/main.sr")).unwrap();
    returns(&types, &source)
}

// `Sequence.unfold` calls its step until the first `None`, one element
// at a time (02 §07.06.04).
#[test]
fn accepts_an_unfolded_counter() {
    assert_eq!(fixture_returns("unfold-counter"), "12755");
}

#[test]
fn accepts_an_unfolded_walk_over_a_vec() {
    assert_eq!(fixture_returns("unfold-walks-a-vec"), "6458");
}

#[test]
fn accepts_an_unfolded_sequence_that_stops_early() {
    assert_eq!(fixture_returns("unfold-stops-early"), "72");
}

#[test]
fn accepts_an_unfolded_sequence_returned_from_its_function() {
    assert_eq!(fixture_returns("unfold-returned"), "20");
}
