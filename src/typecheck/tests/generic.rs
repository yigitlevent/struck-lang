use super::*;

#[test]
fn accepts_generic_functions_and_types() {
    let diagnostics = check_source(
        GENERIC_TYPES,
        "let first<T, U>(move pair: Pair<T, U>): T { return pair.first; }\
         let identity<T>(move value: T): T { return value; }\
         let larger<T: Ord + Copy>(a: T, b: T): T { if (a < b) { return b; } return a; }\
         let unwrapOr<T>(move maybe: Maybe<T>, move fallback: T): T {\
            return match (maybe) { Maybe.Some s => { s.value } Maybe.Nothing => { fallback } };\
         }\
         let main(): i32 {\
            let pair: Pair<i32> = { first: 1; second: 2; };\
            let inferred = Pair { first: true; second: 3u8; };\
            let flag: bool = first(move inferred);\
            let some: Maybe<i32> = Maybe.Some { value: 5; };\
            let none: Maybe<bool> = Maybe.Nothing;\
            let fallback = unwrapOr(move none, flag);\
            let n = identity(7) + larger(1, 2) + identity::<i32>(3) + unwrapOr(move some, 0);\
            return first(move pair) + n;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_generic_body_using_a_bound_it_does_not_declare() {
    let diagnostics = check_source(
        "",
        "let larger<T>(move a: T, move b: T): bool { return a < b; }",
    );
    assert_eq!(codes(&diagnostics), ["T0036"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("T: Ord"), "{diagnostics:?}");
}

#[test]
fn rejects_a_type_parameter_used_as_a_concrete_type() {
    let diagnostics = check_source("", "let bad<T>(move value: T): i32 { return value; }");
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

#[test]
fn rejects_an_ambiguous_generic_call_and_names_the_turbofish() {
    let diagnostics = check_source(
        "",
        "let make<T>(): i32 { return 1; }\
         let main(): i32 { return make(); }",
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("make::<"),
        "{diagnostics:?}"
    );
    let diagnostics = check_source(
        "",
        "let make<T>(): i32 { return 1; }\
         let main(): i32 { return make::<bool>(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_wrong_generic_argument_counts() {
    for (types, code) in [
        (GENERIC_TYPES, "let take(x: Pair<i32, i32, i32>) { }"),
        (GENERIC_TYPES, "let take(x: Pair) { }"),
        (GENERIC_TYPES, "let take(x: Plain<i32>) { }"),
        ("", "let take(x: i32<u8>) { }"),
        (
            "",
            "let identity<T>(move value: T): T { return value; }\
             let main(): i32 { return identity::<i32, bool>(1); }",
        ),
        (
            "",
            "let one(): i32 { return 1; }\
             let main(): i32 { return one::<i32>(); }",
        ),
    ] {
        let diagnostics = check_source(types, code);
        assert_eq!(codes(&diagnostics), ["T0035"], "{code}: {diagnostics:?}");
    }
}

#[test]
fn rejects_mismatched_generic_arguments() {
    for code in [
        "let main() { let p: Pair<i32> = Pair { first: true; second: 1; }; }",
        "let main() { let m: Maybe<i32> = Maybe.Some { value: true; }; }",
        "let main(move a: Pair<i32>) { let b: Pair<bool> = a; }",
        "let main(move a: Maybe<i32>) { let b: Maybe<u8> = a; }",
    ] {
        let diagnostics = check_source(GENERIC_TYPES, code);
        assert_eq!(codes(&diagnostics), ["T0002"], "{code}: {diagnostics:?}");
    }
}

#[test]
fn rejects_a_generic_function_without_a_full_signature() {
    for code in [
        "let identity<T>(value): T { return value; }",
        "let identity<T>(move value: T) { return value; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0038"], "{code}: {diagnostics:?}");
    }
}

// 02 §06.01 rule 5: user types can't hold references, through generics either.
#[test]
fn rejects_a_user_generic_type_holding_a_reference() {
    for (types, code) in [
        (
            GENERIC_TYPES,
            "let main(value: i32) { let r: View<i32> = value; let p = Pair { first: r; second: 1; }; }",
        ),
        (GENERIC_TYPES, "let take(move pair: Pair<View<i32>>) { }"),
        (
            "type Holder<T> = { value: T; } type Outer = { inner: Holder<View<i32>>; }",
            "let main() { }",
        ),
    ] {
        let diagnostics = check_source(types, code);
        assert_eq!(codes(&diagnostics), ["T0024"], "{code}: {diagnostics:?}");
    }
}

// A field's type is checked once, at its declaration, whether or not code
// uses the field.
#[test]
fn rejects_a_generic_field_type_once_at_its_declaration() {
    for (types, code, expected) in [
        (
            "type Wrap = { pair: Pair<i32, i32, i32>; }",
            "let take(wrap: Wrap) { wrap.pair; wrap.pair; }",
            "T0035",
        ),
        ("type Wrap = { pair: Pair<i32, i32, i32>; }", "", "T0035"),
        (
            "type Sorted<T: Ord> = { value: T; }\
             type Wrap = { sorted: Sorted<UnorderedSet<i32>>; }",
            "let take(wrap: Wrap) { UnorderedSet.len(wrap.sorted.value); UnorderedSet.len(wrap.sorted.value); }",
            "T0037",
        ),
        (
            "type Sorted<T: Ord> = { value: T; }\
             type Wrap<T> = { sorted: Sorted<T>; }",
            "let take(move wrap: Wrap<i32>) { wrap.sorted; }",
            "T0037",
        ),
    ] {
        let diagnostics = check_source(&format!("{GENERIC_TYPES}{types}"), code);
        assert_eq!(codes(&diagnostics), [expected], "{types}: {diagnostics:?}");
    }
}

// One ambiguity is one error, and it names the turbofish.
#[test]
fn rejects_an_ambiguous_generic_call_into_a_let_once() {
    let diagnostics = check_source(
        "",
        "let make<T>(): i32 { return 1; }\
         let main() { let made = make(); }",
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let make<T>(): T { return make(); }\
         let main() { let made = make(); }",
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("make::<"),
        "{diagnostics:?}"
    );
}

// A generic type value whose arguments nothing fixes is ambiguous too.
#[test]
fn rejects_a_generic_type_value_with_unfixed_arguments() {
    let diagnostics = check_source(GENERIC_TYPES, "let main() { Maybe.Nothing; }");
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("Maybe<"), "{diagnostics:?}");
    let diagnostics = check_source(GENERIC_TYPES, "let main() { let x = Maybe.Nothing; }");
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    let diagnostics = check_source(
        GENERIC_TYPES,
        "let main() { let x: Maybe<i32> = Maybe.Nothing; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Each instantiation is recorded once, by structure.
#[test]
fn accepts_recording_equal_instantiations_once_and_different_ones_apart() {
    let project = TempProject::with_source(
        "typecheck",
        "let id<T>(move x: T): T { return x; }\
         let main() { let a = id(1i32); let b = id(2i32); let c = id(true); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let ids = instantiations_of(&checked, "id");
    assert_eq!(ids.len(), 2, "{ids:?}");
}

// Uses inside a generic body are recorded with the arguments of each
// instantiation of that body, not with its type parameters.
#[test]
fn accepts_recording_the_instantiations_a_generic_body_reaches() {
    let project = TempProject::with_files(
        "typecheck",
        "type Pair<T, U = i32> = { first: T; second: U; }\
         type Wrap<T> = { pair: Pair<T>; }",
        "let inner<T>(move x: T): T { return x; }\
         let outer<T>(move x: T): T { return inner(move x); }\
         let hold(move w: Wrap<bool>) { }\
         let main() { let a = outer(1i32); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let inner = instantiations_of(&checked, "inner");
    assert_eq!(inner.len(), 1, "{inner:?}");
    assert!(inner[0][0].contains("Integer"), "{inner:?}");
    let pairs = instantiations_of(&checked, "Pair");
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    assert_eq!(pairs[0][0], "Bool", "{pairs:?}");
    assert!(
        checked.instantiations.iter().all(|instantiation| !format!(
            "{:?}",
            instantiation.arguments
        )
        .contains("Parameter")),
        "{:?}",
        checked.instantiations
    );
}

// Polymorphic recursion has no end of instantiations, so lowering can't
// make them all: it is an error at the recursive call, naming the type
// that grows.
#[test]
fn rejects_polymorphic_recursion_at_the_recursive_call() {
    let source = "let grow<T>(move x: T): i32 { return grow(Pair { first: x; second: 1; }); }\
         let main(): i32 { return grow(1i32); }";
    let project = TempProject::with_files(
        "typecheck",
        "type Pair<T, U = i32> = { first: T; second: U; }",
        source,
    );
    let checked = project.check();
    let codes: Vec<_> = checked
        .diagnostics
        .iter()
        .map(|d| (d.code.as_str(), d.message.as_str()))
        .collect();
    assert_eq!(codes.len(), 1, "one report for the one call {codes:?}");
    assert_eq!(codes[0].0, "T0071", "{codes:?}");
    assert!(
        codes[0].1.contains("Pair<T, i32>`"),
        "names the growing type {codes:?}"
    );
    let call = source.find("grow(Pair").unwrap() as u32;
    assert_eq!(
        checked.diagnostics[0].primary.start_byte, call,
        "at the recursive call"
    );
    // A recursion that keeps its type arguments has an end.
    let project = TempProject::with_source(
        "typecheck",
        "let count<T>(move x: T, n: i32): i32 { if (n == 0) { return 0; } return count(move x, n - 1) + 1; }\
         let main(): i32 { return count(true, 3); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn accepts_impls_of_one_generic_trait_picked_by_argument_type() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             impl Meters = {{ when Convert<f32> {{ }} }}\
             impl Meters = {{ when Convert<bool> {{ }} }}"
        ),
        "impl Meters = { when Convert<f32> { let from(value) { return { value: value }; } } }\
         impl Meters = { when Convert<bool> { let from(value) { if (value) { return { value: 1.0 }; } return { value: 0.0 }; } } }\
         let both<T>(flag: bool, size: f32): T where T: Convert<bool> + Convert<f32> {\
            if (flag) { return T.from(size); }\
            return T.from(flag);\
         }\
         let main(): f32 {\
            let short = Meters.from(1.5);\
            let flagged = Meters.from(true);\
            let picked: Meters = both(false, 2.0);\
            return short.value + flagged.value + picked.value;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_generic_impls_generic_methods_and_blanket_impls() {
    let diagnostics = check_source(
        GENERIC_IMPLS,
        &format!(
            "{GENERIC_IMPL_BODIES}\
             let main(): i32 {{\
                let p: Pair<i32> = Pair {{ a: 1; b: 2; }};\
                let q = Pair.make(true, false);\
                let flag: bool = q.first();\
                let s: char = p.pick('x');\
                let t = p.pick::<bool>(true);\
                let shown: char = p.echo();\
                let five: i32 = 5;\
                let loud: char = five.loud();\
                let louder: char = p.loud();\
                let printed: char = print(p);\
                let nested: Pair<Pair<i32>> = Pair.make(move p, Pair {{ a: 3; b: 4; }});\
                let deep: char = print(nested);\
                return nested.first().first();\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_generic_impl_calls_whose_bounds_miss() {
    let diagnostics = check_source(
        GENERIC_IMPLS,
        &format!(
            "{GENERIC_IMPL_BODIES}\
             let main(): i32 {{\
                let p: Pair<bool> = Pair {{ a: true; b: false; }};\
                let s = p.echo();\
                let flag = true;\
                let t = flag.loud();\
                let u = print(p);\
                return 0;\
             }}"
        ),
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0037", "T0037", "T0037"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0]
            .message
            .contains("`bool` does not satisfy the bound `T: Echo`"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_generic_trait_methods_through_impls_and_bounds() {
    let diagnostics = check_source(
        "trait Mapper = { let map<U>(this, move value: U): U; }\
         impl i32 = { when Mapper { let map<U>(this, move value: U): U; } }",
        "impl i32 = { when Mapper { let map<U>(this, value) { return value; } } }\
         let through<M: Mapper>(m: M): bool { return m.map(true); }\
         let main(): bool {\
            let five: i32 = 5;\
            let s: char = five.map('s');\
            let b = five.map::<bool>(false);\
            return through(five);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_overlapping_generic_impls() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         type Wrap<T> = { v: T; }\
         trait Marker = {}\
         trait Tag = {}\
         impl i32 = { when Marker; }\
         impl<T> T = { when Marker; }\
         impl Pair<i32> = { when Tag; }\
         impl<T> Pair<T> = { when Tag; }\
         impl<T> Wrap<T> = { when Tag; }\
         impl i32 = { when Tag; }",
        "",
    );
    assert_eq!(codes(&diagnostics), ["T0047", "T0047"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("overlaps"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_where_predicates_on_other_types() {
    let diagnostics = check_source(
        &format!(
            "{GENERIC_IMPLS}\
             impl<T> Pair<T> = {{ when Ord {{ }} }}"
        ),
        &format!(
            "{GENERIC_IMPL_BODIES}\
             impl<T> Pair<T> = {{ when Ord {{ let cmp(this, other) {{ return Ordering.Equal; }} }} }}\
             let both<T>(p: Pair<T>): char where Pair<T>: Echo {{ return p.echo(); }}\
             let order<T>(a: Pair<T>, b: Pair<T>): Ordering where Pair<T>: Ord {{ return a.cmp(b); }}\
             let main(): char {{\
                let p: Pair<i32> = Pair {{ a: 1; b: 2; }};\
                let o = order(p, p);\
                return both(p);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_arguments_a_where_predicate_misses() {
    let diagnostics = check_source(
        GENERIC_IMPLS,
        &format!(
            "{GENERIC_IMPL_BODIES}\
             let both<T>(p: Pair<T>): char where Pair<T>: Echo {{ return p.echo(); }}\
             let main(): char {{\
                let p: Pair<bool> = Pair {{ a: true; b: false; }};\
                return both(p);\
             }}"
        ),
    );
    assert_eq!(codes(&diagnostics), ["T0037"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Pair<bool>"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_generic_method_in_a_dyn_trait() {
    let diagnostics = check_source("@dyn trait Echo = { let echo<T>(this, x: T): char; }", "");
    assert_eq!(codes(&diagnostics), ["T0050"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("generic"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_copy_for_a_generic_type_at_copy_arguments() {
    let diagnostics = check_source(
        "type Wrap<T> = { v: T; }\
         impl<T: Copy> Wrap<T> = { when Copy; }",
        "let twice<T: Copy>(value: T): T { return value; }\
         let main(w: Wrap<i32>): i32 { return twice(w).v; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_copy_for_a_generic_type_without_a_copy_bound() {
    let diagnostics = check_source(
        "type Wrap<T> = { v: T; }\
         impl<T: Copy> Wrap<T> = { when Copy; }\
         type Bad<T> = { v: T; }\
         impl<T> Bad<T> = { when Copy; }\
         type Ticket = { id: i32; }",
        "let twice<T: Copy>(value: T): T { return value; }\
         let main(move w: Wrap<Ticket>): i32 { return twice(move w).v.id; }",
    );
    assert_eq!(codes(&diagnostics), ["T0037", "T0052"], "{diagnostics:?}");
}

// Generic impls.
#[test]
fn accepts_the_generic_impl_candidate_whose_bounds_hold() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         trait Echo = { let echo(this): char; }\
         trait Num = {}\
         trait Convert<U> = { let convert(this): U; }\
         impl i32 = { when Echo; }\
         impl bool = { when Num; }\
         impl<T: Echo> Pair<T> = { when Convert<char>; }\
         impl<T: Num> Pair<T> = { when Convert<bool>; }",
        "impl i32 = { when Echo { let echo(this) { return 'n'; } } }\
         impl bool = { when Num; }\
         impl<T: Echo> Pair<T> = { when Convert<char> { let convert(this) { return this.a.echo(); } } }\
         impl<T: Num> Pair<T> = { when Convert<bool> { let convert(this) { return true; } } }\
         let main(): bool {\
            let p: Pair<i32> = Pair { a: 1; b: 2; };\
            let s = p.convert();\
            let t: char = s;\
            let q: Pair<bool> = Pair { a: true; b: false; };\
            let b = q.convert();\
            return b;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_generic_impl_methods_whose_bounds_no_candidate_meets() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         trait Echo = { let echo(this): char; }\
         trait Num = {}\
         trait Loud = { let loud(this): char; }\
         trait Convert<U> = { let convert(this): U; }\
         impl<T: Echo> T = { when Loud; }\
         impl<T: Echo> Pair<T> = { when Convert<char>; }\
         impl<T: Num> Pair<T> = { when Convert<bool>; }",
        "impl<T: Echo> T = { when Loud { let loud(this) { return this.echo(); } } }\
         impl<T: Echo> Pair<T> = { when Convert<char> { let convert(this) { return this.a.echo(); } } }\
         impl<T: Num> Pair<T> = { when Convert<bool> { let convert(this) { return true; } } }\
         let shout<T>(x: T): char { return x.loud(); }\
         let main(): i32 {\
            let p: Pair<char> = Pair { a: 'a'; b: 'b'; };\
            let s: char = p.convert();\
            return 0;\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0036", "T0037"], "{diagnostics:?}");
    assert!(
        diagnostics[1].message.contains(
            "Pair<char>` does not satisfy the bounds of any impl with `convert`: `T: Echo` in `Convert<char>`, `T: Num` in `Convert<bool>`"
        ),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_generic_call_arguments_typed_by_the_expected_result() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let a(): u8 {{ let x: u8 = id(1); return x; }}\
             let b(): u8 {{ return id(id(200)); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// An operator finds a generic impl of a user type
// (`impl<T: Ord> Ord for Tagged<T>`) at the instance it is used with.
#[test]
fn accepts_an_operator_through_a_generic_impl() {
    let diagnostics = check_source(
        "type Tagged<T> = { value: T; }\
         impl<T: Ord> Tagged<T> = { when Ord; }",
        "impl<T: Ord> Tagged<T> = { when Ord { let cmp(this, other) { return this.value.cmp(other.value); } } }\
         let main(move a: Tagged<i32>, move b: Tagged<i32>): bool { return a < b; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A generic trait, and a type with two impls of it: the call picks the
// impl by its argument, inherited or not.
#[test]
fn accepts_an_inherited_method_of_a_generic_trait() {
    let diagnostics = check_source(
        "type Meters = { value: f32; }\
         trait Grow<T> = {\
            let grow(this, move by: T): f32;\
            let growTwice(this, move by: T): f32 { return this.grow(move by) * 2.0; }\
         }\
         impl Meters = { when Grow<f32> { } }\
         impl Meters = { when Grow<bool> { } }",
        "impl Meters = { when Grow<f32> { let grow(this, by) { return this.value + by; } } }\
         impl Meters = { when Grow<bool> { let grow(this, by) { return this.value; } } }\
         let main(): f32 { let m: Meters = { value: 1.0; }; return m.growTwice(1.5) + m.growTwice(true); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_an_inherited_method_of_a_generic_impl() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         trait Echo = { let echo(this): i32; let shown(this): i32 { return this.echo() + 1; } }\
         impl i32 = { when Echo; }\
         impl<T: Echo> Pair<T> = { when Echo; }",
        "impl i32 = { when Echo { let echo(this) { return 1; } } }\
         impl<T: Echo> Pair<T> = { when Echo { let echo(this) { return this.a.echo() + this.b.echo(); } } }\
         let main(): i32 { let p: Pair<i32> = { a: 1; b: 2; }; return p.shown(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A method's turbofish writes its own type parameters only: the receiver
// gives its impl's (06 §15.08 "Function calls").
#[test]
fn rejects_a_method_call_with_a_hint_for_its_own_type_parameters() {
    let diagnostics = check_source(
        "type Boxed<T> = { value: T; }\
         impl<T> Boxed<T> = { let pick<U>(b: Self): i32; }",
        "impl<T> Boxed<T> = {\
           let pick<U>(b) { return 1; }\
         }\
         let main(): i32 { let b = Boxed { value: 1 }; return Boxed.pick(b); }",
    );
    assert_eq!(codes(&diagnostics), ["T0003"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("pick::<_>("),
        "one placeholder, for `U` alone {diagnostics:?}"
    );
}

// 02 §06.01.07: a view of a view is a view, so `Fn(View<T>)` with
// `T = str` is `Fn(str)`, which `String.len` is.
#[test]
fn accepts_a_str_function_where_a_bound_views_a_str() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let main(): usize { let names: Vec<str> = Vec.from([\"ab\"]); let c = Slice.map(names, String.len); return c[0]; }",
    );
    assert!(codes.is_empty(), "`View<str>` is `str` {codes:?}");
}

// 02 §06.01.07: a `str` parameter takes a view, and a generic call's
// `str` is a view already, so the call's result isn't unwrapped to `str`.
#[test]
fn accepts_a_generic_call_giving_a_str_to_a_str_parameter() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let pick(): Option<str> { return Option.Some { value: \"a\" }; }\
         let show(text: str) {}\
         let main() { show(Option.unwrapOr(pick(), \"none\")); show(Option.unwrap(pick())); }",
    );
    assert!(codes.is_empty(), "the result is a `str` view {codes:?}");
}

// A parameter that reads its argument wants `&T`; a call that only its
// context types takes `T` and is lent (02 §06.01.06).
#[test]
fn accepts_a_call_typed_by_a_parameter_that_reads_it() {
    let diagnostics = crate::driver::test_helpers::check_source(
        "trait Zero = { let zero(): Self; } type Meters = { v: i64; } impl Meters = { when Zero; }",
        "impl Meters = { when Zero { let zero() { return Meters { v: 0; }; } } }
let make<T: Zero>(): T { return T.zero(); }
let read<T>(x: T): unit { }
let near(x: f64, y: f64): bool { return x < y; }
let main(): i32 {
  read::<Meters>(make());
  let close = near(Math.log(Math.e()), 1.0);
  return 0;
}",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
