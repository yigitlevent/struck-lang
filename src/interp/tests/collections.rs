use super::*;

// `Vec`, `Array`, `Slice` and `String` run (02 §07.03–7.6).
#[test]
fn accepts_collection_operations_indexing_and_loops() {
    let got = returns(
        "type P = { x: i32; }",
        "let total(s: Slice<i32>): i32 {\
           let mut sum = 0; for (let x in s) { sum = sum + x; } return sum; }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           for (let mut k = 0; k < 5; k = k + 1) { Vec.push(mut v, k * 10); }\
           Vec.insert(mut v, 0, 7);\
           let gone = Vec.remove(mut v, 1);\
           let last = Vec.swapRemove(mut v, 0);\
           v[0] = v[0] + 1;\
           for (let mut x in v) { x = x + 1; }\
           let middle = total(v[1..3]);\
           let a: Array<i32, 3> = Array.filled(2);\
           let mut ps: Vec<P> = Vec.new();\
           Vec.push(mut ps, P { x: 3; }); Vec.push(mut ps, P { x: 1; }); Vec.push(mut ps, P { x: 2; });\
           Vec.sortBy(mut ps, (p: P) => { return p.x; });\
           Vec.retain(mut ps, (p: P) => { return p.x != 2; });\
           let mut s = String.from(\"ab\");\
           String.push(mut s, \"cd\");\
           return (if (Vec.len(v) == 4) { 4000 } else { 0 }) + total(v) + middle * 100 + gone + last\
             + total(a) + ps[0].x * 10000 + ps[1].x * 100000 + (if (String.len(s) == 4) { 4000000 } else { 0 });\
         }",
    );
    // v: [0,10,20,30,40] → insert 7 → remove(1)=0 → swapRemove(0)=7 →
    // [40,10,20,30] → [41,10,20,30] → [42,11,21,31]; middle 11+21 = 32.
    let expected = 4 * 1000 + (42 + 11 + 21 + 31) + 32 * 100 + 7 + 6 + 10000 + 300000 + 4000000;
    assert_eq!(got, expected.to_string(), "{got}");
}

#[test]
fn accepts_an_index_past_the_end_as_an_abort() {
    for (body, report) in [
        (
            "let v: Vec<i32> = Vec.new(); let x = v[0];",
            "index 0, length 0",
        ),
        (
            "let a: Array<i32, 2> = Array.filled(1); let n: usize = 5; let x = a[n];",
            "index 5, length 2",
        ),
        (
            "let a: Array<i32, 2> = Array.filled(1); let s: Slice<i32> = a[1..3];",
            "index 3, length 2",
        ),
        (
            "let mut v: Vec<i32> = Vec.new(); let x = Vec.remove(mut v, 0);",
            "index 0, length 0",
        ),
    ] {
        let (abort, got) = aborts("", &format!("let main() {{ {body} }}"));
        assert!(
            matches!(abort, Abort::OutOfBounds { .. }),
            "{body}: {abort:?}"
        );
        assert!(
            got.starts_with("index out of bounds at src/main.sr:"),
            "{got}"
        );
        assert!(got.ends_with(report), "{body}: {got}");
    }
}

// Elements are destroyed in reverse index order, by a scope's end, `clear`
// and `retain` (02 §07.03, §07.04); `remove` gives the element back.
#[test]
fn accepts_collections_destroying_elements_in_reverse_index_order() {
    let (outcome, log) = drops(
        "",
        "let main(): i32 {\
           let mut v: Vec<Guard> = Vec.new();\
           for (let mut k = 0; k < 3; k = k + 1) { Vec.push(mut v, Guard { id: k; }); }\
           let mut w: Vec<Guard> = Vec.new();\
           for (let mut k = 3; k < 6; k = k + 1) { Vec.push(mut w, Guard { id: k; }); }\
           Vec.retain(mut w, (g: Guard) => { return g.id != 4; });\
           Vec.clear(mut w);\
           return 0; }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    assert_eq!(
        log,
        [
            "Guard { id: 4 }",
            "Guard { id: 5 }",
            "Guard { id: 3 }",
            "Guard { id: 2 }",
            "Guard { id: 1 }",
            "Guard { id: 0 }"
        ],
        "{log:?}"
    );
}

// The index runs before the length is read: an index that empties the
// `Vec` aborts out of bounds.
#[test]
fn accepts_an_index_that_changes_its_vec_as_an_abort() {
    let (abort, got) = aborts(
        "",
        "let reset(mut v: Vec<i32>): usize { Vec.clear(v); return 0; } \
         let main(): i32 { let mut v: Vec<i32> = Vec.new(); \
         Vec.push(mut v, 1); return v[reset(mut v)]; }",
    );
    assert!(matches!(abort, Abort::OutOfBounds { .. }), "{abort:?}");
    assert!(got.ends_with("index 0, length 0"), "{got}");
}

// An `Array` too big for the interpreter is out of memory, not a host fault.
#[test]
fn accepts_a_huge_array_as_out_of_memory() {
    let (abort, _) = aborts(
        "",
        "let main(): u8 { let a: Array<u8, 100000000000> = Array.filled(0); return a[0]; }",
    );
    assert!(matches!(abort, Abort::OutOfMemory { .. }), "{abort:?}");
}

// Tuples are built, destructured and matched; a tuple is
// destroyed element by element in reverse order.
#[test]
fn accepts_tuples_and_destroys_their_elements_in_reverse() {
    let got = returns(
        "",
        "let pair(a: i32): (i32, bool) { return (a, a > 1); } \
         let main(): i32 { let (x, big) = pair(2); let (y, (z, _)) = (x, (3, true)); \
         let t = pair(0); let u = t; let (w, _) = t; \
         return match (u) { (n, flag) => { if (big) { n + x + y + z + w } else { 0 } } }; }",
    );
    assert_eq!(got, "7", "0 + 2 + 2 + 3 + 0 {got}");
    let (_, log) = drops(
        "",
        "let main(): i32 { let t = (Guard { id: 1; }, (Guard { id: 2; }, Guard { id: 3; })); return 0; }",
    );
    assert_eq!(
        log,
        ["Guard { id: 3 }", "Guard { id: 2 }", "Guard { id: 1 }"],
        "{log:?}"
    );
}

// `Vec.get` and `Slice.get` give `None` past the end.
#[test]
fn accepts_get_past_the_end_as_none() {
    let got = returns(
        "",
        "let at(s: Slice<i32>, i: usize): i32 { return match (Slice.get(s, i)) { Some { value: r } => { r } None => { -1 } }; } \
         let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 4); Vec.push(mut v, 5); \
         let a: i32 = match (Vec.get(v, 9)) { Some { value: r } => { r } None => { 10 } }; \
         let b: i32 = match (Vec.get(v, 1)) { Some { value: r } => { r } None => { 0 } }; \
         return a + b + at(v[1..2], 0) + at(v, 2); }",
    );
    assert_eq!(got, "19", "10 + 5 + 5 - 1 {got}");
}

// The eager transformations (03 §09.04 "The operations"):
// `Slice.*` borrows its source and each step reads each `T`.
#[test]
fn accepts_the_slice_transformations() {
    let got = returns(
        "",
        "let double(x: i32): i32 { return x * 2; }\
         let big(x: i32): bool { return x > 2; }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); Vec.push(mut v, 4);\
           let m: Vec<i32> = Slice.map(v, double);\
           let f: Vec<View<i32>> = Slice.filter(v, big);\
           let z: Vec<(View<i32>, View<i32>)> = Slice.zip(v, m[0..3]);\
           let e: Vec<(usize, View<i32>)> = Slice.enumerate(v);\
           let (i, last) = e[3];\
           let (p, q) = z[2];\
           let s: i32 = Slice.sum(m);\
           let k: i32 = Slice.fold(v, 0, (acc: i32, x: i32) => { return acc * 10 + x; });\
           let found: i32 = match (Slice.find(v, big)) { Some { value: r } => { r } None => { 0 } };\
           let none: i32 = match (Slice.find(v, (x: i32) => { return x > 9; })) { Some { value: r } => { r } None => { 7 } };\
           let flags = (if (Slice.any(v, big)) { 10 } else { 0 }) + (if (Slice.all(v, big)) { 1 } else { 0 });\
           let n: usize = Slice.count(v) + Vec.len(f) * 10 + Vec.len(z) * 100;\
           if (n != 324 || i != 3 || last != 4 || p != 3 || q != 6 || flags != 10 || f[0] != 3) { return -1; }\
           return k * 10000 + s * 100 + found * 10 + none;\
         }",
    );
    assert_eq!(got, "12342037", "{got}");
}

// `Vec.*` consumes its source and gives `T` to `map` and `fold`, and a
// predicate reads it; `filter` keeps the elements in place.
#[test]
fn accepts_the_vec_transformations() {
    let got = returns(
        "",
        "let make(): Vec<i32> { let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); Vec.push(mut v, 4); return v; }\
         let main(): i32 {\
           let m: Vec<i32> = Vec.map(make(), (x: i32) => { return x * 2; });\
           let f: Vec<i32> = Vec.filter(make(), (x: i32) => { return x % 2 == 0; });\
           let z: Vec<(i32, i32)> = Vec.zip(make(), move f);\
           let e: Vec<(usize, i32)> = Vec.enumerate(make());\
           let (a, b) = z[1];\
           let (i, w) = e[2];\
           let k: i32 = Vec.fold(make(), 0, (acc: i32, x: i32) => { return acc * 10 + x; });\
           let found = match (Vec.find(make(), (x: i32) => { return x > 2; })) { Some { value: r } => { r } None => { 0 } };\
           let flags = (if (Vec.any(make(), (x: i32) => { return x > 3; })) { 10 } else { 0 }) + (if (Vec.all(make(), (x: i32) => { return x > 0; })) { 1 } else { 0 });\
           let all: Vec<i32> = Vec.collect(make());\
           let c: usize = Vec.count(make()) + Vec.len(z) * 10 + Vec.len(all) * 100;\
           if (c != 424 || a != 2 || b != 4 || i != 2 || w != 3 || flags != 11) { return -1; }\
           return k * 10000 + Vec.sum(move m) * 100 + found;\
         }",
    );
    assert_eq!(got, "12342003", "{got}");
}

// Text sub-slices (02 §07.03): bytes `a` to `b`, aborting off a character
// boundary. "é" is two bytes, so `0..2` ends inside it.
#[test]
fn accepts_a_text_sub_slice_on_character_boundaries_only() {
    let got = returns(
        "",
        "let main(): usize { let s = String.from(\"héllo\"); let t: str = s[0..3];\
           return String.len(t) * 10 + (String.chars(t) |> Sequence.count()); }",
    );
    assert_eq!(got, "32", "`hé` is 3 bytes, 2 chars: {got}");
    let (abort, _) = aborts(
        "",
        "let main(): usize { let s = String.from(\"héllo\"); let t: str = s[0..2]; return String.len(t); }",
    );
    assert!(matches!(abort, Abort::Panic { .. }), "{abort:?}");
}

// Every operation the standard modules declare
// on a collection runs in the interpreter, or is listed as unsupported.
#[test]
fn accepts_every_declared_collection_operation_or_lists_it_unsupported() {
    let project = TempProject::with_source("coverage", "let main(): i32 { return 0; }");
    let loaded = load_project(project.path()).unwrap();
    let missing = on_large_stack(move || {
        let checked = Box::leak(Box::new(check_project(loaded)));
        let mut interpreter = Interpreter::new(checked);
        let mut missing = Vec::new();
        for (ty, name) in declared_collection_operations() {
            let listed = UNSUPPORTED_OPERATIONS.contains(&(ty.as_str(), name.as_str()));
            if interpreter.runs_operation(&ty, &name) == listed {
                missing.push(format!("{ty}.{name} (listed unsupported: {listed})"));
            }
        }
        missing
    });
    assert!(
        missing.is_empty(),
        "each must run or be listed, not both: {missing:?}"
    );
}

/// The inherent operations the prelude schema declares on the collections
/// the interpreter runs itself.
fn declared_collection_operations() -> Vec<(String, String)> {
    let operations: Vec<(String, String)> =
        crate::project::prelude_methods(crate::project::PRELUDE_PATH)
            .into_iter()
            .filter(|(ty, _)| COLLECTIONS.contains(&ty.as_str()))
            .map(|(ty, method)| (ty, method.name))
            .collect();
    assert!(
        operations.len() > 80,
        "the scan must find the operations: {operations:?}"
    );
    operations
}

const COLLECTIONS: [&str; 7] = [
    "Vec", "Array", "Slice", "String", "Table", "Row", "Sequence",
];

#[test]
fn accepts_equality_of_tuples() {
    let got = returns(
        "",
        "let bit(b: bool, n: i32): i32 { return if (b) { n } else { 0 }; }\
         let main(): i32 {\
           return bit((1, 2.0) == (1, 2.0), 1) + bit((1, 2.0) != (1, 3.0), 2)\
             + bit((1, 2) == (1, 3), 4);\
         }",
    );
    assert_eq!(got, "3", "tuples compare element by element {got:?}");
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    // The benchmark programs the timing harness runs. Each
    // checks cleanly and returns its checksum here, so they stay ready; the
    // numbers come from 07's suite workloads 1–4.
    #[test]
    fn accepts_every_benchmark_program_with_its_checksum() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/benchmarks");
        let expected = [
            ("numeric-kernels", "89302"),
            ("table-iteration", "4976"),
            ("pipelines-and-allocation", "29799"),
            ("dispatch", "601"),
            ("layout-and-memory", "17920"),
            ("simd-vectorization", "3266022"),
            ("mixed-shapes", "369840"),
            ("grouped-shapes", "369840"),
            ("table-shapes", "369840"),
            ("sorted-lookup", "6736"),
            ("maps", "43395"),
        ];
        // Programs that call C: the interpreter can't run them, so they are
        // only checked here and run natively
        // (`native::tests::accepts_every_rust_twin_with_the_struck_checksum`).
        let native_only = ["ffi-overhead"];
        let mut found: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        let mut listed: Vec<String> = expected
            .iter()
            .map(|(name, _)| *name)
            .chain(native_only)
            .map(str::to_owned)
            .collect();
        listed.sort();
        assert_eq!(
            found, listed,
            "every benchmark folder needs a checksum here"
        );
        for name in native_only {
            let project = TempProject::new("benchmark");
            let text = std::fs::read_to_string(root.join(name).join("src/main.sr")).unwrap();
            project.write("src/main.sr", &text);
            let loaded = crate::project::load_project(project.path()).unwrap();
            let diagnostics = crate::driver::check_project(loaded).analysis.diagnostics;
            assert!(diagnostics.is_empty(), "{name}: {diagnostics:?}");
        }
        crate::test_support::for_each_fixture(
            &expected,
            |(name, _)| (*name).to_owned(),
            |(name, checksum)| {
                let project = TempProject::new("benchmark");
                project.copy_fixture(&root.join(name));
                let loaded = crate::project::load_project(project.path()).unwrap();
                let diagnostics = crate::driver::check_project(loaded).analysis.diagnostics;
                assert!(diagnostics.is_empty(), "{diagnostics:?}");
                let run = run_project_with(&project, Limits::default());
                assert!(
                    matches!(&run.outcome, Outcome::Returned(value) if value == checksum),
                    "expected {checksum}, got {run:?}"
                );
            },
        );
    }
}
