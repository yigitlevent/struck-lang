use super::*;

#[test]
fn rejects_indexing_and_foreach_without_supported_collection_types() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Point = { x: i32; }");
    project.write(
        "src/main.sr",
        "let main(move point: Point) {\
            for (let item in point) {}\
            let first = point[0];\
            let count = 3;\
            let digit = count[0];\
         }",
    );
    let checked = project.check();
    // A builtin type has no indexing yet; a user type needs `Index`.
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0012"));
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0051"));
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0015"));
}

#[test]
fn accepts_handling_empty_resolved_projects() {
    let output = check_types(&ResolvedProject::default());
    assert!(output.diagnostics.is_empty());
    let empty = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: PathBuf::new(),
        modules: Vec::new(),
    };
    let output = check_types(&resolve_project(&empty));
    assert!(output.diagnostics.is_empty());
}

#[test]
fn rejects_schema_types_as_standalone_value() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type schema Color = { r: f32; g: f32; }");
    project.write(
        "src/main.sr",
        "let make(): Color { let c: Color = { r: 1.0; g: 0.0 }; return c; }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0018"),
        "schema types cannot be used as standalone values; got {:?}",
        checked.diagnostics
    );
}

// A string literal is a `str` viewing static text, and
// `str` is unsized (02 §07.03, §08.02).
#[test]
fn accepts_string_literals_as_borrowed_text() {
    let diagnostics = check_source(
        "",
        "let name(): str { return \"struck\"; }\
         let same(a: str, b: str): bool { return a == b; }\
         let again(a: str): str { return a; }\
         let main(): i32 { let s: str = \"hi\"; let o = Option.Some { value: 1; }; \
           if (same(s, name())) { panic(\"x\"); } return o |> Option.expect(\"none\"); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // Outside a parameter, `str` is a view of text (02 §06.01.07).
    for source in [
        "let f(s: str): Option<str> { return Option.Some { value: s; }; }",
        "let main() { let s: str = \"x\"; }",
    ] {
        let diagnostics = check_source("", source);
        assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
    }
    let source = "let f(move s: str) { }";
    let diagnostics = check_source("", source);
    assert_eq!(codes(&diagnostics), ["T0061"], "{source}: {diagnostics:?}");
    let diagnostics = check_source("", "let main() { let n: i32 = \"x\"; }");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("found `str`")),
        "{diagnostics:?}"
    );
}

// A `Vec` or `Array` passes as a `Slice<T>` (and with `mut`), a
// `String` as a `str`; never the other way, and there is no `mut` `str`
// (02 §07.03).
#[test]
fn accepts_vectors_and_arrays_as_slices_and_strings_as_str() {
    let diagnostics = check_source(
        "",
        "let total(s: Slice<i32>): usize { return Slice.len(s); }\
         let clear(mut s: Slice<i32>) { }\
         let size(t: str): usize { return String.len(t); }\
         let first<T>(s: Slice<T>): usize { return Slice.len(s); }\
         let f(v: Vec<i32>, a: Array<i32, 3>, mut m: Vec<i32>, t: String, b: Vec<bool>): usize {\
           clear(m); return total(v) + total(a) + size(t) + first(b) + Vec.len(v) + Array.len(a); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for (source, code) in [
        (
            "let g(s: Slice<i32>) { let v: View<Vec<i32>> = s; }",
            "T0002",
        ),
        ("let g(v: Vec<bool>) { let s: Slice<i32> = v; }", "T0002"),
        ("let g(v: Vec<i32>) { let s: SliceMut<i32> = v; }", "T0002"),
        ("let g(mut t: String) { let s: ViewMut<str> = t; }", "T0002"),
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(codes(&diagnostics), [code], "{source}: {diagnostics:?}");
    }
}

// A `String` receiver reaches the `this` methods of `str` (02 §07.06.15),
// and a function without `this` is never one of them.
#[test]
fn accepts_str_methods_on_a_string_receiver() {
    let diagnostics = check_source(
        "",
        "let f(s: String): usize {\
           let t: str = s.trim();\
           let n = s.split(\",\") |> Sequence.count();\
           return String.len(t) + n + (if (s.startsWith(\"a\")) { 1usize } else { 0usize }); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Vec`, `Array` and `Slice` are indexed by `usize`
// through `Index`/`IndexMut`, sliced by `a..b` into an unsized
// `Slice<T>`, and iterated by `for` as the 02 §07.04 table says.
#[test]
fn accepts_indexing_slicing_and_iterating_collections() {
    let diagnostics = check_source(
        "",
        "let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1);\
           v[0] = 5;\
           let a: Array<i32, 3> = Array.filled(2);\
           let first: i32 = v[0] + a[1];\
           let s: Slice<i32> = v[0..1];\
           let t: Slice<i32> = a[1..3];\
           let u: Slice<i32> = s[0..1];\
           let w: i32 = s[0] + t[0] + u[0];\
           let m: SliceMut<i32> = v[0..1];\
           m[0] = 2;\
           let mut total = 0;\
           for (let x in v) { total = total + x; }\
           for (let mut x in v) { x = x + 1; }\
           for (let i in 0..Vec.len(v)) { total = total + v[i]; }\
           for (let x in t) { total = total + x; }\
           for (let x in a) { total = total + x; }\
           return total + first + w;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let body = |text: &str| {
        format!(
            "let main() {{ let mut v: Vec<i32> = Vec.new(); \
             let w: Vec<i32> = Vec.new(); let n: i32 = 3; {text} }}"
        )
    };
    for (text, code) in [
        ("let s = v[0..1];", "T0061"),
        ("w[0] = 1;", "T0013"),
        ("for (let x in 5) { }", "T0015"),
        ("let y = n[0];", "T0012"),
        ("for (let i in 0..n) { }", "T0002"),
        ("let y = v[n];", "T0002"),
    ] {
        let diagnostics = check_source("", &body(text));
        assert_eq!(codes(&diagnostics), [code], "{text}: {diagnostics:?}");
    }
}

// The operations of 02 §07.06 have their declared types; growing a `Vec` or
// `String` is the `alloc` effect, and the `try` forms give the value back.
#[test]
fn accepts_the_collection_operations_with_their_types() {
    let diagnostics = check_source(
        "type P = { x: i32; }",
        "let main(): usize {\
           let mut v: Vec<P> = Vec.new();\
           Vec.push(mut v, P { x: 1; });\
           Vec.insert(mut v, 0, P { x: 2; });\
           Vec.reserve(mut v, 4);\
           let r: Result<unit, AllocError<P>> = Vec.tryPush(mut v, P { x: 3; });\
           let gone: P = Vec.remove(mut v, 0);\
           let last: P = Vec.swapRemove(mut v, 0);\
           Vec.sortBy(mut v, (p: P) => { return p.x; });\
           Vec.retain(mut v, (p: P) => { return p.x > 0; });\
           let w: Vec<P> = Vec.withCapacity(2);\
           Vec.extend(mut v, move w);\
           let arena = Arena.new();\
           let mut u: Vec<i32, Arena> = Vec.newIn(arena);\
           Vec.push(mut u, 1);\
           let a: Array<i32, 4> = Array.filled(0);\
           let mut s = String.from(\"ab\");\
           String.push(mut s, \"c\");\
           let t = String.new();\
           let bytes: Vec<u8> = Vec.new();\
           let parsed: Result<String, Vec<u8>> = String.fromUtf8(move bytes);\
           Vec.clear(mut v);\
           return Vec.len(v) + Array.len(a) + String.len(s) + Vec.len(u);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Slice<T>` is unsized (02 §07.03): a `move` parameter can't take one.
// Elsewhere it is a view (02 §06.01.07), which no record field holds.
#[test]
fn rejects_a_slice_by_value() {
    let diagnostics = check_source("", "let f(move s: Slice<i32>) { }");
    assert_eq!(codes(&diagnostics), ["T0061"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("no size of its own"),
        "{diagnostics:?}"
    );
    for source in [
        "let f(s: Option<Slice<i32>>) { }",
        "let f(s: Vec<Slice<i32>>) { }",
        "let id<T>(x: T): i32 { return 0; } let f(s: Slice<i32>): i32 { return id::<Slice<i32>>(s); }",
    ] {
        let diagnostics = check_source("", source);
        assert!(diagnostics.is_empty(), "{source}: {diagnostics:?}");
    }
    let diagnostics = check_source(
        "type Holder = { s: Slice<i32>; }",
        "let f(s: Slice<i32>, mut t: Slice<bool>, move v: Vec<i32>, a: Array<f32, 4>) { }",
    );
    assert_eq!(codes(&diagnostics), ["T0024"], "{diagnostics:?}");
}

// `N` in `Array<T, N>` is a `usize` literal, and only `Array` takes one
// (02 §07.03); the collection types are built by their functions only.
#[test]
fn rejects_a_misplaced_or_missing_array_length() {
    for source in [
        "let f(a: Array<i32, bool>) { }",
        "let f(move a: Vec<i32, 4>) { }",
        "let f(a: Option<4>) { }",
        "let f(a: Array<i32>) { }",
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(codes(&diagnostics), ["T0062"], "{source}: {diagnostics:?}");
    }
    for body in ["let v: Vec<i32> = Vec {};", "let s = String {};"] {
        let diagnostics = check_source("", &format!("let main() {{ {body} }}"));
        assert_eq!(codes(&diagnostics), ["T0039"], "{body}: {diagnostics:?}");
    }
}

// A borrowed view coerces only at the top of a type: a callback that wants
// a `Vec` is not one that takes a `Slice` (02 §07.03).
#[test]
fn rejects_a_vec_callback_where_a_slice_callback_is_expected() {
    let diagnostics = check_source(
        "",
        "let apply(f: dyn Fn(Slice<i32>) -> bool, s: Slice<i32>): bool { return f(s); } \
         let main(v: Vec<i32>): bool { return apply((w: Vec<i32>) => { return true; }, v); }",
    );
    assert!(has_code(&diagnostics, "T0002"), "{diagnostics:?}");
    let accepted = check_source(
        "",
        "let apply(f: dyn Fn(Slice<i32>) -> bool, s: Slice<i32>): bool { return f(s); } \
         let main(v: Vec<i32>): bool { return apply((s: Slice<i32>) => { return true; }, v); }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
}

#[test]
fn rejects_string_ordered_against_str() {
    let diagnostics = check_source(
        "",
        "let main(): bool { let s = String.from(\"a\"); return s < \"b\"; }",
    );
    assert!(has_code(&diagnostics, "T0002"), "{diagnostics:?}");
}

#[test]
fn accepts_string_and_str_in_equality_only() {
    let diagnostics = check_source(
        "",
        "let main(): bool { let s = String.from(\"a\"); return s == \"a\" && \"b\" != s; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §06.01.07 "`SliceMut<T>`": `ViewMut<Slice<T>>` is T0097, and its
// proven repair writes `SliceMut<T>`.
#[test]
fn rejects_view_mut_of_a_slice_with_a_repair() {
    let diagnostics =
        parse_diagnostics("let left(mut v: Vec<i32>): ViewMut<Slice<i32>> { return v[0..1]; }");
    assert_eq!(codes(&diagnostics), ["T0097"], "{diagnostics:?}");
    let edits: Vec<&str> = diagnostics[0].repairs[0]
        .edits
        .iter()
        .map(|edit| edit.replacement.as_str())
        .collect();
    assert_eq!(edits, ["SliceMut<i32>"], "{diagnostics:?}");
}

// 02 §06.01.07 "`SliceMut<T>`": a `SliceMut<T>` parameter is T0084, and
// its repair writes `mut s: Slice<T>`.
#[test]
fn rejects_a_slice_mut_parameter_with_a_repair() {
    let diagnostics = parse_diagnostics("let fill(s: SliceMut<i32>) { }");
    assert_eq!(codes(&diagnostics), ["T0084"], "{diagnostics:?}");
    let edits: Vec<&str> = diagnostics[0].repairs[0]
        .edits
        .iter()
        .map(|edit| edit.replacement.as_str())
        .collect();
    assert_eq!(edits, ["Slice<i32>", "mut "], "{diagnostics:?}");
}

// 02 §06.01.07 "`SliceMut<T>`": a `SliceMut<T>` reads where a `Slice<T>`
// is wanted, with no mark for a read parameter and `mut` for a writing one.
#[test]
fn accepts_a_slice_mut_read_as_a_slice() {
    let diagnostics = check_source(
        "",
        "let total(s: Slice<i32>): i32 { return s[0]; }\
         let zero(mut s: Slice<i32>) { s[0] = 0; }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1);\
           let m: SliceMut<i32> = v[0..1];\
           zero(mut m);\
           let read: Slice<i32> = m;\
           return total(m) + read[0] + i32.fromLossy(Slice.len(m));\
         }",
    );
    assert!(codes(&diagnostics).is_empty(), "{diagnostics:?}");
}

/// The diagnostics the parser and resolver give `source`.
fn parse_diagnostics(source: &str) -> Vec<crate::diagnostic::Diagnostic> {
    let project = TempProject::with_source("slice-mut", source);
    let loaded = crate::project::load_project(project.path()).unwrap();
    crate::resolver::resolve_project(&loaded).diagnostics
}

// 02 §06.01.07: a view of a view is a view, so a `str` element of a
// slice, through a loop or an index, is a `str`.
#[test]
fn accepts_a_str_element_of_a_slice_as_a_str() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let joined(parts: Slice<str>): String {\
           let mut text = String.new();\
           for (let part in parts) { let s: str = part; String.push(mut text, part); String.push(mut text, s); }\
           String.push(mut text, parts[1]);\
           return text;\
         }\
         let main(): usize { return String.len(joined([\"a\", \"bc\"])); }",
    );
    assert!(codes.is_empty(), "`View<str>` is `str` {codes:?}");
}
