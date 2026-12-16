//! Derived `clone`, `eq`, `hash`, `cmp` and `show` (01 §05.04.07), natively and
//! interpreted.

use super::{prints_project, returns_project};

const OFFER: &str = "type Offer = { market: u32; material: u16; tonnes: f64; }\
                     type Ledger = { owner: String; first: Offer; }";

// A record compares field by field, clones its `String`, and shows its
// text part quoted.
#[test]
fn accepts_a_derived_record() {
    prints_project(
        OFFER,
        "let main(): i32 {\
           let a = Offer { market: 3; material: 7; tonnes: 1.5; };\
           let b = Offer { market: 3; material: 8; tonnes: 0.5; };\
           let ledger = Ledger { owner: String.from(\"Ada, \\\"Jr\\\"\\n\"); first: a.clone(); };\
           let twin = ledger.clone();\
           let same = ledger == twin;\
           let before = a < b;\
           let after = a >= b;\
           let line1 = \"{twin}\"; print(line1);\
           let line2 = \"{same} {before} {after}\"; print(line2);\
           return 0;\
         }",
        &[
            "Ledger { owner: \"Ada, \\\"Jr\\\"\\n\", first: Offer { market: 3, material: 7, tonnes: 1.5 } }",
            "true true false",
        ],
    );
}

// A box of a `Clone` value clones into a new box, so a record with a boxed
// field derives `Clone`: a tree clones whole, and the clone is its own
// (02 §07.03).
#[test]
fn accepts_a_cloned_box_and_a_tree_that_holds_one() {
    prints_project(
        "type Node = { value: i32; next: Option<Box<Node>>; }",
        "let main(): i32 {\
           let inner = Node { value: 2; next: Option.None };\
           let tree = Node { value: 1; next: Option.Some(Box.new(move inner)) };\
           let mut copied = tree.clone();\
           copied.value = 5;\
           let boxed = Box.new(String.from(\"text\"));\
           let twin = boxed.clone();\
           let line = \"{tree} {copied} {twin}\"; print(line);\
           return 0;\
         }",
        &[
            "Node { value: 1, next: Some { value: Node { value: 2, next: None } } } \
           Node { value: 5, next: Some { value: Node { value: 2, next: None } } } text",
        ],
    );
}

// A box orders as its value, so a recursive type through a box derives
// `Ord` and keys an ordered set (02 §07.06.02).
#[test]
fn accepts_an_ordered_box_and_a_tree_that_holds_one() {
    prints_project(
        "type Tree = | Leaf { n: i32 } | Node { inner: Box<Tree> }",
        "let main(): i32 {\
           let mut set: OrderedSet<Tree> = OrderedSet.new();\
           let _ = OrderedSet.insert(mut set, Tree.Node { inner: Box.new(Tree.Leaf { n: 2 }) });\
           let _ = OrderedSet.insert(mut set, Tree.Node { inner: Box.new(Tree.Leaf { n: 1 }) });\
           let _ = OrderedSet.insert(mut set, Tree.Leaf { n: 9 });\
           for (let tree in OrderedSet.items(set)) { print(\"{tree}\"); }\
           let a = Box.new(3);\
           let b = Box.new(4);\
           print(\"{a < b}\");\
           return 0;\
         }",
        &[
            "Leaf { n: 9 }",
            "Node { inner: Leaf { n: 1 } }",
            "Node { inner: Leaf { n: 2 } }",
            "true",
        ],
    );
}

// `bool` orders `false` before `true`, so a record with a `bool` field
// derives `Ord` (01 §05.04.02).
#[test]
fn accepts_ordered_bools_and_a_record_that_holds_one() {
    prints_project(
        "type Flag = { on: bool; n: i32; }",
        "let main(): i32 {\
           let mut set: OrderedSet<Flag> = OrderedSet.new();\
           let _ = OrderedSet.insert(mut set, Flag { on: true; n: 1; });\
           let _ = OrderedSet.insert(mut set, Flag { on: false; n: 2; });\
           for (let flag in OrderedSet.items(set)) { print(\"{flag}\"); }\
           let a = false;\
           let b = true;\
           print(\"{a < b} {b <= a} {b.cmp(a)}\");\
           return 0;\
         }",
        &[
            "Flag { on: false, n: 2 }",
            "Flag { on: true, n: 1 }",
            "true false Greater",
        ],
    );
}

// Variants compare in declaration order; a variant without fields shows
// its name alone; `Option` derives too.
#[test]
fn accepts_a_derived_union() {
    prints_project(
        "type Shape = | Circle { radius: f64 } | Square { side: f64 } | Dot;",
        "let main(): i32 {\
           let circle: Shape = Shape.Circle { radius: 1.5 };\
           let square: Shape = Shape.Square { side: 2.0 };\
           let dot: Shape = Shape.Dot;\
           let low = circle < square;\
           let high = square < dot;\
           let same = circle == circle.clone();\
           let differ = circle != dot;\
           let none: Option<i32> = .None;\
           let some: Option<i32> = .Some(3);\
           let first = some < none;\
           let line3 = \"{circle} {square} {dot}\"; print(line3);\
           let line4 = \"{low} {high} {same} {differ} {some} {none} {first}\"; print(line4);\
           return 0;\
         }",
        &[
            "Circle { radius: 1.5 } Square { side: 2.0 } Dot",
            "true true true true Some { value: 3 } None true",
        ],
    );
}

// A tuple compares, clones and shows element by element; a `char` and a
// `str` are quoted.
#[test]
fn accepts_a_derived_tuple() {
    prints_project(
        "",
        "let main(): i32 {\
           let low = (1, 2.5);\
           let high = (1, 3.0);\
           let text = (1, 'x', \"a\\tb\");\
           let before = low < high;\
           let same = text == text.clone();\
           let line5 = \"{low} {text} {before} {same}\"; print(line5);\
           return 0;\
         }",
        &["(1, 2.5) (1, 'x', \"a\\tb\") true true"],
    );
}

// A generic record derives for the arguments that have the trait, and
// reaches a bound; a recursive union compares and shows through its box.
#[test]
fn accepts_derived_generic_and_recursive_types() {
    prints_project(
        "type Pair<T> = { left: T; right: T; }\
         type List = | Cons { head: i32; tail: Box<List> } | Nil;",
        "let same<T: Eq>(a: T, b: T): bool {\
           return a == b;\
         }\
         let main(): i32 {\
           let p = Pair { left: 1; right: 2; };\
           let q = Pair { left: 1; right: 3; };\
           let words = Pair { left: String.from(\"a\"); right: String.from(\"b\"); };\
           let equal = same(p, q);\
           let less = p < q;\
           let a: List = List.Cons { head: 1; tail: Box.new(List.Nil) };\
           let b: List = List.Cons { head: 1; tail: Box.new(List.Nil) };\
           let lists = a == b;\
           let line6 = \"{p} {words} {equal} {less}\"; print(line6);\
           let line7 = \"{a} {lists}\"; print(line7);\
           return 0;\
         }",
        &[
            "Pair { left: 1, right: 2 } Pair { left: \"a\", right: \"b\" } false true",
            "Cons { head: 1, tail: Nil } true",
        ],
    );
}

// A hand-written `eq` and `show` replace the derived ones, and a derived
// method uses a part's own.
#[test]
fn accepts_a_written_impl_inside_a_derived_one() {
    prints_project(
        "type Name = { text: String; ignored: i32; }\
         type Person = { name: Name; age: u8; }\
         impl Name = { when Eq; when Show; }",
        "impl Name = {\
           when Eq {\
             let eq(this, other) {\
               return this.text == other.text;\
             }\
           }\
           when Show {\
             let show(this, out) {\
               String.push(mut out, \"name\");\
             }\
           }\
         }\
         let main(): i32 {\
           let a = Person { name: Name { text: String.from(\"Ada\"); ignored: 1; }; age: 36; };\
           let b = Person { name: Name { text: String.from(\"Ada\"); ignored: 2; }; age: 36; };\
           let same = a == b;\
           let line8 = \"{a} {same}\"; print(line8);\
           return 0;\
         }",
        &["Person { name: name, age: 36 } true"],
    );
}

// A `Vec` of records clones each element.
#[test]
fn accepts_a_derived_clone_inside_a_vec_clone() {
    prints_project(
        OFFER,
        "let main(): i32 {\
           let mut offers: Vec<Offer> = Vec.new();\
           Vec.push(mut offers, Offer { market: 1; material: 2; tonnes: 3.0; });\
           let copies = offers.clone();\
           let first = copies[0].clone();\
           let line9 = \"{first}\"; print(line9);\
           return 0;\
         }",
        &["Offer { market: 1, material: 2, tonnes: 3.0 }"],
    );
}

// `cmp` of a float follows `totalOrder` with every NaN taken as one, in
// both backends and at every level (04 §11.02.13).
#[test]
fn accepts_float_cmp_over_nan_in_a_record_and_a_sort_natively() {
    returns_project(
        "type Reading = { value: f64; }",
        "let main(): i32 {\
           let zero = 0.0;\
           let nan = zero / zero;\
           let mut v: Vec<f64> = Vec.new();\
           Vec.push(mut v, 3.0);\
           Vec.push(mut v, nan);\
           Vec.push(mut v, -1.0);\
           Vec.push(mut v, -nan);\
           Vec.push(mut v, zero);\
           Vec.push(mut v, -zero);\
           Vec.sortBy(mut v, (x: f64) => x);\
           let mut r = 0;\
           if (v[0] == -1.0) { r = r + 1; }\
           if (v[1].cmp(v[2]) == .Less) { r = r + 10; }\
           if (v[3] == 3.0) { r = r + 100; }\
           if (v[4] != v[4] && v[5] != v[5]) { r = r + 1000; }\
           let a = Reading { value: nan; };\
           let b = Reading { value: 1.0; };\
           if (a > b && !(a < b) && a != a) { r = r + 10000; }\
           return r;\
         }",
        "11111",
    );
}

// A derived `hash` feeds each part in order, and a variant's position
// first (02 §07.06.12 "The `Hash` trait").
#[test]
fn accepts_a_derived_hash() {
    returns_project(
        "type Spot = { x: i32; y: i32; }\
         type Key = | Named { name: String } | At { spot: Spot } | Nowhere;",
        "let of<T: Hash>(value: T): u64 { let mut s = Hash64.new(); value.hash(mut s); return s.finish(); }\
         let main(): i32 {\
           let mut s = Hash64.new(); 1i32.hash(mut s); 2i32.hash(mut s);\
           let record = if (of(Spot { x: 1; y: 2; }) == s.finish()) { 1 } else { 0 };\
           let mut t = Hash64.new(); 1u64.hash(mut t); 1i32.hash(mut t); 2i32.hash(mut t);\
           let variant = if (of(Key.At { spot: Spot { x: 1; y: 2; } }) == t.finish()) { 2 } else { 0 };\
           let mut u = Hash64.new(); 3i32.hash(mut u); true.hash(mut u);\
           let tuple = if (of((3i32, true)) == u.finish()) { 4 } else { 0 };\
           let spot = Spot { x: 5; y: 6; };\
           let mut w = Hash64.new(); spot.hash(mut w);\
           let method = if (w.finish() == of(Spot { x: 5; y: 6; })) { 8 } else { 0 };\
           let apart = if (of(Spot { x: 1; y: 2; }) != of(Spot { x: 2; y: 1; })) { 16 } else { 0 };\
           return record + variant + tuple + method + apart;\
         }",
        "31",
    );
}

// A union that holds a `Vec` of itself compares each element through its
// derived `eq` and `cmp`, however deep the values go (01 §05.04.07).
#[test]
fn accepts_a_derived_comparison_of_a_type_that_holds_a_vec_of_itself() {
    prints_project(
        "type Tree = | Leaf { n: i32 } | Node { kids: Vec<Tree> }",
        "let main(): i32 {\
           let a = Tree.Node { kids: Vec.from([Tree.Leaf { n: 1 }, Tree.Node { kids: Vec.from([Tree.Leaf { n: 2 }]) }]) };\
           let b = Tree.Node { kids: Vec.from([Tree.Leaf { n: 1 }, Tree.Node { kids: Vec.from([Tree.Leaf { n: 3 }]) }]) };\
           let c = a.clone();\
           let line = \"{a == c} {a == b} {a < b} {b < a}\"; print(line);\
           return 0;\
         }",
        &["true false true false"],
    );
}

// Two `Vec`s of a type that holds a `Vec` of itself compare element by
// element through the element's derived `eq` and `cmp` (01 §05.04.07).
#[test]
fn accepts_a_comparison_of_vecs_of_a_type_that_holds_a_vec_of_itself() {
    prints_project(
        "type Tree = | Leaf { n: i32 } | Node { kids: Vec<Tree> }",
        "let main(): i32 {\
           let a: Vec<Tree> = Vec.from([Tree.Leaf { n: 1 }, Tree.Node { kids: Vec.from([Tree.Leaf { n: 2 }]) }]);\
           let b: Vec<Tree> = Vec.from([Tree.Leaf { n: 1 }, Tree.Node { kids: Vec.from([Tree.Leaf { n: 3 }]) }]);\
           let c = a.clone();\
           let line = \"{a == c} {a != b} {a < b} {b <= a}\"; print(line);\
           return 0;\
         }",
        &["true true true false"],
    );
}
