use super::*;

// A float sum is the balanced tree of 03 §10.02, a step alone
// collects, and a `for` loop and `fold` take a chain's elements.
#[test]
fn accepts_float_sums_folds_and_loops_over_chains_natively() {
    returns(
        "@effects(alloc) let main(): i64 {\
           let mut v: Vec<f64> = Vec.new();\
           for (let mut k = 0; k < 7; k = k + 1) { Vec.push(mut v, 0.1 * f64.fromLossy(k)); }\
           let s = v |> Slice.sum();\
           let w = v |> Slice.map((x: f64) => { return x * 2.0; });\
           let t = w |> Vec.sum();\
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
        "@effects(alloc) let main(): i32 {\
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
        "@effects(alloc) let make(n: i32): Vec<Guard> { let mut v: Vec<Guard> = Vec.new(); for (let mut k = 0; k < n; k = k + 1) { Vec.push(mut v, Guard { id: k; }); } return v; }\
         let pick(move p: (Guard, i32)): i32 { let (g, k) = p; return g.id * k; }\
         @effects(alloc) let main(): i32 {\
           let mut total = 0;\
           for (let g in Vec.map(make(3), (move g: Guard) => { return Guard { id: g.id + 10; }; })) { total = total * 100 + g.id; }\
           let mut v = make(4);\
           let mut w = make(2);\
           let q = Vec.drain(mut v) |> Sequence.zip(Vec.drain(mut w) |> Sequence.map((move g: Guard) => { return g.id + 50; }));\
           let z = q |> Sequence.map(pick) |> Sequence.sum();\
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
           return Slice.sum(v) + (big == 3 ? 100 : 0);\
         }",
        "130",
    );
    aborts(
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 2147483647); Vec.push(mut v, 1);\
           return Vec.sum(v);\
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
             for (let g in v |> Vec.map((move g: Guard) => { return Guard { id: g.id + 10; }; })) { \
                 let inner = Guard { id: 200; }; \
                 if (g.id == wanted) { return g.id; } \
             } \
             return 0; \
         } \
         @effects(alloc) let drained(wanted: i32): i32 { \
             let mut v: Vec<Guard> = Vec.new(); \
             Vec.push(mut v, Guard { id: 1; }); Vec.push(mut v, Guard { id: 2; }); Vec.push(mut v, Guard { id: 3; }); \
             for (let g in Vec.drain(mut v)) { if (g.id == wanted) { return g.id * 1000; } } \
             return 0; \
         } \
         @effects(alloc) let main(): i32 { \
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
         let total(move q: Sequence<i32>): i32 { return q |> Sequence.sum(); } \
         let take(mut v: Vec<Guard>): Sequence<Guard> { return Vec.drain(v); } \
         @effects(alloc) let main(): i32 { \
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
