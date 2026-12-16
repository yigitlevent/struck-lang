//! Argument marks, the borrow at a call and the read through a reference
//! (02 §06.01.06), run.

use super::*;

const POINT: &str = "type P = { v: i32; }";

#[test]
fn accepts_a_mut_argument_that_the_call_changes() {
    let got = returns(
        POINT,
        "let bump(mut p: P) { p.v = p.v + 1; }\
         let main(): i32 { let mut b = P { v: 1; }; bump(mut b); bump(mut b); return b.v; }",
    );
    assert_eq!(got, "3", "each call changes `b` {got:?}");
}

#[test]
fn accepts_a_place_given_to_a_read_parameter() {
    let got = returns(
        POINT,
        "let read(p: P): i32 { return p.v * 10; }\
         let main(): i32 { let b = P { v: 4; }; return read(b) + b.v; }",
    );
    assert_eq!(got, "44", "`b` is borrowed, not moved {got:?}");
}

#[test]
fn accepts_reading_and_writing_through_a_reference_without_a_star() {
    let got = returns(
        "",
        "let scale(mut x: i32, by: i32) { x = x * by + 1; }\
         let main(): i32 { let mut a = 3; let k = 4; scale(mut a, k); return a; }",
    );
    assert_eq!(got, "13", "3 * 4 + 1 {got:?}");
}

#[test]
fn accepts_a_move_argument() {
    let got = returns(
        POINT,
        "let take(move p: P): i32 { return p.v; }\
         let main(): i32 { let b = P { v: 7; }; return take(move b); }",
    );
    assert_eq!(got, "7", "{got:?}");
}

#[test]
fn accepts_a_mut_pattern_that_changes_a_part() {
    let got = returns(
        POINT,
        "let bumpSome(mut o: Option<P>): i32 {\
           return match (o) { Some { value: mut p } => { p.v = p.v + 1; 1 } None => { 0 } };\
         }\
         let main(): i32 {\
           let mut o = Option.Some { value: P { v: 1; }; };\
           bumpSome(mut o);\
           return match (o) { Some { value } => { value.v } None => { 0 } };\
         }",
    );
    assert_eq!(got, "2", "the arm changes the payload in place {got:?}");
}

/// The example of 02 §06.01.06: marks, a `mut` pattern in a `for`, and
/// reads and writes with no `*`.
#[test]
fn accepts_the_advance_example_with_no_reference_expression() {
    let got = returns(
        "",
        "let advance(mut values: Slice<f64>, rates: Slice<f64>, dt: f64) {\
           for (let (mut value, rate) in Slice.zipMut(mut values, rates)) {\
             value = value + rate * dt;\
           }\
         }\
         let main(): i32 {\
           let mut x: Vec<f64> = Vec.new(); Vec.push(mut x, 1.0); Vec.push(mut x, 2.0);\
           let mut v: Vec<f64> = Vec.new(); Vec.push(mut v, 10.0); Vec.push(mut v, 20.0);\
           advance(mut x, v, 0.5);\
           return if (x[0] == 6.0 && x[1] == 12.0) { 1 } else { 0 };\
         }",
    );
    assert_eq!(got, "1", "1 + 10 * 0.5 and 2 + 20 * 0.5: {got}");
}

/// The coercions through the borrow at a call (02 §06.01.06): a `String` read
/// as a `str`, a `Vec` as a `Slice`, a `Box<T>` as a `T`.
#[test]
fn accepts_owned_values_read_as_their_views() {
    let got = returns(
        POINT,
        "let size(s: str): usize { return String.len(s); }\
         let count(values: Slice<i32>): usize { return Slice.len(values); }\
         let read(p: P): i32 { return p.v; }\
         let main(): i32 {\
           let text = String.from(\"four\");\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2);\
           let boxed = Box.new(P { v: 5; });\
           let n = size(text) + count(v);\
           return if (n == 6) { read(boxed) } else { 0 };\
         }",
    );
    assert_eq!(got, "5", "{got:?}");
}

/// A `let` from an owned place that is read again views the place
/// (02 §06.01.04 "A `let` from a place").
#[test]
fn accepts_a_let_that_views_an_owned_place() {
    let got = returns(
        "type Entry = { name: String; id: i32; }",
        "let lengths(move e: Entry): usize {\
           let name = e.name;\
           return String.len(name) + String.len(e.name);\
         }\
         let main(): i32 {\
           let e = Entry { name: String.from(\"ab\"); id: 1; };\
           return if (lengths(move e) == 4) { 1 } else { 0 };\
         }",
    );
    assert_eq!(got, "1", "both reads see \"ab\": {got:?}");
}

/// A `mut` parameter given on with `mut`, or to a read parameter, is lent
/// again and usable after (02 §06.01.06 "Lending at a call").
#[test]
fn accepts_a_reference_lent_on_and_used_again() {
    let got = returns(
        POINT,
        "let bump(mut p: P) { p.v = p.v + 1; }\
         let read(p: P): i32 { return p.v; }\
         let twice(mut p: P): i32 { bump(mut p); bump(mut p); return read(p) + read(p); }\
         let main(): i32 { let mut b = P { v: 1; }; return twice(mut b); }",
    );
    assert_eq!(got, "6", "`p` is lent twice, then read twice {got:?}");
}

/// A view of a `Box<T>` is read as a view of its value (02 §06.01.06).
#[test]
fn accepts_a_view_of_a_box_read_as_a_view_of_its_value() {
    let got = returns(
        "type P = { v: i32; } type Holder = { inner: Box<P>; }",
        "let read(p: P): i32 { return p.v; }\
         let through(h: Holder): i32 { let inner = h.inner; return read(inner); }\
         let main(): i32 { let h = Holder { inner: Box.new(P { v: 7; }); }; return through(h); }",
    );
    assert_eq!(got, "7", "{got:?}");
}

/// A binding in a pattern matched through a reference views its part
/// (02 §06.01.06 "`for` bindings and patterns").
#[test]
fn accepts_a_pattern_that_views_a_part_through_a_reference() {
    let got = returns(
        "",
        "let size(o: Option<String>): usize {\
           return match (o) { Option.Some { value } => { String.len(value) } Option.None => { 0 } };\
         }\
         let main(): i32 {\
           let o = Option.Some { value: String.from(\"abc\") };\
           return if (size(o) == 3 && size(o) == 3) { 1 } else { 0 };\
         }",
    );
    assert_eq!(got, "1", "the payload is viewed, not moved {got:?}");
}

/// A `for` over a place lends it: `let mut` writes the elements in place
/// (02 §06.01.06 "`for` bindings and patterns").
#[test]
fn accepts_a_for_loop_that_writes_its_elements() {
    let got = returns(
        "",
        "let main(): i32 {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); Vec.push(mut v, 2);\
           for (let mut x in v) { x = x * 10; }\
           let mut sum = 0;\
           for (let x in v) { sum = sum + x; }\
           return sum;\
         }",
    );
    assert_eq!(got, "30", "both elements written in place {got:?}");
}

/// A sub-slice given to a read parameter is borrowed, and a literal
/// compares with what a reference reads (02 §06.01.06).
#[test]
fn accepts_a_sub_slice_argument_and_a_literal_compared_with_a_reference() {
    let got = returns(
        "",
        "let count(s: str): usize { return String.len(s); }\
         let ten(b: u8): bool { return b == 10; }\
         let main(): i32 {\
           let text = String.from(\"hello\");\
           let n: u8 = 10;\
           return if (count(text[1..3]) == 2 && ten(n)) { 1 } else { 0 };\
         }",
    );
    assert_eq!(got, "1", "{got:?}");
}

// A field of the view a call returns is read in place: an `is` on it
// leaves the value where it is, so a second call finds it (02 §06.01.06).
#[test]
fn accepts_testing_a_field_of_a_returned_view_twice() {
    let got = returns(
        "type K = | Word { text: String } | End;\n\
         type T = { kind: K; }",
        "let first(v: Vec<T>): View<T> { return v[0]; }\n\
         let isWord(v: Vec<T>): bool { return first(v).kind is .Word { text: found } && String.len(found) > 0; }\n\
         let main(): bool {\n\
           let v: Vec<T> = Vec.from([T { kind: K.Word { text: String.from(\"a\") } }]);\n\
           let once = isWord(v);\n\
           return once && isWord(v);\n\
         }",
    );
    assert!(got == "true", "both tests see the word: {got}");
}

// A method that takes `mut this` and assigns the whole of `this` writes
// through the view, so the caller's value changes (02 §06.01.06).
#[test]
fn accepts_assigning_the_whole_of_a_mut_receiver() {
    let got = returns(
        "type Bits = nominal u8;\nimpl Bits = { when Copy; let add(mut this, bit: u8): unit; }",
        "impl Bits = { let add(mut this, bit: u8): unit { this = Bits.from(u8.from(this) | bit); } }\n\
         let main(): u8 { let mut b = Bits.from(1u8); b.add(4u8); return u8.from(b); }",
    );
    assert!(got == "5", "the caller sees both bits: {got}");
}
