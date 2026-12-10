use super::*;

// A box is followed for fields and methods, and so is a reference in it:
// a shared one can't be written through (02 §06.02).
#[test]
fn rejects_writing_through_a_shared_reference_in_a_box() {
    let types = "type Bin = { v: i32; } impl Bin = { let bump(mut this): unit; }";
    let bump = "impl Bin = { let bump(this) { this.v = this.v + 1; } }";
    for body in [
        "let p = Bin { v: 1; }; let rp: View<Bin> = p; let mut b = Box.new(rp); b.v = 2;",
        "let p = Bin { v: 1; }; let rp: View<Bin> = p; let mut b = Box.new(Box.new(rp)); b.v = 2;",
        "let p = Bin { v: 1; }; let rp: View<Bin> = p; let mut b = Box.new(rp); b.bump();",
    ] {
        let diagnostics = check_source(
            types,
            &format!("{bump} @effects(alloc) let main() {{ {body} }}"),
        );
        assert!(
            codes(&diagnostics)
                .iter()
                .all(|code| *code == "T0013" || *code == "T0073")
                && diagnostics.len() == 1
                && diagnostics[0].message.contains("shared reference"),
            "{body}: {diagnostics:?}"
        );
    }
    let diagnostics = check_source(
        types,
        &format!(
            "{bump} @effects(alloc) let main() {{ let mut p = Bin {{ v: 1; }}; \
             let b = Box.new(mut p); b.v = 2; b.bump(); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// An `Rc` reads through like a box, but its value is shared: a write
// through it is the error a write through `&T` gets (02 §06.04).
#[test]
fn rejects_a_write_through_rc() {
    let types = "type Bin = { v: i32; } impl Bin = { let bump(mut this): unit; }";
    let bump = "impl Bin = { let bump(this) { this.v = this.v + 1; } }";
    for body in [
        "let mut r = Rc.new(Bin { v: 1; }); r.v = 2;",
        "let mut r = Rc.new(Bin { v: 1; }); r.bump();",
        "let mut r = Rc.new(Bin { v: 1; }); let m: ViewMut<Rc<Bin>> = r; m.v = 2;",
        "let mut r = Rc.new(Box.new(Bin { v: 1; })); r.v = 2;",
    ] {
        let diagnostics = check_source(
            types,
            &format!("{bump} @effects(alloc) let main() {{ {body} }}"),
        );
        assert!(
            codes(&diagnostics)
                .iter()
                .all(|code| *code == "T0013" || *code == "T0073")
                && diagnostics.len() == 1
                && diagnostics[0].message.contains("shares its value"),
            "{body}: {diagnostics:?}"
        );
    }
    let diagnostics = check_source(
        types,
        &format!(
            "{bump} @effects(alloc) let main(): i32 {{ let r = Rc.new(Bin {{ v: 1; }}); \
             let s = r.clone(); return r.v + s.v + r.v; }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Box`'s allocator is `Global` or `Arena` (02 §06.03): the bound
// `A: Allocator` holds only for them, and neither is built with a literal.
#[test]
fn rejects_a_box_in_a_non_allocator_or_a_literal_allocator() {
    for (body, code) in [
        ("let n = 5; let b = Box.newIn(1, n);", "T0037"),
        ("let f(move b: Box<i32, Bin>) { }", "T0037"),
        ("let a = Arena {};", "T0039"),
        ("let g = Global {};", "T0039"),
    ] {
        let source = if body.starts_with("let f") {
            body.to_owned()
        } else {
            format!("@effects(alloc) let main() {{ {body} }}")
        };
        let diagnostics = check_source(BOX_TYPE, &source);
        assert_eq!(codes(&diagnostics), [code], "{body}: {diagnostics:?}");
    }
}

// `Box<T, A = Global>`, `Arena` and the sealed
// `Allocator` (02 §06.03, §07.06). `Box.new` fills `A` with `Global`; a box is
// read and written through `*b`, and followed for fields and methods.
#[test]
fn accepts_allocator_aware_boxes_read_and_written_through_them() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
         impl Bin = { let get(this): i32; }",
        "impl Bin = { let get(this): i32 { return this.value; } }\
         @effects(alloc) let main(): i32 {\
             let mut b = Box.new(1);\
             b = 2;\
             let g: Box<i32, Global> = Box.new(3);\
             let arena = Arena.new();\
             let c: Box<Bin, Arena> = Box.newIn(Bin { value: 4; }, arena);\
             let mut d = Box.new(Bin { value: 5; });\
             d.value = 6;\
             let tried: Result<Box<i32>, AllocError<i32>> = Box.tryNew(7);\
             let inArena = Box.tryNewIn(8, arena);\
             return b + g + c.value + d.get() + d.value;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_writing_through_a_box_that_is_not_writable() {
    for code in [
        "@effects(alloc) let main() { let b = Box.new(1); b = 2; }",
        "let set(r: Box<i32>) { r = 2; }",
        "@effects(alloc) let main() { let b = Box.new(Bin { value: 1; }); b.value = 2; }",
    ] {
        let diagnostics = check_source("type Bin = { value: i32; }", code);
        assert_eq!(codes(&diagnostics), ["T0013"], "{code}: {diagnostics:?}");
    }
}

// A dereference of any local place is a place,
// so `&**t` reborrows the value of a box behind a reference, and the
// borrow rules still see it.
#[test]
fn accepts_a_borrow_through_a_reference_to_a_box() {
    let diagnostics = check_source(
        "",
        "let get(t: Box<i32>): i32 { let r: View<i32> = t; return r; }\
         let set(mut t: Box<i32>): unit { let r: ViewMut<i32> = t; r = 2; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let conflict = check_source(
        "",
        "let set(mut t: Box<i32>): i32 { let r: ViewMut<i32> = t; let s: View<i32> = t; r = 2; return s; }",
    );
    assert!(has_code(&conflict, "O0004"), "{conflict:?}");
}

/// A global whose initializer reaches the global
/// itself, through functions or methods it calls, is T0072 at the global.
#[test]
fn rejects_a_global_whose_initializer_reaches_itself() {
    for (source, name) in [
        ("let f(): i32 { return A + 1; }\nlet A: i32 = f();\nlet main(): i32 { return A; }", "A"),
        (
            "let g(): i32 { return B; }\nlet f(): i32 { return g() + 1; }\nlet B: i32 = f();\nlet main(): i32 { return B; }",
            "B",
        ),
        ("let C: i32 = D + 1;\nlet D: i32 = C;\nlet main(): i32 { return C; }", "C"),
    ] {
        let checked = TempProject::with_source("typecheck", source).check();
        let found: Vec<_> = checked.diagnostics.iter().filter(|d| d.code == "T0072").collect();
        assert!(
            found.iter().any(|d| d.message.contains(&format!("`{name}`"))),
            "{source}: {:?}",
            checked.diagnostics
        );
    }
}

#[test]
fn rejects_a_global_that_reaches_itself_through_a_method() {
    let project = TempProject::with_files(
        "typecheck",
        "type Counter = { n: i32; } impl Counter = { let next(this): i32; }",
        "impl Counter = { let next(this) { return E + this.n; } }\n\
         let E: i32 = Counter { n: 1; }.next();\n\
         let main(): i32 { return E; }",
    );
    let checked = project.check();
    assert!(
        checked.diagnostics.iter().any(|d| d.code == "T0072"),
        "{:?}",
        checked.diagnostics
    );
}

#[test]
fn accepts_globals_that_read_other_globals_through_calls() {
    let checked = TempProject::with_source(
        "typecheck",
        "let A: i32 = 2;\nlet f(): i32 { return A + 1; }\nlet B: i32 = f();\n\
         let g(): i32 { return B; }\nlet main(): i32 { return g(); }",
    )
    .check();
    assert!(
        !checked.diagnostics.iter().any(|d| d.code == "T0072"),
        "{:?}",
        checked.diagnostics
    );
}

// `Cell<T>` holds only a `Copy` value: `get` copies it out (02 §06.04).
#[test]
fn rejects_a_cell_of_a_type_that_is_not_copy() {
    let diagnostics = check_source(
        "",
        "@effects(alloc) let main() { let c = Cell.new(Box.new(1)); }",
    );
    assert!(
        !diagnostics.is_empty() && diagnostics.iter().all(|d| d.message.contains("Copy")),
        "{diagnostics:?}"
    );
}
