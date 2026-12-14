use super::*;

#[test]
fn accepts_dyn_calls_through_vtables_natively() {
    returns_project(
        "@dyn trait Shape = { let area(this): i32; let scale(this, k: i32): i32; }\
         type Square = { side: i32; } type Rect = { w: i32; h: i32; }\
         impl Square = { when Shape; }\
         impl Rect = { when Shape; }",
        "impl Square = { when Shape { let area(this) { return this.side * this.side; } let scale(this, k) { return this.side * k; } } }
        impl Rect = { when Shape { let area(this) { return this.w * this.h; } let scale(this, k) { return (this.w + this.h) * k; } } }
        let total(s: dyn Shape): i32 { return s.area() + s.scale(10); }
        let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }
        let double(n: i32): i32 { return n * 2; }
        let main(): i32 {
            let square = Square { side: 3; }; let rect = Rect { w: 2; h: 5; };
            let shape: View<dyn Shape> = rect;
            let base = 100;
            let add = (n: i32) => { return n + base; };
            let twice = double;
            return total(square) + total(shape) + apply(add, 1) + apply(twice, 4);
        }",
        "228",
    );
}

const MEASURE_SCHEMA: &str = "trait Measure = { let size(this): i32; let unit(): Self; }\
     type Square = { side: i32; }\
     type Token = | Word { length: i32 } | Blank;\
     type Twice<T> = { inner: T; }\
     impl Square = { when Measure; }\
     impl Token = { when Measure; }\
     impl<T: Measure> Twice<T> = { when Measure; }";
const MEASURE_SOURCE: &str = "impl Square = { when Measure {\
       let size(this) { return this.side * this.side; }\
       let unit() { return Square { side: 1; }; }\
     } }\
     impl Token = { when Measure {\
       let size(this) { return match (this) { Word { length } => { length } Blank => { 0 } }; }\
       let unit() { return Token.Blank; }\
     } }\
     impl<T: Measure> Twice<T> = { when Measure {\
       let size(this) { return 2 * this.inner.size(); }\
       let unit() { return Twice { inner: T.unit(); }; }\
     } }";

#[test]
fn accepts_trait_calls_through_bounds_natively() {
    returns_project(
        MEASURE_SCHEMA,
        &format!(
            "{MEASURE_SOURCE}\
             let total<M>(item: M): i32 where M: Measure {{ return item.size(); }}\
             let main(): i32 {{\
               let w: Token = Token.Word {{ length: 4; }};\
               let q = Square {{ side: 3; }};\
               let t = Twice {{ inner: Square {{ side: 2; }}; }};\
               return total(q) + total(w) + total(t);\
             }}"
        ),
        "21",
    );
}

/// A static call through a type parameter (`M.unit()`), which the
/// interpreter can't run yet: native runs only, with the
/// value pinned.
#[test]
fn accepts_static_trait_calls_through_a_type_parameter_natively() {
    returns_project(
        MEASURE_SCHEMA,
        &format!(
            "{MEASURE_SOURCE}\
             let fresh<M: Measure>(): i32 {{ let m = M.unit(); return m.size(); }}\
             let twice<M: Measure>(): i32 {{ return fresh::<M>() + fresh::<Twice<M>>(); }}\
             let main(): i32 {{ return fresh::<Square>() * 100 + fresh::<Twice<Square>>() * 10 + fresh::<Token>() + twice::<Square>() * 1000; }}"
        ),
        "3120",
    );
}

// ----- `Box<dyn>` -----

// A value owned through `dyn` is destroyed through its vtable's drop
// slot, in the interpreter's order, then its box is freed.
#[test]
fn accepts_boxes_of_dyn_destroyed_through_their_vtables_natively() {
    logs(
        "@dyn trait Shape = { let area(this): i32; }\
         type Pair = { a: Guard; b: Guard; }\
         impl Guard = { when Shape; }\
         impl Pair = { when Shape; }",
        "impl Guard = { when Shape { let area(this) { return this.id; } } }
        impl Pair = { when Shape { let area(this) { return this.a.id * this.b.id; } } }
        let make(n: i32): Box<dyn Shape> {
            return if (n > 5) { Box.new(Pair { a: Guard { id: n; }; b: Guard { id: n + 1; }; }) } else { Box.new(Guard { id: n; }) };
        }
        let total(s: dyn Shape): i32 { return s.area(); }
        let main(): i32 {
            let mut one: Box<dyn Shape> = Box.new(Guard { id: 1; });
            let two = make(7);
            let first = total(one) + total(two) * 10;
            one = make(2);
            let mut list: Vec<Box<dyn Shape>> = Vec.new();
            Vec.push(mut list, make(3));
            Vec.push(mut list, make(8));
            let g: Box<dyn Fn() -> i32> = Box.new(move () => { return total(two); });
            return first * 1000 + total(one) * 100 + g() + total(list[1]) * 0;
        }",
        "561256",
        &[
            "Guard { id: 1 }",
            "Guard { id: 8 }",
            "Guard { id: 7 }",
            "Guard { id: 9 }",
            "Guard { id: 8 }",
            "Guard { id: 3 }",
            "Guard { id: 2 }",
        ],
    );
}

/// Impls whose type parameters aren't their
/// type's (a partly fixed type, a blanket impl) and user traits
/// implemented for builtin types, called directly, through a bound and
/// through `dyn`.
#[test]
fn accepts_impls_of_every_form_natively() {
    returns_project(
        "trait Echo = { let echo(this): i64; } \
         trait Describe = { let describe(this): i64; } \
         @dyn trait Shape = { let area(this): i64; } \
         type Tagged<T, U> = { value: T; tag: U; } \
         impl<T: Echo> Tagged<T, i32> = { when Echo; } \
         impl<T: Echo> T = { when Describe; } \
         impl i32 = { when Echo; } \
         impl i32 = { when Shape; }",
        "impl<T: Echo> Tagged<T, i32> = { when Echo { let echo(this) { return this.value.echo() * 1000 + i64.from(this.tag); } } } \
         impl<T: Echo> T = { when Describe { let describe(this) { return this.echo() + 1; } } } \
         impl i32 = { when Echo { let echo(this) { return i64.from(this) * 2; } } } \
         impl i32 = { when Shape { let area(this) { return i64.from(this * this); } } } \
         let twice<T: Describe>(x: T): i64 { return x.describe() * 2; } \
         let measure(s: dyn Shape): i64 { return s.area(); } \
         let main(): i64 { \
             let t = Tagged { value: 5; tag: 7; }; \
             let n: i32 = 4; \
             return t.echo() * 1000 + t.describe() + n.area() * 100000000 + n.describe() * 10000000000 + twice(t) + measure(n); \
         }",
        "91610037040",
    );
}

#[test]
fn accepts_partial_applications_natively() {
    returns(
        "let sub(a: i32, b: i32): i32 { return a - b; } \
         let mix(a: i64, b: i64, c: i64): i64 { return a * 100 + b * 10 + c; } \
         let main(): i64 { \
             let fromTen = sub(10, $); \
             let middle = mix(1, $, 3); \
             let ends = mix($, 5, $); \
             return i64.from(fromTen(3)) * 1000000 + middle(2) * 1000 + ends(4, 6) + ends(0, 0); \
         }",
        "7123506",
    );
}

#[test]
fn accepts_a_copy_field_read_from_a_temporary_natively() {
    logs(
        "",
        "let mk(id: i32): Guard { return Guard { id: id; }; }\
         let main(): i32 { if (mk(1).id > 0) { return 1; } return 0; }",
        "1",
        &["Guard { id: 1 }"],
    );
}

#[test]
fn accepts_same_named_methods_of_two_partly_fixed_impls_natively() {
    returns_project(
        "trait Echo = { let echo(this): i64; } \
         type Tagged<T, U> = { value: T; tag: U; } \
         impl<T> Tagged<T, i32> = { when Echo; } \
         impl<T> Tagged<T, bool> = { when Echo; }",
        "impl<T> Tagged<T, i32> = { when Echo { let echo(this) { return i64.from(this.tag) * 10; } } } \
         impl<T> Tagged<T, bool> = { when Echo { let echo(this) { return if (this.tag) { 1 } else { 2 }; } } } \
         let through<S: Echo>(s: S): i64 { return s.echo(); } \
         let main(): i64 { \
             let a = Tagged { value: 5; tag: 7; }; \
             let b = Tagged { value: 5; tag: true; }; \
             return a.echo() * 1000 + b.echo() * 100 + through(a) + through(b); \
         }",
        "70171",
    );
}

#[test]
fn accepts_partial_applications_of_dyn_methods_natively() {
    returns_project(
        "@dyn trait Shape = { let scale(this, k: i32): i32; }\
         type Square = { side: i32; }\
         type Line = { length: i32; }\
         impl Square = { when Shape; }\
         impl Line = { when Shape; }",
        "impl Square = { when Shape { let scale(this, k) { return this.side * this.side * k; } } }\
         impl Line = { when Shape { let scale(this, k) { return this.length * k; } } }\
         let main(): i32 { \
             let square = Square { side: 3; }; let line = Line { length: 5; }; \
             let a: View<dyn Shape> = square; let b: View<dyn Shape> = line; \
             let f = a.scale($); let g = b.scale($); \
             return f(2) * 100 + g(3); \
         }",
        "1815",
    );
}

/// A trait's function without
/// `this`, called on a type parameter that stands for a builtin type.
#[test]
fn accepts_a_static_trait_call_on_a_builtin_type_parameter_natively() {
    returns_project(
        "trait Make = { let fromInt(n: i64): Self; }\
         impl i64 = { when Make { let fromInt(n: i64): i64; } }",
        "impl i64 = { when Make { let fromInt(n: i64): i64 { return n * 2; } } }\
         let made<N: Make>(v: i64): Result<N, i32> { return Result.Ok { value: N.fromInt(v) }; }\
         let main(): i64 { let x: Result<i64, i32> = made(4); return Result.unwrapOr(x, 0); }",
        "8",
    );
}

/// An operator on `this` when
/// `this` is borrowed calls the operator's method with a copy of the
/// value, as it does on a value.
#[test]
fn accepts_an_operator_on_a_borrowed_this_natively() {
    returns_project(
        "type Money = { cents: i64; } impl Money = { when Copy; }\
         impl Money = { when Neg { type Output = Money; let neg(this: Self): Money; } }\
         impl Money = { when Add { type Output = Money; let add(this: Self, other: Self): Money; } }\
         impl Money = { let flipped(this): Money; let doubled(this): Money; }",
        "impl Money = { when Neg { let neg(this: Self): Money { return Money { cents: 0 - this.cents; }; } } }\
         impl Money = { when Add { let add(this: Self, other: Self): Money { return Money { cents: this.cents + other.cents; }; } } }\
         impl Money = {\
           let flipped(this): Money { return -this; }\
           let doubled(this): Money { return this + this; }\
         }\
         let main(): i64 { let m = Money { cents: 21; }; return m.doubled().cents * 100 + m.flipped().cents; }",
        "4179",
    );
}

// An inherited default method, called statically, through
// a bound and through `&dyn`; an override replaces it.
#[test]
fn accepts_inherited_default_methods_natively() {
    returns_project(
        "@dyn trait Measure = { let size(this): i32; let doubled(this): i32 { return this.size() * 2; } }\
         type Square = { side: i32; } type Line = { length: i32; }\
         type Pair<T> = { a: T; b: T; }\
         impl Square = { when Measure; }\
         impl Line = { when Measure; }\
         impl<T: Measure> Pair<T> = { when Measure; }",
        "impl Square = { when Measure { let size(this) { return this.side * this.side; } } }
        impl Line = { when Measure { let size(this) { return this.length; } let doubled(this) { return this.length + 1; } } }
        impl<T: Measure> Pair<T> = { when Measure { let size(this) { return this.a.size() + this.b.size(); } } }
        let viaBound<M: Measure>(item: M): i32 { return item.doubled(); }
        let viaDyn(item: dyn Measure): i32 { return item.doubled(); }
        let main(): i32 {
            let square = Square { side: 3; }; let line = Line { length: 4; };
            let pair: Pair<Square> = { a: Square { side: 1; }; b: Square { side: 2; }; };
            return square.doubled() + viaBound(square) + viaDyn(square)
                + line.doubled() + viaBound(line) + viaDyn(line)
                + pair.doubled();
        }",
        "79",
    );
}

// Projection types (01 §05.06): `S.Item` through a bound, `Self.Item` in a
// blanket impl, and an impl binding its associated type to one.
const PROJECTION_SCHEMA: &str =
    "trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
     trait Peek = { let peekSome(mut this): bool; }\
     type Counter = { count: i32; }\
     type Flag = { value: bool; }\
     type Loud<S> = { inner: S; }\
     type Holder<S: Stream> = { item: S.Item; }\
     impl Counter = { when Stream { type Item = i32; } }\
     impl Flag = { when Stream { type Item = bool; } }\
     impl<S: Stream> Loud<S> = { when Stream { type Item = S.Item; } }\
     impl<T: Stream> T = { when Peek; }";
const PROJECTION_SOURCE: &str = "impl Counter = { when Stream { let next(this) {\
        this.count = this.count + 1;\
        return Option.Some { value: this.count };\
     } } }\
     impl Flag = { when Stream { let next(this) { return Option.Some { value: this.value }; } } }\
     impl<S: Stream> Loud<S> = { when Stream { let next(this) { return this.inner.next(); } } }\
     impl<T: Stream> T = { when Peek { let peekSome(this) {\
        let item: Option<Self.Item> = this.next();\
        return match (item) { Option.Some some => { true } Option.None => { false } };\
     } } }\
     let firstOr<S: Stream>(mut s: S, move fallback: S.Item): S.Item {\
        let next: Option<S.Item> = s.next();\
        return match (next) { Option.Some some => { some.value } Option.None => { fallback } };\
     }\
     let sum<T: Add>(move a: T, move b: T): T.Output { return a + b; }\
     let main(): i32 {\
        let mut counter = Counter { count: 10; };\
        let mut flag = Flag { value: true; };\
        let mut loud = Loud { inner: Counter { count: 100; }; };\
        let a: i32 = firstOr(mut counter, 0);\
        let b: bool = firstOr(mut flag, false);\
        let c = firstOr(mut loud, 0);\
        let peeked = counter.peekSome() && flag.peekSome();\
        let held: Holder<Counter> = { item: 1; };\
        let flagged: Holder<Flag> = { item: true; };\
        let boxed = Box.new(move flagged);\
        if (b && peeked && boxed.item) { return sum(a, c) + counter.count + held.item; }\
        return 0;\
     }";

#[test]
fn accepts_projection_types_natively() {
    returns_project(PROJECTION_SCHEMA, PROJECTION_SOURCE, "125");
}

const TEXT_TRAIT: &str = "trait Text = { @effects(alloc) let text(this, mut out: String): unit; }";

// An impl for `String`, a prelude type whose allocator parameter is
// defaulted, is lowered with the impl's own type arguments.
#[test]
fn accepts_a_project_impl_for_string() {
    returns_project(
        &format!("{TEXT_TRAIT} impl String = {{ when Text; }}"),
        "impl String = { when Text { let text(this, out) { String.push(out, this); } } }
        @effects(alloc) let main(): usize {
            let mut out = String.new();
            let word = String.from(\"abc\");
            word.text(mut out);
            word.text(mut out);
            return String.len(out);
        }",
        "6",
    );
}

// An impl for `View<str>`: the method takes the `str` itself.
#[test]
fn accepts_a_project_impl_for_a_str_reference() {
    returns_project(
        &format!("{TEXT_TRAIT} impl View<str> = {{ when Text; }}"),
        "impl View<str> = { when Text { let text(this, out) { String.push(out, this); } } }
        let main(): usize {
            let mut out = String.new();
            let word: str = \"abcd\";
            word.text(mut out);
            return String.len(out);
        }",
        "4",
    );
}

// An impl for `View<Slice<i32>>`: the method takes the slice itself.
#[test]
fn accepts_a_project_impl_for_a_slice_reference() {
    returns_project(
        "trait Tally = { let tally(this): usize; } impl View<Slice<i32>> = { when Tally; }",
        "impl View<Slice<i32>> = { when Tally { let tally(this) { return Slice.len(this) * 10; } } }
        let main(): usize {
            let mut v: Vec<i32> = Vec.new();
            Vec.push(mut v, 1);
            Vec.push(mut v, 2);
            let s: Slice<i32> = v;
            return s.tally();
        }",
        "20",
    );
}

// A text chain with parts of type `i32`, `str`, `String` and `View<i32>`,
// through a project trait, natively and interpreted.
#[test]
fn accepts_a_text_chain_with_every_kind_of_part() {
    returns_project(
        "trait Text = { @effects(alloc) let text(this, mut out: String): unit; }\
         impl i32 = { when Text; }\
         impl View<str> = { when Text; }\
         impl String = { when Text; }\
         impl<T: Text> View<T> = { when Text; }",
        "impl i32 = { when Text { let text(this, out) {
            if (this >= 10) { (this / 10).text(out); }
            pushDigit(out, this % 10);
        } } }
        let pushDigit(mut out: String, d: i32): unit {
            if (d == 0) { String.push(out, \"0\"); }
            if (d == 1) { String.push(out, \"1\"); }
            if (d == 2) { String.push(out, \"2\"); }
            if (d == 3) { String.push(out, \"3\"); }
            if (d == 4) { String.push(out, \"4\"); }
            if (d == 5) { String.push(out, \"5\"); }
            if (d == 6) { String.push(out, \"6\"); }
            if (d == 7) { String.push(out, \"7\"); }
            if (d == 8) { String.push(out, \"8\"); }
            if (d == 9) { String.push(out, \"9\"); }
        }
        impl View<str> = { when Text { let text(this, out) { String.push(out, this); } } }
        impl String = { when Text { let text(this, out) { String.push(out, this); } } }
        impl<T: Text> View<T> = { when Text { let text(this, out) { this.text(out); } } }
        let with<T: Text>(move text: String, value: T): String {
            let mut out = text;
            value.text(mut out);
            return out;
        }
        let withText(move text: String, more: str): String {
            let mut out = text;
            String.push(mut out, more);
            return out;
        }
        let main(): usize {
            let n = 42;
            let word: str = \"ab\";
            let owned = String.from(\"cd\");
            let r: View<i32> = n;
            let s = withText(with(withText(with(with(with(String.new(), n), word), owned), \" \"), r), \"!\");
            print(s);
            return String.len(s);
        }",
        "10",
    );
}

const STATIC_CALL_SCHEMA: &str = "type Circle = { pub radius: i32; }\
     trait Sized2 = { let size(this): i32; let twice(this): i32 { return this.size() * 2; } }\
     impl Circle = { let describe(this): i32; let grow(mut this, by: i32): unit; }\
     impl Circle = { when Sized2; }";

const STATIC_CALL_SOURCE: &str = "impl Circle = {\
       let describe(this): i32 { return this.radius * 10; }\
       let grow(mut this, by: i32): unit { this.radius = this.radius + by; }\
     }\
     impl Circle = { when Sized2 { let size(this): i32 { return this.radius; } } }";

// `Type.method(&value)` calls a method with its receiver written as the
// first argument (06 §15.06).
#[test]
fn accepts_a_static_call_of_an_inherent_method() {
    returns_project(
        STATIC_CALL_SCHEMA,
        &format!(
            "{STATIC_CALL_SOURCE}\
             let main(): i32 {{\
               let mut c = Circle {{ radius: 3; }};\
               Circle.grow(mut c, 1);\
               return Circle.describe(c) + c.describe();\
             }}"
        ),
        "80",
    );
}

#[test]
fn accepts_a_static_call_of_a_trait_impl_method() {
    returns_project(
        STATIC_CALL_SCHEMA,
        &format!(
            "{STATIC_CALL_SOURCE}\
             let main(): i32 {{ let c = Circle {{ radius: 3; }}; return Circle.size(c); }}"
        ),
        "3",
    );
}

#[test]
fn accepts_a_static_call_of_an_inherited_default_method() {
    returns_project(
        STATIC_CALL_SCHEMA,
        &format!(
            "{STATIC_CALL_SOURCE}\
             let main(): i32 {{ let c = Circle {{ radius: 4; }}; return Circle.twice(c); }}"
        ),
        "8",
    );
}

#[test]
fn accepts_a_static_method_as_a_function_value() {
    returns_project(
        STATIC_CALL_SCHEMA,
        &format!(
            "{STATIC_CALL_SOURCE}\
             let apply<F: Fn(Circle) -> i32>(move f: F, c: Circle): i32 {{ return f(c); }}\
             let main(): i32 {{ let c = Circle {{ radius: 2; }}; return apply(Circle.describe, c); }}"
        ),
        "20",
    );
}

// In `impl View<P>`, `Self` is `View<P>`, so `this` is the view
// (01 §05.04.01).
#[test]
fn accepts_an_impl_for_a_record_reference_natively() {
    returns_project(
        "type P = { pub a: usize; }\
         trait Tally = { let tally(this): usize; }\
         impl View<P> = { when Tally; }",
        "impl View<P> = { when Tally { let tally(this) { let p: View<P> = this; return p.a * 10; } } }\
         let main(): usize { let p = P { a: 4; }; let r: View<P> = p; return r.tally(); }",
        "40",
    );
}

// A `Float` bound takes `f32` and `f64`, each instance with its own
// arithmetic (01 §05.04.02).
#[test]
fn accepts_a_float_bound_for_both_float_types_natively() {
    returns(
        "let half<T: Float + Div<Output = T> + Copy>(x: T, two: T): T { return x / two; }\
         let main(): f64 { let a: f32 = half(3.0, 2.0); let b: f64 = half(5.0, 2.0); return f64.from(a) * 10.0 + b; }",
        "17.5",
    );
}

// `Self` heads a static call, a record and a variant in an impl, the
// generic one included (01 §05.04.01).
#[test]
fn accepts_self_as_the_head_of_an_expression_path_natively() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/self-path/valid/impl-forms");
    let schema = std::fs::read_to_string(fixture.join("types/main.srd")).unwrap();
    let source = std::fs::read_to_string(fixture.join("src/main.sr")).unwrap();
    returns_project(&schema, &source, "8");
}

// `Self.unit()` in a default body calls each impl's own `unit`
// (01 §05.04.01).
#[test]
fn accepts_self_call_in_an_inherited_default_body_natively() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/self-path/valid/default-body");
    let schema = std::fs::read_to_string(fixture.join("types/main.srd")).unwrap();
    let source = std::fs::read_to_string(fixture.join("src/main.sr")).unwrap();
    returns_project(&schema, &source, "43");
}

// 01 §05.04.02 "How an operator is resolved": with two impls of one
// operator trait, `+` and `+=` call the one the right operand picks, in
// plain and in generic code.
#[test]
fn accepts_operators_with_two_impls_of_one_trait_natively() {
    returns_project(
        "type Fraction = { num: i64; den: i64; }\
         impl Fraction = {\
           when Add { type Output = Fraction; }\
           when Add<i64> { type Output = Fraction; }\
           when AddAssign<i64>;\
         }",
        "impl Fraction = {\
           when Add { let add(this, other) { return Fraction { num: this.num * other.den + other.num * this.den; den: this.den * other.den }; } }\
           when Add<i64> { let add(this, other) { return Fraction { num: this.num + other * this.den; den: this.den }; } }\
           when AddAssign<i64> { let addAssign(this, other) { this.num = this.num + other * this.den; } }\
         }\
         let bump<T: Add<i64, Output = T>>(move x: T): T { return x + 2; }\
         let main(): i64 {\
           let half = Fraction { num: 1; den: 2 };\
           let mut f = half + Fraction { num: 1; den: 2 } + 2;\
           f += 1;\
           let g = bump(Fraction { num: 1; den: 3 });\
           return f.num * 1000 + f.den * 100 + g.num * 10 + g.den;\
         }",
        "16473",
    );
}

// 01 §05.04.02: `Checked<T>`'s operators, each over the impl its right
// operand picks, give `None` once a step fails, as the interpreter does.
#[test]
fn accepts_a_checked_expression_natively() {
    returns(
        include_str!(
            "../../../tests/fixtures/conformance/numbers/valid/checked-expression/src/main.sr"
        ),
        "350612",
    );
}
