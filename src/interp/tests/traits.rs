use super::*;

#[test]
fn accepts_methods_and_operator_traits() {
    let got = returns(
        "type Vec2 = { x: i32; y: i32; }\
         impl Vec2 = { let dot(this, other: Vec2): i32; let scale(mut this, by: i32): unit; }\
         impl Copy for Vec2 = {}\
         impl Add for Vec2 = { type Output = Vec2; let add(this: Self, other: Self): Vec2; }",
 "impl Vec2 = {\
           let dot(this, other) { return this.x * other.x + this.y * other.y; }\
           let scale(this, by) { this.x = this.x * by; this.y *= by; }\
         }\
         impl Add for Vec2 = { let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; } }\
         let main(): i32 {\
           let mut a = Vec2 { x: 1; y: 2; };\
           a.scale(2);\
           let b = a + Vec2 { x: 1; y: 1; };\
           return a.dot(b);\
         }",
    );
    assert_eq!(got, "26", "(2,4)·(3,5) {got:?}");
}

// `g[i]` on a user type reads through its `Index` impl and writes through
// its `IndexMut` impl.
#[test]
fn accepts_indexing_a_user_type_through_its_impls() {
    let got = returns(
        "type Grid = { a: i32; b: i32; c: i32; }\
         impl Index<usize> for Grid = { type Output = i32; let index(this, at: usize): View<i32>; }\
         impl IndexMut<usize> for Grid = { type Output = i32; let indexMut(mut this, at: usize): ViewMut<i32>; }",
        "impl Index<usize> for Grid = { let index(this, at) {\
           return at == 0 ? this.a : (at == 1 ? this.b : this.c);\
         } }\
         impl IndexMut<usize> for Grid = { let indexMut(this, at) {\
           return at == 0 ? this.a : (at == 1 ? this.b : this.c);\
         } }\
         let main(): i32 {\
           let mut g = Grid { a: 10; b: 20; c: 30; };\
           g[2] = 7;\
           return g[1] + g[2];\
         }",
    );
    assert_eq!(got, "27", "g[1] is 20, g[2] was set to 7 {got:?}");
}

// `print` logs each message in call order; an abort keeps what was printed
// before it, and its report.
#[test]
fn accepts_print_logging_each_message_in_call_order() {
    let run = run_main(
        "",
        "@effects(alloc, io) let main(): i32 { print(\"one\"); let s = String.from(\"two\"); print(s); return 3; }",
    );
    assert_eq!(run.outcome, Outcome::Returned("3".to_owned()), "{run:?}");
    assert_eq!(run.printed, ["one", "two"], "{run:?}");

    let run = run_main(
        "",
        "let bump(x: u8): u8 { return x + 1; }\
         @effects(io) let main(): u8 { print(\"before\"); let y = bump(255); print(\"after\"); return y; }",
    );
    assert_eq!(run.printed, ["before"], "{run:?}");
    assert!(
        run.report
            .as_deref()
            .is_some_and(|report| report.starts_with("overflow at src/main.sr:")),
        "the report stays {run:?}"
    );
}

// A `Box<dyn Fn>` is called through its value, as a `&dyn Fn` is, and
// stays usable.
#[test]
fn accepts_a_call_through_a_box_of_dyn_fn() {
    let got = returns(
        "",
        "@effects(alloc) let make(n: i32): Box<dyn Fn(i32) -> i32> { return Box.new(move (k: i32) => { return n * k; }); }\
         @effects(alloc) let main(): i32 { let f = make(3); return f(2) * 10 + f(1); }",
    );
    assert_eq!(got, "63", "a boxed closure is called twice: {got}");
}

#[test]
fn accepts_a_nested_function_calling_a_sibling() {
    let got = returns(
        "",
        "let main(): i64 {\
           let twice(x: i64): i64 { return x * 2; }\
           let thrice(x: i64): i64 { return twice(x) + x; }\
           return thrice(7);\
         }",
    );
    assert_eq!(got, "21", "twice(7) + 7 {got:?}");
}

#[test]
fn accepts_a_copy_field_read_from_a_temporary_left_in_place() {
    let (outcome, log) = drops(
        "",
        "let mk(id: i32): Guard { return Guard { id: id; }; }\
         let main(): i32 { if (mk(1).id > 0) { return 1; } return 0; }",
    );
    assert_eq!(outcome, Outcome::Returned("1".into()), "{outcome:?}");
    assert_eq!(log, ["Guard { id: 1 }"], "the field stays in place {log:?}");
}

const MEASURE_SCHEMA: &str = "trait Measure = { let size(this): i32; let unit(): Self; }\
     type Square = { side: i32; }\
     type Token = | Word { length: i32 } | Blank;\
     type Twice<T> = { inner: T; }\
     impl Measure for Square = { let size(this): i32; let unit(): Self; }\
     impl Measure for Token = { let size(this): i32; let unit(): Self; }\
     impl<T: Measure> Measure for Twice<T> = { let size(this): i32; let unit(): Self; }";
const MEASURE_SOURCE: &str = "impl Measure for Square = {\
       let size(this) { return this.side * this.side; }\
       let unit() { return Square { side: 1; }; }\
     }\
     impl Measure for Token = {\
       let size(this) { return match (this) { Word { length } => { length } Blank => { 0 } }; }\
       let unit() { return Token.Blank; }\
     }\
     impl<T: Measure> Measure for Twice<T> = {\
       let size(this) { return 2 * this.inner.size(); }\
       let unit() { return Twice { inner: T.unit(); }; }\
     }";

#[test]
fn accepts_static_calls_through_a_type_parameter() {
    let got = returns(
        MEASURE_SCHEMA,
        &format!(
            "{MEASURE_SOURCE}\
             let fresh<M: Measure>(): i32 {{ let m = M.unit(); return m.size(); }}\
             let twice<M: Measure>(): i32 {{ return fresh::<M>() + fresh::<Twice<M>>(); }}\
             let main(): i32 {{ return fresh::<Square>() * 100 + fresh::<Twice<Square>>() * 10 + fresh::<Token>() + twice::<Square>() * 1000; }}"
        ),
    );
    assert_eq!(got, "3120", "1 * 100 + 2 * 10 + 0 + (1 + 2) * 1000 {got:?}");
}

#[test]
fn accepts_same_named_methods_of_two_partly_fixed_impls() {
    let got = returns(
        "trait Echo = { let echo(this): i64; } \
         type Tagged<T, U> = { value: T; tag: U; } \
         impl<T> Echo for Tagged<T, i32> = { let echo(this): i64; } \
         impl<T> Echo for Tagged<T, bool> = { let echo(this): i64; }",
        "impl<T> Echo for Tagged<T, i32> = { let echo(this) { return i64.from(this.tag) * 10; } } \
         impl<T> Echo for Tagged<T, bool> = { let echo(this) { return this.tag ? 1 : 2; } } \
         let through<S: Echo>(s: S): i64 { return s.echo(); } \
         let main(): i64 { \
             let a = Tagged { value: 5; tag: 7; }; \
             let b = Tagged { value: 5; tag: true; }; \
             return a.echo() * 1000 + b.echo() * 100 + through(a) + through(b); \
         }",
    );
    assert_eq!(got, "70171", "each impl runs its own body {got:?}");
}

// Of a type's impls of one generic trait, each call runs
// the one the checker picked: written or inherited, on a value or through
// a bound.
const TWO_GROW_TYPES: &str = "type Meters = { value: i32; }\
     trait Grow<T> = {\
        let grow(this, move by: T): i32;\
        let grow_twice(this, move by: T): i32 { return this.grow(move by) * 2; }\
     }\
     impl Grow<i32> for Meters = { let grow(this, by: i32): i32; }\
     impl Grow<bool> for Meters = { let grow(this, by: bool): i32; }";
const TWO_GROW_IMPLS: &str =
    "impl Grow<i32> for Meters = { let grow(this, by) { return this.value + by; } }\
     impl Grow<bool> for Meters = { let grow(this, by) { return this.value; } }";

#[test]
fn accepts_running_the_impl_each_call_picks() {
    let got = returns(
        TWO_GROW_TYPES,
        &format!(
            "{TWO_GROW_IMPLS}\
             let main(): i32 {{\
                let m: Meters = {{ value: 1; }}; let n: Meters = {{ value: 1; }};\
                return m.grow(3) * 100 + n.grow(true) * 10 + m.grow_twice(3) + n.grow_twice(true);\
             }}"
        ),
    );
    assert_eq!(got, "420", "4 * 100 + 1 * 10 + 8 + 2 {got:?}");
}

#[test]
fn accepts_running_the_impl_a_bound_picks() {
    let got = returns(
        TWO_GROW_TYPES,
        &format!(
            "{TWO_GROW_IMPLS}\
             let flag<M: Grow<bool>>(move item: M): i32 {{ return item.grow(true); }}\
             let main(): i32 {{ let m: Meters = {{ value: 5; }}; return flag(move m); }}"
        ),
    );
    assert_eq!(got, "5", "the bool impl {got:?}");
}
