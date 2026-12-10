//! `parallel for` (03 §10.02): its sources and the control flow its body
//! may not have.
use super::*;

const TABLE: &str = "table Cask { v: usize; }";

fn codes_of(types: &str, source: &str) -> Vec<String> {
    check_source(types, source)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn accepts_parallel_for_over_each_source() {
    for body in [
        "let n: usize = 4; parallel for (let i in 0..n) { let x = i; }",
        "let t: Table<Cask> = Table.new(); parallel for (let r in Table.rows(t)) { let x = r.v; }",
        "let mut t: Table<Cask> = Table.new(); parallel for (let r in Table.rowsMut(mut t)) { r.v = 1; }",
        "let v: Vec<i64> = Vec.new(); parallel for (let x in Slice.sequence(v)) { let y = x; }",
        "let mut v: Vec<i64> = Vec.new(); parallel for (let x in Slice.sequenceMut(mut v)) { x = 1; }",
        "let v: Vec<i64> = Vec.new(); parallel for (let c in Slice.chunks(v, 2)) { let n = Slice.len(c); }",
        "let mut v: Vec<i64> = Vec.new(); parallel for (let c in Slice.chunksMut(mut v, 2)) { c[0] = 1; }",
    ] {
        let codes = codes_of(
            TABLE,
            &format!("@effects(alloc, block) let main() {{ {body} }}"),
        );
        assert!(codes.is_empty(), "{body}: {codes:?}");
    }
}

#[test]
fn rejects_parallel_for_over_a_lazy_sequence_of_unknown_length() {
    for body in [
        "let mut v: Vec<i64> = Vec.new(); parallel for (let x in Vec.drain(mut v)) { let y = x; }",
        "let v: Vec<i64> = Vec.new(); parallel for (let x in v) { let y = x; }",
    ] {
        let diagnostics = check_source(
            "",
            &format!("@effects(alloc, block) let main() {{ {body} }}"),
        );
        let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["T0081"], "{body}: {diagnostics:?}");
        assert!(
            diagnostics[0].message.contains("Slice.chunks"),
            "the message names a way out: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_return_in_parallel_for() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let main(): usize {\
           let n: usize = 4;\
           parallel for (let i in 0..n) { if (i == 2) { return i; } }\
           return 0;\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["T0082"], "{diagnostics:?}");
}

#[test]
fn rejects_try_leaving_parallel_for() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let parse(n: usize): Result<usize, bool> {\
           parallel for (let i in 0..n) { let x = try Result.Ok { value: i; }; }\
           return Result.Ok { value: n; };\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["T0082"], "{diagnostics:?}");
}

#[test]
fn accepts_return_and_try_inside_a_lambda_in_parallel_for() {
    let codes = codes_of(
        "",
        "@effects(alloc, block) let main() {\
           let n: usize = 4;\
           parallel for (let i in 0..n) { let f = (x: usize) => { return x + 1; }; let y = f(i); }\
         }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_parallel_for_reading_a_value_that_is_not_sync() {
    for (setup, read, missing) in [
        (
            "let shared = Rc.new(one);",
            "let seen = shared;",
            "Rc<i64>` is not `Sync`",
        ),
        (
            "let shared = RefCell.new(one);",
            "let seen = shared.borrow();",
            "RefCell<i64>` is not `Sync`",
        ),
    ] {
        let diagnostics = check_source(
            "",
            &format!(
                "@effects(alloc, block) let main() {{ let one: i64 = 1; {setup}\
                   parallel for (let i in 0..4) {{ {read} }}\
                 }}"
            ),
        );
        let found: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0079").collect();
        assert_eq!(found.len(), 1, "{setup}: {diagnostics:?}");
        assert!(
            found[0].message.contains(missing)
                && found[0]
                    .message
                    .contains("a `parallel for` reading `shared`"),
            "{found:?}"
        );
        let start = found[0].primary.start_byte as usize;
        assert_eq!(
            found[0].primary.end_byte as usize - start,
            "parallel".len(),
            "{found:?}"
        );
    }
}

#[test]
fn rejects_parallel_for_writing_elements_that_are_not_send() {
    let diagnostics = check_source(
        "",
        "@effects(alloc, block) let fill(mut out: Vec<Rc<i64>>, n: usize) {\
           parallel for (let i in 0..n) { out[i] = Rc.new(1); }\
         }",
    );
    let found: Vec<_> = diagnostics.iter().filter(|d| d.code == "T0079").collect();
    assert_eq!(found.len(), 1, "{diagnostics:?}");
    assert!(
        found[0].message.contains("Rc<i64>` is not `Send`")
            && found[0]
                .message
                .contains("a `parallel for` writing `out[i]`"),
        "{found:?}"
    );
}

#[test]
fn accepts_parallel_for_reading_an_arc_and_locking_a_mutex() {
    let diagnostics = check_source(
        "type Count = { v: i64; }",
        "@effects(alloc, block) let main(): i64 {\
           let shared = Arc.new(Count { v: 1; });\
           let total = Mutex.new(Count { v: 0; });\
           parallel for (let i in 0..4) { let mut g = total.lock(); g.v = g.v + shared.v; }\
           let g = total.lock();\
           return g.v;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
