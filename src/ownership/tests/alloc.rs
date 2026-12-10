use super::*;

// Allocation and dynamic dispatch are separate facts (03 §09.01).
#[test]
fn accepts_reporting_box_allocation_and_dynamic_calls_as_separate_facts() {
    let project = temp_project(
        "type Bin = { value: i32; }",
 "@effects(alloc) let make(): Box<dyn Fn(i32) -> i32> { return Box.new((x: i32) => { return x + 1; }); }\
         @effects(alloc) let main(): i32 { let f = make(); return f(1); }",
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let count = |operation| {
        output
            .safety_facts
            .iter()
            .filter(|fact| fact.operation == operation)
            .count()
    };
    assert_eq!(count(crate::safety::SafetyOperation::Allocate), 1);
    assert_eq!(count(crate::safety::SafetyOperation::DynamicCall), 1);
}

// A box owns its value (02 §07.06.02). `let x: Bin = b;` moves the
// value out and frees the box, so `b` is moved; a `Copy` value is copied.
#[test]
fn rejects_using_a_box_after_moving_its_value_out() {
    let types = "type Bin = { value: i32; }";
    for body in [
        "let b = Box.new(Bin { value: 1; }); let x: Bin = b; return b.value;",
        "let b = Box.new(Bin { value: 1; }); let x: Bin = b; let y: Bin = b; return 0;",
        "let mut b = Box.new(Bin { value: 1; }); let x: Bin = b; b = Bin { value: 2; }; return 0;",
    ] {
        let diagnostics = check_source(
            types,
            &format!("@effects(alloc) let main(): i32 {{ {body} }}"),
        );
        assert_eq!(
            count_code(&diagnostics, "O0001"),
            1,
            "{body}: {diagnostics:?}"
        );
    }
    let copied = check_source(
        types,
        "@effects(alloc) let main(): i32 { let mut b = Box.new(1); let x: i32 = b; b = x + 1; return b; }",
    );
    assert!(copied.is_empty(), "{copied:?}");
}

// A box made with `Box.newIn(x, &arena)` borrows the arena (02 §06.03): it
// can't outlive it, and the arena can't move while the box exists.
#[test]
fn rejects_an_arena_box_outliving_its_arena() {
    let types = "type Bin = { value: i32; }";
    let source = "let consume(move arena: Arena) { }";
    for (body, code) in [
        (
            "@effects(alloc) let make(): Box<Bin, Arena> { let arena = Arena.new(); return Box.newIn(Bin { value: 1; }, arena); }",
            "O0005",
        ),
        (
            "@effects(alloc) let make(): Box<Bin, Arena> { let arena = Arena.new(); let b = Box.newIn(Bin { value: 1; }, arena); return b; }",
            "O0005",
        ),
        (
            "@effects(alloc) let main(): i32 { let arena = Arena.new(); let b = Box.newIn(Bin { value: 1; }, arena); consume(move arena); return b.value; }",
            "O0004",
        ),
        (
            "@effects(alloc) let main() { let arena = Arena.new(); let b = Box.newIn(Bin { value: 1; }, arena); consume(move arena); }",
            "O0004",
        ),
        // A box built in a branch holds the borrow too.
        (
            "@effects(alloc) let main(): i32 { let arena = Arena.new(); \
             let b = if (true) { Box.newIn(Bin { value: 1; }, arena) } else { Box.newIn(Bin { value: 2; }, arena) }; \
             consume(move arena); return b.value; }",
            "O0004",
        ),
        (
            "@effects(alloc) let main(): i32 { let arena = Arena.new(); \
             let b = true ? Box.newIn(Bin { value: 1; }, arena) : Box.newIn(Bin { value: 2; }, arena); \
             consume(move arena); return b.value; }",
            "O0004",
        ),
        (
            "let keep(move b: Box<Bin, Arena>) { }\
             @effects(alloc) let main() { let arena = Arena.new(); let b = Box.newIn(Bin { value: 1; }, arena); keep(move b); }",
            "O0005",
        ),
    ] {
        let diagnostics = check_source(types, &format!("{source} {body}"));
        assert_eq!(count_code(&diagnostics, code), 1, "{body}: {diagnostics:?}");
    }
    let scoped = check_source(
        types,
        &format!(
            "{source} @effects(alloc) let main(): i32 {{ let arena = Arena.new(); \
             let b = Box.newIn(Bin {{ value: 1; }}, arena); let v = b.value; \
             let t = Box.tryNewIn(2, arena); return v; }}\
             @effects(alloc) let make(arena: Arena): Box<Bin, Arena> {{ \
             return Box.newIn(Bin {{ value: 1; }}, arena); }}"
        ),
    );
    assert!(scoped.is_empty(), "{scoped:?}");
}

#[test]
fn rejects_a_vec_in_an_arena_outliving_it() {
    let source = "let consume(move arena: Arena) { }";
    for (body, code) in [
        (
            "@effects(alloc) let make(): Vec<i32, Arena> { let arena = Arena.new(); return Vec.newIn(arena); }",
            "O0005",
        ),
        (
            "@effects(alloc) let make(): Vec<i32, Arena> { let arena = Arena.new(); let v = Vec.newIn(arena); return v; }",
            "O0005",
        ),
        (
            "@effects(alloc) let main(): usize { let arena = Arena.new(); let v: Vec<i32, Arena> = Vec.newIn(arena); consume(move arena); return Vec.len(v); }",
            "O0004",
        ),
        (
            "@effects(alloc) let make(): String<Arena> { let arena = Arena.new(); return String.newIn(arena); }",
            "O0005",
        ),
    ] {
        let diagnostics = check_source("", &format!("{source} {body}"));
        assert_eq!(count_code(&diagnostics, code), 1, "{body}: {diagnostics:?}");
        if code == "O0005" {
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.message.contains("` in an `Arena`") && !d.message.contains("box")),
                "names the collection: {diagnostics:?}"
            );
        }
    }
    let scoped = check_source(
        "",
        "@effects(alloc) let main(): usize { let arena = Arena.new(); \
         let mut v: Vec<i32, Arena> = Vec.newIn(arena); Vec.push(mut v, 1); return Vec.len(v); }",
    );
    assert!(scoped.is_empty(), "{scoped:?}");
}

// A re-pointed box holds its new source: moving it while the box is used
// is rejected.
#[test]
fn rejects_moving_the_source_a_repointed_box_holds() {
    let diagnostics = check_source(
        P,
        "let take(move p: P) { } \
         @effects(alloc) let main(): i32 { let p = P { x: 1; }; let q = P { x: 2; }; \
         let mut b: Box<View<P>> = Box.new(p); b = q; take(move q); return b.x; }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .all(|d| !d.message.contains("only a reference local")),
        "the box is re-pointed, not rejected: {diagnostics:?}"
    );
}
