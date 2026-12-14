use super::*;

#[test]
fn rejects_records_that_refer_to_themselves_through_a_reference() {
    let diagnostics = check_source("type L = { v: i32; next: View<L>; }", "");
    assert_eq!(codes(&diagnostics), ["T0024"], "{diagnostics:?}");
}

#[test]
fn accepts_records_that_only_use_a_cyclic_record() {
    let diagnostics = check_source("type L = { next: L; } type User = { list: L; }", "");
    assert_eq!(codes(&diagnostics), ["T0030"], "{diagnostics:?}");
}

// A type argument a type holds by value is stored by value too: `Option`,
// a tuple and `Array` hold theirs inline, `Box` and `Vec` on the heap
// (01 §05.03).
#[test]
fn rejects_records_that_hold_themselves_through_a_type_argument() {
    for fields in [
        "next: Option<L>;",
        "pair: (L, i32);",
        "two: Array<L, 2>;",
        "nested: Option<Option<L>>;",
        "either: Result<i32, L>;",
    ] {
        let diagnostics = check_source(&format!("type L = {{ v: i32; {fields} }}"), "");
        assert_eq!(codes(&diagnostics), ["T0030"], "{fields} {diagnostics:?}");
    }
}

#[test]
fn accepts_records_that_hold_themselves_on_the_heap() {
    for fields in [
        "next: Option<Box<L>>;",
        "children: Vec<L>;",
        "shared: Option<Rc<L>>;",
    ] {
        let diagnostics = check_source(&format!("type L = {{ v: i32; {fields} }}"), "");
        assert!(diagnostics.is_empty(), "{fields} {diagnostics:?}");
    }
}

#[test]
fn accepts_writing_a_field_through_a_mutable_reference_parameter() {
    let diagnostics = check_source(BOX_TYPE, "let f(mut x: Bin): i32 { x.v = 2; return 0; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_writing_a_field_through_a_mutable_reference_local() {
    // `x`'s borrow ends at its last use, so `b` can be read after it.
    let diagnostics = check_source(
        BOX_TYPE,
        "let g(): i32 { let mut b = Bin { v: 1; }; let x: ViewMut<Bin> = b; x.v = 2; return b.v; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_writing_a_field_through_a_shared_reference() {
    let diagnostics = check_source(BOX_TYPE, "let f(x: Bin): i32 { x.v = 2; return 0; }");
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("`x` is a shared reference"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_naming_the_binding_that_is_not_declared_mut() {
    let diagnostics = check_source(
        BOX_TYPE,
        "let f(): i32 { let b = Bin { v: 1; }; b.v = 2; return b.v; }",
    );
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("`b` is not declared `mut`"),
        "{diagnostics:?}"
    );
}

// A reference in a record field and a module-level
// borrow are rules of the language (02 §06.01), not missing features: the
// message says the rule.
#[test]
fn rejects_a_reference_field_or_module_level_borrow_by_its_rule() {
    let cases = [
        (
            "type Holder = { item: View<i32>; }",
            "",
            "a record field or a table column cannot hold a view",
        ),
        (
            "",
            "let BASE = 1; let SHARED: View<i32> = BASE;",
            "a module-level binding cannot hold a view",
        ),
    ];
    for (types, source, message) in cases {
        let diagnostics = TempProject::with_files("typecheck", types, source)
            .check()
            .diagnostics;
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "T0024" && d.message.starts_with(message)),
            "{message}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_borrow_of_a_mutable_global() {
    let diagnostics = check_source(
        "",
        "let mut count = 1; let read(n: i32): i32 { return n; } let main(): i32 { let r: View<i32> = count; return read(r); }",
    );
    assert!(has_code(&diagnostics, "T0073"), "{diagnostics:?}");
}

#[test]
fn rejects_a_mutable_borrow_of_a_global() {
    let diagnostics = check_source(
        "",
        "let COUNT = 1; let bump(mut n: i32): unit { n = n + 1; } let main(): unit { let r: ViewMut<i32> = COUNT; bump(mut r); }",
    );
    assert!(has_code(&diagnostics, "T0073"), "{diagnostics:?}");
}

// A global may be borrowed inside a function, but a module-level binding
// still can't hold the borrow (02 §06.01.01).
#[test]
fn rejects_a_module_level_binding_that_borrows_a_global() {
    let diagnostics = check_source(
        "",
        "let X = 5; let R: View<i32> = X; let main(): i32 { return R; }",
    );
    assert!(has_code(&diagnostics, "T0024"), "{diagnostics:?}");
}

// A closure holds the views it captures, and only those (02 §06.01.01
// rule 5): one that copies or moves its captures may be a
// user type's type argument.
#[test]
fn accepts_a_closure_without_views_as_a_user_type_argument() {
    for body in [
        "let h = Holder { f: move (x: usize) => { return x * 10; } }; return (h.f)(2);",
        "let v: Vec<i32> = Vec.new(); let h = Holder { f: () => { return Vec.len(v); } }; return (h.f)();",
        "let n: usize = 3; let c = () => { return n; }; let h = Holder { f: c }; return (h.f)();",
    ] {
        let diagnostics = check_source(
            "type Holder<F> = { f: F; }",
            &format!("let main(): usize {{ {body} }}"),
        );
        assert!(diagnostics.is_empty(), "{body}: {diagnostics:?}");
    }
}

#[test]
fn rejects_a_closure_that_holds_a_view_as_a_user_type_argument() {
    for source in [
        "let count(v: Vec<i32>): usize { let h = Holder { f: () => { return Vec.len(v); } }; return (h.f)(); }",
        "let main(): usize { let v: Vec<i32> = Vec.new(); let c = () => { return Vec.len(v); }; let h = Holder { f: c }; return (h.f)(); }",
    ] {
        let diagnostics = check_source("type Holder<F> = { f: F; }", source);
        assert!(has_code(&diagnostics, "T0024"), "{source}: {diagnostics:?}");
    }
}

// 02 §06.01.07 rule 2: a choice between a view of a `Copy` value and a
// value has the value's type, and the view branch is read.
#[test]
fn accepts_branches_that_mix_a_view_with_its_value() {
    let diagnostics = check_source(
        "",
        "let main(): i32 { let mut scores: Vec<i32> = Vec.new(); Vec.push(mut scores, 12); \
         let found = match (Vec.get(scores, 5)) { Option.Some { value } => { value } Option.None => { -1 } }; \
         let other = match (Vec.get(scores, 0)) { Option.None => { -1 } Option.Some { value } => { value } }; \
         let mut t = found + other; \
         for (let s in scores) { let b = if (t > 0) { s } else { 3 }; let c = if (t > 0) { s } else { 4 }; t = t + b + c; } \
         return t; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A view of a value that isn't `Copy` can't be read as the value.
#[test]
fn rejects_branches_that_mix_a_view_of_a_string_with_a_string() {
    let diagnostics = check_source(
        "",
        "let main(): usize { let mut names: Vec<String> = Vec.new(); Vec.push(mut names, String.from(\"a\")); \
         let mut n = 0usize; \
         for (let s in names) { let pick = if (n > 0) { s } else { String.from(\"b\") }; n = n + String.len(pick); } \
         return n; }",
    );
    assert!(
        diagnostics.len() == 1
            && diagnostics[0].code == "T0002"
            && diagnostics[0].message.contains("clone"),
        "{diagnostics:?}"
    );
}
