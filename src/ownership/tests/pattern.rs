use super::*;

// Matching a view binds views; `mut` binds a writable part (02 §06.01.06).
#[test]
fn accepts_views_that_end_before_the_place_is_written() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let read(b: Bin): i32 { return b.value; }\
         let main() { let mut b = Bin { value: 1; };\
             let v: View<Bin> = b; read(v);\
             let m: ViewMut<Bin> = b; m.value = 2;\
             b.value = 3; read(b); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A binding in a matched view's payload views only its field.
fn payload_borrows(inner: &str) -> Vec<Diagnostic> {
    check_source(
        "type Bin = { value: i32; } type Shape = | Circle { radius: Bin; width: Bin } | Empty;",
        &format!(
            "let read(value: Bin): i32 {{ return value.value; }}\
         let main() {{ let mut s: Shape = Shape.Circle {{ radius: Bin {{ value: 1 }}; width: Bin {{ value: 2 }}; }};\
             let v: View<Shape> = s;\
             match (v) {{\
                 Circle {{ radius: r, width: _ }} => {{\
                     match (s) {{ {inner} => {{ m.value = 3; }} Empty => {{}} }};\
                     read(r);\
                 }}\
                 Empty => {{}}\
             }}; }}"
        ),
    )
}

#[test]
fn rejects_a_write_to_a_payload_field_a_ref_binding_holds() {
    let diagnostics = payload_borrows("Circle { radius: mut m, width: _ }");
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_write_to_another_payload_field_while_a_view_of_the_whole_lives() {
    // `v` views all of `s`, and `r` is part of `v` (02 §06.01.06).
    let diagnostics = payload_borrows("Circle { radius: _, width: mut m }");
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_write_through_a_view_mut_scrutinee_while_a_binding_views_it() {
    let diagnostics = check_source(
        "type Bin = { value: i32; } type Shape = | Circle { radius: Bin; width: Bin } | Empty;",
        "let read(value: Bin): i32 { return value.value; }\
         let main() { let mut s: Shape = Shape.Circle { radius: Bin { value: 1 }; width: Bin { value: 2 }; };\
             let p: ViewMut<Shape> = s;\
             match (p) {\
                 Circle { radius: r, width: _ } => { p = Shape.Empty; read(r); }\
                 Empty => {}\
             }; }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_moving_a_payload_field_out_of_a_scrutinee_twice() {
    let diagnostics = payload_moves(
        "match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };\
         match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_using_a_scrutinee_after_an_arm_moved_its_payload() {
    let diagnostics = payload_moves(
        "match (h) { Full { bin: kept, n: _ } => { take(move kept); } Empty => {} };\
         let again = h;",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_moving_a_payload_field_out_through_a_reference() {
    let diagnostics = payload_moves(
        "let p: View<Holder> = h;\
         match (p) { Full { bin, n: _ } => { take(move bin); } Empty => {} };",
    );
    assert_eq!(count_code(&diagnostics, "O0010"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_matching_a_scrutinee_again_after_an_arm_moved_one_field() {
    let diagnostics = payload_moves(
        "match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };\
         match (h) { Full { bin: _, n } => { let m = n; } Empty => {} };",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_ref_binding_of_a_field_an_earlier_arm_moved() {
    let diagnostics = payload_moves(
        "match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };\
         let v: View<Holder> = h; match (v) { Full { bin: b, n: _ } => { read(b); } Empty => {} };",
    );
    // As a view of `h.bin` after the move would be: one use of a moved
    // value, reported once (02 §06.01.03 rule 9).
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
    assert_eq!(count_code(&diagnostics, "O0004"), 0, "{diagnostics:?}");
}

#[test]
fn rejects_binding_a_whole_payload_or_moving_in_a_loop_after_a_field_moved() {
    let whole = payload_moves(
        "match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };\
         match (h) { Full f => { let g = f; } Empty => {} };",
    );
    assert_eq!(count_code(&whole, "O0001"), 1, "{whole:?}");
    let looped = payload_moves(
        "let mut i = 0; while (i < 2) {\
             match (h) { Full { bin, n: _ } => { take(move bin); } Empty => {} };\
             i = i + 1; }",
    );
    assert_eq!(count_code(&looped, "O0001"), 1, "{looped:?}");
}
