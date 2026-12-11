use super::*;

// A record compares field by field and clones each field (01 §05.04.07).
#[test]
fn accepts_a_derived_record_eq_cmp_and_clone() {
    let got = returns(
        "type Offer = { market: u32; tonnes: f64; }",
        "let main(): String {\
           let a = Offer { market: 3; tonnes: 1.5; };\
           let b = Offer { market: 3; tonnes: 2.0; };\
           let twin = a.clone();\
           let same = a == twin;\
           let before = a < b;\
           return \"{same} {before}\";\
         }",
    );
    assert_eq!(got, "\"true true\"", "eq and cmp {got:?}");
}

// A record shows its name and fields; a text part is quoted.
#[test]
fn accepts_a_derived_record_show() {
    let got = returns(
        "type Person = { name: String; initial: char; age: u8; }",
        "let main(): String {\
           let p = Person { name: String.from(\"Ada \\\"J\\\"\"); initial: 'A'; age: 36; };\
           return \"{p}\";\
         }",
    );
    // The returned `String` is rendered quoted, so its quotes are escaped
    // once more.
    let expected = r#""Person { name: \"Ada \\\"J\\\"\", initial: 'A', age: 36 }""#;
    assert_eq!(got, expected, "a record's text {got:?}");
}

// Variants order by declaration; a variant without fields shows its name.
#[test]
fn accepts_derived_union_order_and_show() {
    let got = returns(
        "type Shape = | Circle { radius: f64 } | Dot;",
        "let main(): String {\
           let c: Shape = Shape.Circle { radius: 1.5; };\
           let d: Shape = Shape.Dot;\
           let before = c < d;\
           return \"{c} {d} {before}\";\
         }",
    );
    assert_eq!(
        got, "\"Circle { radius: 1.5 } Dot true\"",
        "variants {got:?}"
    );
}

// A tuple compares, clones and shows element by element.
#[test]
fn accepts_derived_tuple_methods() {
    let got = returns(
        "",
        "let main(): String {\
           let low = (1, 2.5);\
           let high = (1, 3.0);\
           let text = (1, 'x', \"a\");\
           let same = text == text.clone();\
           let before = low < high;\
           return \"{low} {text} {before} {same}\";\
         }",
    );
    assert_eq!(
        got, "\"(1, 2.5) (1, 'x', \\\"a\\\") true true\"",
        "tuples {got:?}"
    );
}
