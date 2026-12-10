//! The iteration rule of `parallel for` (03 §10.02): each place outside
//! the body is read by every iteration, or written only as `c[i]`.
use super::*;

const TABLE: &str = "table Body { position: f32; velocity: f32; }";

fn parallel_codes(types: &str, source: &str) -> Vec<crate::diagnostic::Diagnostic> {
    check_source(types, source)
        .into_iter()
        .filter(|d| d.code == "O0020" || d.code == "O0021")
        .collect()
}

#[test]
fn accepts_writes_to_the_element_at_the_loop_index() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let fill(mut out: Vec<i64>, src: Vec<i64>) {\
           let n = Vec.len(src);\
           parallel for (let i in 0..n) { out[i] = src[i] * 2; }\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_writes_to_two_columns_at_the_loop_index() {
    let diagnostics = check_source(
        TABLE,
        "@effects(alloc, block) let step(mut bodies: Table<Body>, n: usize, dt: f32) {\
           parallel for (let i in 0..n) {\
             bodies.position[i] = bodies.position[i] + bodies.velocity[i] * dt;\
             bodies.velocity[i] = bodies.velocity[i] * 0.5;\
           }\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_shared_reads_of_another_collection_at_any_index() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let blur(mut out: Vec<i64>, src: Vec<i64>) {\
           let n = Vec.len(src) - 1;\
           parallel for (let i in 0..n) { let own = src[i] + src[i + 1]; out[i] = own; }\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_writes_through_the_element_a_mutable_source_binds() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let zero(mut v: Vec<i64>) {\
           parallel for (let c in Slice.chunksMut(v, 4)) { c[0] = 0; }\
           parallel for (let x in Slice.sequenceMut(v)) { x = 1; }\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_write_to_an_outer_local() {
    let diagnostics = parallel_codes(
        "",
        "@effects(alloc, block) let sum(src: Vec<i64>): i64 {\
           let mut total: i64 = 0;\
           let n = Vec.len(src);\
           parallel for (let i in 0..n) { total = total + src[i]; }\
           return total;\
         }",
    );
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code, "O0021", "{diagnostic:?}");
    assert!(diagnostic.message.contains("`total`"), "{diagnostic:?}");
    assert!(
        diagnostic
            .repairs
            .iter()
            .any(|repair| repair.edits.iter().any(|edit| edit.replacement.is_empty())),
        "the repair removes `parallel`: {diagnostic:?}"
    );
}

#[test]
fn rejects_a_read_of_a_neighbour_element_beside_a_write() {
    let diagnostics = parallel_codes(
        "",
        "@effects(alloc, block) let shift(mut v: Vec<i64>, n: usize) {\
           parallel for (let i in 0..n) { v[i] = v[i + 1]; }\
         }",
    );
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.code, "O0020", "{diagnostic:?}");
    assert!(
        diagnostic.message.contains("`v[i + 1]`") && diagnostic.message.contains("`v[i]`"),
        "both accesses: {diagnostic:?}"
    );
    assert_eq!(diagnostic.related.len(), 1, "{diagnostic:?}");
}

#[test]
fn rejects_a_call_that_borrows_the_collection_mutably() {
    let diagnostics = parallel_codes(
        "",
        "@effects(alloc, block) let fill(n: usize): usize {\
           let mut out: Vec<usize> = Vec.new();\
           parallel for (let i in 0..n) { Vec.push(mut out, i); }\
           return Vec.len(out);\
         }",
    );
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["O0021"],
        "{diagnostics:?}"
    );
    assert!(diagnostics[0].message.contains("`out`"), "{diagnostics:?}");
}

#[test]
fn rejects_a_method_call_with_a_mutable_receiver() {
    let diagnostics = parallel_codes(
        "type Tally = { value: usize; }\
         impl Tally = { let add(mut this, value: usize): unit; let get(this): usize; }",
        "impl Tally = {\
           let add(mut this, value: usize) { this.value = this.value + value; }\
           let get(this): usize { return this.value; }\
         }\
         @effects(alloc, block) let count(n: usize): usize {\
           let mut tally = Tally { value: 0 };\
           parallel for (let i in 0..n) { let seen = tally.get(); }\
           parallel for (let i in 0..n) { tally.add(i); }\
           return tally.get();\
         }",
    );
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["O0021"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].message.contains("`tally`"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_reassigned_loop_index() {
    let diagnostics = parallel_codes(
        "",
        "@effects(alloc, block) let fill(mut out: Vec<i64>, n: usize) {\
           parallel for (let mut i in 0..n) { i = n - 1 - i; out[i] = 1; }\
         }",
    );
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>(),
        ["O0021"],
        "{diagnostics:?}"
    );
    assert!(diagnostics[0].message.contains("`i`"), "{diagnostics:?}");
}

#[test]
fn accepts_reads_of_an_atomic_and_a_lock() {
    let diagnostics = check_source(
        "type Total = { v: usize; }",
        "@effects(alloc, block) let count(n: usize): usize {\
           let hits = AtomicUsize.new(0);\
           let m = Mutex.new(Total { v: 0 });\
           parallel for (let i in 0..n) { let old = hits.fetchAdd(1); let mut g = m.lock(); g.v = g.v + i; }\
           return hits.load();\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
