use super::*;

// A float sum is the balanced tree of 03 §10.02, a step alone
// collects, and a `for` loop and `fold` take a chain's elements.
#[test]
fn accepts_float_sums_folds_and_loops_over_chains_natively() {
    returns(
        "let main(): i64 {\
           let mut v: Vec<f64> = Vec.new();\
           for (let mut k = 0; k < 7; k = k + 1) { Vec.push(mut v, 0.1 * f64.fromLossy(k)); }\
           let s = v |> Slice.sum();\
           let w = v |> Slice.map((x: f64) => { return x * 2.0; });\
           let t = w |> Vec.sum(move $);\
           let mut acc = 0i64;\
           for (let p in v |> Slice.enumerate()) { let (i, x) = p; acc = acc + i64.fromLossy(i) * i64.fromLossy(x * 10.0); }\
           let folded = v |> Slice.fold(0i64, (a: i64, x: f64) => { return a + i64.fromLossy(x * 100.0); });\
           return i64.fromLossy(s * 1000.0) * 1000000 + i64.fromLossy(t * 1000.0) * 1000 + acc + folded;\
         }",
        "2104200301",
    );
}

// The characters and bytes of text, chunks of a slice, and a
// `zip` of two slices.
#[test]
fn accepts_text_sequences_chunks_and_zips_natively() {
    returns(
        "let main(): i32 {\
           let text = \"h\u{e9}llo\u{20ac}x\";\
           let n = String.chars(text) |> Sequence.count();\
           let b = String.bytes(text) |> Sequence.map((x: u8) => { return i32.from(x); }) |> Sequence.sum();\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k = 0; k < 7; k = k + 1) { Vec.push(mut v, k); }\
           let mut chunks = 0;\
           for (let c in Slice.chunks(v, 3)) { chunks = chunks * 10 + i32.fromLossy(Slice.len(c)); }\
           let mut u: Vec<i32> = Vec.new();\
           Vec.push(mut u, 5); Vec.push(mut u, 6);\
           let mut z = 0; for (let p in Slice.zip(v, u)) { let (l, r) = p; z = z + l * r; }\
           return i32.fromLossy(n) * 100000 + b + chunks * 10 + z;\
         }",
        "704759",
    );
}

// Owned elements through a loop over a step alone, a drained
// sequence zipped with another, an owned `zip` and a fused chain into a
// new `Vec`, each destroyed where the interpreter destroys it.
#[test]
fn accepts_owned_elements_through_chains_and_sequences_natively() {
    logs(
        "",
        "let make(n: i32): Vec<Guard> { let mut v: Vec<Guard> = Vec.new(); for (let mut k = 0; k < n; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let pick(move p: (Guard, i32)): i32 { let (g, k) = p; return g.id * k; }\
         let main(): i32 {\
           let mut total = 0;\
           for (let g in Vec.map(make(3), (move g: Guard) => { return Guard { id: g.id + 10; }; })) { total = total * 100 + g.id; }\
           let mut v = make(4);\
           let mut w = make(2);\
           let q = Vec.drain(mut v) |> Sequence.zip(Vec.drain(mut w) |> Sequence.map((move g: Guard) => { return g.id + 50; }));\
           let z = q |> Sequence.map(move $, pick) |> Sequence.sum();\
           total = total + z;\
           let paired: Vec<(Guard, Guard)> = Vec.zip(make(2), make(3));\
           let all = Slice.sequence(paired) |> Sequence.count();\
           let first: Vec<i32> = make(5) |> Vec.filter((g: Guard) => { return g.id > 1; }) |> Vec.map((move g: Guard) => { return g.id; });\
           return total + i32.fromLossy(all) * 7 + Slice.sum(first);\
         }",
        "101186",
        &[
            "Guard { id: 0 }", "Guard { id: 10 }", "Guard { id: 1 }", "Guard { id: 11 }",
            "Guard { id: 2 }", "Guard { id: 12 }", "Guard { id: 0 }", "Guard { id: 0 }",
            "Guard { id: 1 }", "Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 3 }",
            "Guard { id: 2 }", "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }",
            "Guard { id: 3 }", "Guard { id: 4 }", "Guard { id: 1 }", "Guard { id: 1 }",
            "Guard { id: 0 }", "Guard { id: 0 }",
        ],
    );
}

// A mutable sequence writes through its references, and an
// integer sum aborts on overflow where the interpreter does.
#[test]
fn accepts_mutable_sequences_and_a_sum_overflow_natively() {
    returns(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k = 0; k < 5; k = k + 1) { Vec.push(mut v, k); }\
           for (let x in Slice.sequenceMut(mut v)) { x = x * 3; }\
           let big = Slice.sequence(v) |> Sequence.filter((x: i32) => { return x > 4; }) |> Sequence.count();\
           return Slice.sum(v) + (if (big == 3) { 100 } else { 0 });\
         }",
        "130",
    );
    aborts(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 2147483647); Vec.push(mut v, 1);\
           return Vec.sum(move v);\
         }",
        "overflow at src/main.sr:1:121",
    );
}

#[test]
fn accepts_a_return_out_of_a_loop_over_owned_chain_elements_natively() {
    logs(
        "",
        "let pick(move v: Vec<Guard>, wanted: i32): i32 { \
             let outer = Guard { id: 100; }; \
             for (let g in v |> Vec.map(move $, (move g: Guard) => { return Guard { id: g.id + 10; }; })) { \
                 let inner = Guard { id: 200; }; \
                 if (g.id == wanted) { return g.id; } \
             } \
             return 0; \
         } \
         let drained(wanted: i32): i32 { \
             let mut v: Vec<Guard> = Vec.new(); \
             Vec.push(mut v, Guard { id: 1; }); Vec.push(mut v, Guard { id: 2; }); Vec.push(mut v, Guard { id: 3; }); \
             for (let g in Vec.drain(mut v)) { if (g.id == wanted) { return g.id * 1000; } } \
             return 0; \
         } \
         let main(): i32 { \
             let mut v: Vec<Guard> = Vec.new(); \
             Vec.push(mut v, Guard { id: 1; }); Vec.push(mut v, Guard { id: 2; }); Vec.push(mut v, Guard { id: 3; }); \
             return pick(move v, 12) + drained(2); \
         }",
        "2012",
        &[
            "Guard { id: 1 }",
            "Guard { id: 200 }",
            "Guard { id: 11 }",
            "Guard { id: 2 }",
            "Guard { id: 200 }",
            "Guard { id: 12 }",
            "Guard { id: 3 }",
            "Guard { id: 100 }",
            "Guard { id: 1 }",
            "Guard { id: 2 }",
            "Guard { id: 3 }",
        ],
    );
}

#[test]
fn accepts_sequences_made_elsewhere_and_passed_as_values_natively() {
    logs(
        "",
        "let walk(s: Slice<i32>): Sequence<View<i32>> { return Slice.sequence(s); } \
         let doubled(s: Slice<i32>): Sequence<i32> { \
             return Slice.sequence(s) |> Sequence.map((x: i32) => { return x * 2; }); \
         } \
         let total(move q: Sequence<i32>): i32 { return q |> Sequence.sum(move $); } \
         let take(mut v: Vec<Guard>): Sequence<Guard> { return Vec.drain(v); } \
         let main(): i32 { \
             let mut v: Vec<i32> = Vec.new(); \
             Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); Vec.push(mut v, 4); \
             let a = i32.fromLossy(walk(v) |> Sequence.count()); \
             let b = total(doubled(v)); \
             let mut n = 0; \
             for (let x in walk(v)) { n = n + x; } \
             let bound = Slice.sequence(v) |> Sequence.map((x: i32) => { return x + 100; }); \
             let c = total(move bound); \
             let big = i32.fromLossy(walk(v) |> Sequence.filter((x: i32) => { return x > 2; }) |> Sequence.count()); \
             let mut g: Vec<Guard> = Vec.new(); \
             Vec.push(mut g, Guard { id: 1; }); Vec.push(mut g, Guard { id: 2; }); Vec.push(mut g, Guard { id: 3; }); \
             let found = take(mut g) |> Sequence.find((x: Guard) => { return x.id == 2; }); \
             let f = match (found) { Some { value: r } => { r.id } None => { 0 } }; \
             return a * 1000000 + b * 10000 + n * 1000 + c + big * 10 + f; \
         }",
        "4210432",
        &["Guard { id: 1 }", "Guard { id: 3 }", "Guard { id: 2 }"],
    );
}

// `tryFold` and `tryForEach` stop at the first `Err`, ending a fused
// chain there, and `forEach` takes every element (02 §07.06.04).
#[test]
fn accepts_try_folds_that_stop_a_chain_natively() {
    returns(
        "let main(): i64 {\
           let mut v: Vec<i64> = Vec.new();\
           for (let mut k = 0i64; k < 9i64; k = k + 1i64) { Vec.push(mut v, k); }\
           let mut seen = 0i64;\
           let folded: Result<i64, i64> = Slice.sequence(v) |> Sequence.filter((x: i64) => { return x % 2i64 == 1i64; }) |> Sequence.tryFold(0i64, (a: i64, x: i64) => { if (x > 4i64) { return .Err(x); } return .Ok(a + x); });\
           let each: Result<unit, i64> = Slice.sequence(v) |> Sequence.tryForEach((x: i64) => { if (x > 2i64) { return .Err(x * 10i64); } return .Ok(print(\"x\")); });\
           let mut w: Vec<i64> = Vec.new();\
           Slice.sequence(v) |> Sequence.map((x: i64) => { return x * 2i64; }) |> Sequence.forEach((x: i64) => { print(\"y\"); });\
           let whole: Result<i64, i64> = Slice.sequence(v) |> Sequence.tryFold(0i64, (a: i64, x: i64) => { return .Ok(a + x); });\
           let a = match (folded) { .Ok(t) => { t } .Err(e) => { 100i64 + e } };\
           let b = match (each) { .Ok(n) => { 0i64 } .Err(e) => { e } };\
           let c = match (whole) { .Ok(t) => { t } .Err(e) => { 0i64 - 1i64 } };\
           return a * 10000i64 + b * 100i64 + c;\
         }",
        "1053036",
    );
    logs(
        "",
        "let make(n: i32): Vec<Guard> { let mut v: Vec<Guard> = Vec.new(); for (let mut k = 0; k < n; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let main(): i32 {\
           let folded = Vec.tryFold(make(4), 0, (move a: i32, move g: Guard) => { if (g.id > 1) { return .Err(g.id); } return .Ok(a + g.id); });\
           let mut v = make(3);\
           let each: Result<unit, i32> = Vec.drain(mut v) |> Sequence.tryForEach((move g: Guard) => { if (g.id > 0) { return .Err(g.id + 10); } return .Ok(print(\"g\")); });\
           let a = match (folded) { .Ok(t) => { t } .Err(e) => { e } };\
           let b = match (each) { .Ok(n) => { 0 } .Err(e) => { e } };\
           return a * 100 + b;\
         }",
        "211",
        &[
            "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }", "Guard { id: 3 }",
            "Guard { id: 0 }", "Guard { id: 1 }", "Guard { id: 2 }",
        ],
    );
}

// A range is a `Sequence<usize>`: a counted source for a chain, or a
// boxed sequence when it leaves its function (02 §07.06.04).
#[test]
fn accepts_ranges_as_sequences_natively() {
    returns(
        "let upTo(n: usize): Sequence<usize> { return (1..n); }\
         let main(): i64 {\
           let n = 6usize;\
           let s = (0..n) |> Sequence.map((x: usize) => { return x * 2usize; }) |> Sequence.sum();\
           let t: Result<usize, usize> = (2..n) |> Sequence.tryFold(0usize, (move a: usize, x: usize) => { if (x > 3usize) { return .Err(x); } return .Ok(a + x); });\
           (0..3) |> Sequence.forEach((k: usize) => { print(\"t\"); });\
           let q = (3..n);\
           let left = q |> Sequence.count(move $);\
           let empty = (4..2) |> Sequence.count();\
           let boxed = upTo(4) |> Sequence.sum();\
           let u = match (t) { .Ok(v) => { v } .Err(e) => { 100usize + e } };\
           return i64.fromLossy(s * 1000000usize + u * 1000usize + left * 100usize + empty * 10usize + boxed);\
         }",
        "30104306",
    );
}

// `Sequence.unfold` (02 §07.06.04): a counter, a walk over a `Vec` that
// yields views of it, an early exit, and a sequence boxed to leave its
// function, each the same natively and interpreted.
#[test]
fn accepts_an_unfolded_counter_natively() {
    returns_fixture("sequences/valid/unfold-counter", "12755");
}

#[test]
fn accepts_an_unfolded_walk_over_a_vec_natively() {
    returns_fixture("sequences/valid/unfold-walks-a-vec", "6458");
}

#[test]
fn accepts_an_unfolded_sequence_that_stops_early_natively() {
    returns_fixture("sequences/valid/unfold-stops-early", "72");
}

#[test]
fn accepts_an_unfolded_sequence_returned_from_its_function_natively() {
    returns_fixture("sequences/valid/unfold-returned", "20");
}
