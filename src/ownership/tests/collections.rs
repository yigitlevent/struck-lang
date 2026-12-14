use super::*;

// A view of a container blocks every change to its length (02 §07.03).
#[test]
fn rejects_a_slice_held_across_a_push() {
    let diagnostics = check_source(
        "",
        "let main(): usize { let mut v: Vec<i32> = Vec.new(); \
         let s: Slice<i32> = v; Vec.push(mut v, 1); return Slice.len(s); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A `for` loop borrows what it iterates for the whole loop (02 §07.04), and an
// element reference blocks every change to the container's length.
#[test]
fn rejects_changing_a_collection_while_iterating_or_holding_an_element() {
    let types = "type P = { x: i32; }";
    let body = |text: &str| {
        format!(
            "let main() {{ let mut v: Vec<P> = Vec.new(); \
             Vec.push(mut v, P {{ x: 1; }}); {text} }}"
        )
    };
    for (text, code) in [
        (
            "for (let p in v) { Vec.push(mut v, P { x: 2; }); }",
            "O0004",
        ),
        ("for (let mut p in v) { let s: View<Vec<P>> = v; }", "O0004"),
        (
            "let r: View<P> = v[0]; Vec.push(mut v, P { x: 2; }); let y = r.x;",
            "O0004",
        ),
        (
            "let s: Slice<P> = v[0..1]; Vec.clear(mut v); let n = Slice.len(s);",
            "O0004",
        ),
        ("for (let p in v) { let q: P = p; }", "O0010"),
        ("let q = v[0];", "O0010"),
    ] {
        let diagnostics = check_source(types, &body(text));
        assert_eq!(count_code(&diagnostics, code), 1, "{text}: {diagnostics:?}");
    }
    let fine = check_source(
        types,
        &body(
            "let mut total = 0; for (let p in v) { total = total + p.x; } \
             for (let i in 0..Vec.len(v)) { Vec.push(mut v, P { x: 3; }); } \
             for (let mut p in v) { p.x = 0; } v[0].x = 4; let r: View<P> = v[0]; let y = r.x; \
             Vec.push(mut v, P { x: 5; });",
        ),
    );
    assert!(fine.is_empty(), "{fine:?}");
}

// A string literal is a `str` of static text: it borrows
// nothing local, so it may be returned, passed and bound anywhere (02 §07.03).
#[test]
fn accepts_string_literals_as_static_references() {
    let diagnostics = check_source(
        "",
        "let first(a: str): str { return a; }\
         let label(c: bool): str { return if (c) { \"yes\" } else { \"no\" }; }\
         let main(): str { let r = first(\"x\"); let s = \"y\"; let t = label(true); return s; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A choice between string literals is static text too, as each value is
// (02 §07.03); a branch that views a local `String` is not.
#[test]
fn accepts_a_let_bound_to_a_choice_between_string_literals() {
    let diagnostics = check_source(
        "",
        "let main(): str {\
           let n = 7;\
           let a = if (n > 5) { \"big\" } else { \"small\" };\
           let b = if (n > 5) { \"big\" } else { \"small\" };\
           let c = match (n > 5) { true => { \"big\" } false => { \"small\" } };\
           print(a); print(b); print(c);\
           return a;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let viewing = check_source(
        "",
        "let view(s: str): str { return s; }\
         let main() {\
           let n = 7;\
           let owned = String.from(\"big\");\
           let a = if (n > 5) { view(owned) } else { \"small\" };\
           print(a);\
         }",
    );
    assert!(
        viewing.iter().any(|diagnostic| diagnostic.code == "O0004"),
        "{viewing:?}"
    );
}

// A `for` over a view a call returns borrows what the view views, as a `let`
// does (02 §07.04).
#[test]
fn rejects_changing_a_collection_while_iterating_a_returned_view() {
    let diagnostics = check_source(
        "",
        "let view(v: Vec<i32>): View<Vec<i32>> { return v; } \
         let main() { let mut v: Vec<i32> = Vec.new(); \
         for (let x in view(v)) { Vec.push(mut v, 1); } }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A `for` through a `ViewMut` borrows its target for the loop.
#[test]
fn rejects_changing_a_collection_through_the_reference_it_iterates() {
    for source in [
        "let f(mut r: Vec<i32>): unit { for (let x in r) { Vec.clear(r); x = 2; } }",
        "let f(): unit { let mut v: Vec<i32> = Vec.new(); let r: ViewMut<Vec<i32>> = v; \
         for (let x in r) { Vec.clear(r); x = 2; } }",
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            1,
            "{source} {diagnostics:?}"
        );
    }
}

// The loop's borrow of a reference's target, or of a call's source, ends
// with the loop.
#[test]
fn accepts_changing_a_collection_after_iterating_a_reference_or_view() {
    for source in [
        "let f(mut r: Vec<i32>): unit { for (let x in r) { x = 2; } Vec.clear(r); }",
        "let view(v: Vec<i32>): View<Vec<i32>> { return v; } \
         let main() { let mut v: Vec<i32> = Vec.new(); \
         for (let x in view(v)) { let y: i32 = x; } Vec.push(mut v, 1); }",
    ] {
        let diagnostics = check_source("", source);
        assert!(diagnostics.is_empty(), "{source} {diagnostics:?}");
    }
}

// Text sub-slices (02 §07.03): `s[a..b]` is a `str` borrowing `s`.
#[test]
fn rejects_pushing_to_a_string_while_a_sub_slice_is_live() {
    let source = "let f(): usize { let mut s = String.from(\"héllo\"); let t: str = s[0..1];\
           String.push(mut s, \"x\"); return String.len(t); }";
    let diagnostics = check_source("", source);
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_text_sub_slices_of_a_string_and_a_str() {
    let source = "let f(): usize { let mut s = String.from(\"héllo\"); let t: str = s[0..3];\
           let u: str = t[1..3]; let n = String.len(u) + String.len(t); String.push(mut s, \"x\"); return n; }";
    let diagnostics = check_source("", source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// An array literal moves each element into the array (02 §07.03.01).
#[test]
fn rejects_a_string_used_after_it_moved_into_an_array_literal() {
    let diagnostics = check_source(
        "",
        "let main(): usize {\
           let s = String.from(\"a\");\
           let a = [s];\
           let t = s;\
           return Array.len(a);\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_integers_read_after_they_were_copied_into_an_array_literal() {
    let diagnostics = check_source(
        "",
        "let main(): i32 {\
           let n = 4;\
           let a = [n, n];\
           return n + a[0];\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
