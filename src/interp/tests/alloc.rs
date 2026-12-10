use super::*;

// A box owns one heap value (02 §07.06). `*b` reads and
// writes it, a field or method is reached through it, and `let x = *b;`
// moves the value out.
#[test]
fn accepts_boxes_read_written_and_moved_out_of() {
    let got = returns(
        "type Bin = { value: i32; } impl Bin = { let get(this): i32; }",
        "impl Bin = { let get(this) { return this.value; } }\
         @effects(alloc) let main(): i32 {\
           let mut b = Box.new(1);\
           b = b + 1;\
           let mut c = Box.new(Bin { value: 10; });\
           c.value = c.value + b;\
           let arena = Arena.new();\
           let d = Box.newIn(Bin { value: 100; }, arena);\
           let moved: Bin = c;\
           return moved.value + d.get();\
         }",
    );
    assert_eq!(got, "112", "2 + 10 + 100 {got:?}");
}

// Dropping a box destroys its value, then frees it; a box in an arena
// destroys its value and frees nothing, the arena frees it all (02 §06.03).
#[test]
fn accepts_boxed_values_destroyed_with_their_box() {
    let (outcome, log) = drops(
        "",
        "@effects(alloc) let main(): i32 {\
           let arena = Arena.new();\
           let a = Box.new(Guard { id: 1; });\
           let b = Box.newIn(Guard { id: 2; }, arena);\
           let c = Box.new(Guard { id: 3; });\
           let taken: Guard = c;\
           return 0;\
         }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    assert_eq!(
        log,
        ["Guard { id: 3 }", "Guard { id: 2 }", "Guard { id: 1 }"],
        "{log:?}"
    );
}

// `*` and field access work on a box that is not in a place: it is a
// temporary, freed at the end of its statement (02 §06.02).
#[test]
fn accepts_dereferencing_a_temporary_box() {
    let got = returns(
        "type Bin = { value: i32; }",
        "@effects(alloc) let make(): Box<i32> { return Box.new(3); }\
         @effects(alloc) let main(): i32 {\
           let v: i32 = Box.new(5);\
           let x = Box.new(Bin { value: 1; }).value;\
           return v + x + make();\
         }",
    );
    assert_eq!(got, "9", "5 + 1 + 3 {got:?}");
    // Each temporary is freed before the next statement allocates.
    let freed = run_with_budget(
        "",
        "@effects(alloc) let main(): i32 { let v: i32 = Box.new(5); let w: i32 = Box.new(6); return v + w; }",
        1,
    );
    assert_eq!(freed.outcome, Outcome::Returned("11".into()), "{freed:?}");
}

#[test]
fn accepts_equality_of_boxes_and_vectors() {
    let got = returns(
        "",
        "@effects(alloc) let main(): i32 { \
             let a = Box.new(3); let b = Box.new(3); let c = Box.new(4); \
             let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2); \
             let mut w: Vec<i32> = Vec.new(); Vec.push(mut w, 1); Vec.push(mut w, 2); \
             let mut x: Vec<i32> = Vec.new(); Vec.push(mut x, 1); \
             let mut n = 0; \
             if (a == b) { n = n + 1; } \
             if (a != c) { n = n + 10; } \
             if (v == w) { n = n + 100; } \
             if (v != x) { n = n + 1000; } \
             return n; \
         }",
    );
    assert_eq!(got, "1111", "{got:?}");
}
