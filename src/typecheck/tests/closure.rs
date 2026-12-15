use super::*;

// Each lambda has its own concrete closure type.
#[test]
fn accepts_calling_a_lambda_through_its_closure_type() {
    let project = TempProject::with_source(
        "typecheck",
        "let main(): i32 {\
            let add = (a: i32, b: i32) => { return a + b; };\
            let unit = () => { let x = 1; };\
            unit();\
            return add(1, 2);\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    // The program's own lambdas, not the prelude's.
    let closures: Vec<_> = checked
        .expressions
        .iter()
        .filter(|expression| expression.range.path == "src/main.sr")
        .filter_map(|expression| match &expression.ty {
            Type::Closure {
                lambda,
                parameters,
                result,
                ..
            } if *lambda == expression.node => Some((parameters.clone(), (**result).clone())),
            _ => None,
        })
        .collect();
    let i32_type = Type::Integer {
        signed: true,
        bits: 32,
    };
    assert_eq!(
        closures,
        [
            (vec![i32_type.clone(), i32_type.clone()], i32_type),
            (Vec::new(), Type::Unit)
        ],
        "{:?}",
        checked.expressions
    );
    assert!(
        // A range inside an index has no type of its own (02 §07.03.02),
        // and the prelude slices text.
        !checked
            .expressions
            .iter()
            .any(|e| e.ty == Type::Error && e.range.path == "src/main.sr"),
        "no expression is an error: {:?}",
        checked.expressions
    );
}

#[test]
fn rejects_calling_a_lambda_with_wrong_arguments() {
    let diagnostics = check_source(
        "",
        "let main(): i32 { let add = (a: i32) => { return a; }; let x = add(true); return add(1, 2); }",
    );
    assert_eq!(codes(&diagnostics), ["T0002", "T0005"], "{diagnostics:?}");
}

#[test]
fn rejects_a_lambda_return_that_mismatches_its_other_returns() {
    let diagnostics = check_source(
        "",
        "let main(flag: bool): i32 { let pick = () => { if (flag) { return 1; } return true; }; return 0; }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

#[test]
fn rejects_two_lambdas_with_the_same_signature_have_different_types() {
    let diagnostics = check_source(
        "",
        "let main(flag: bool): i32 {\
            let one = () => { return 1; };\
            let two = () => { return 2; };\
            let either = if (flag) { one } else { two };\
            return 0;\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

// Named functions are values with a function type.
#[test]
fn accepts_named_functions_as_values() {
    let diagnostics = check_source(
        "",
        "let getArea(side: f32): f32 { return side * side; }\
         let main(): f32 { let area = getArea; return area(2.0); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Capture kinds come from the captured value's type and use.
#[test]
fn accepts_capture_kinds_follow_the_captured_type_and_use() {
    let project = TempProject::with_files(
        "typecheck",
        "type Bin = { value: i32; }",
        "let main(): i32 {\
            let count = 1;\
            let total = Bin { value: 1 };\
            let mut written = Bin { value: 2 };\
            let owned = Bin { value: 3 };\
            let read = () => { return count + total.value; };\
            let write = () => { written.value = 5; };\
            let take = move () => { return owned.value; };\
            return read();\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let mut kinds: Vec<(String, CaptureKind)> = checked
        .captures
        .values()
        .flatten()
        .map(|capture| (capture.name.clone(), capture.kind))
        .collect();
    kinds.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        kinds,
        [
            ("count".to_owned(), CaptureKind::Copy),
            ("owned".to_owned(), CaptureKind::Move),
            ("total".to_owned(), CaptureKind::Borrow),
            ("written".to_owned(), CaptureKind::BorrowMutable),
        ],
        "{:?}",
        checked.captures
    );
}

#[test]
fn accepts_a_lambda_return_is_checked_against_the_lambda_not_the_enclosing_function() {
    let diagnostics = check_source(
        "",
        "let main(): bool { let one = () => { return 1; }; return one() == 1; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_lambda_that_may_finish_after_a_call_without_returning() {
    let diagnostics = check_source(
        "",
        "let log() { }\
         let main(): i32 {\
            let pick = (flag: bool) => { if (flag) { return 1; } log(); };\
            return pick(true);\
         }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "T0011"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_a_nested_move_lambda_does_not_make_its_outer_capture_mutable() {
    let project = TempProject::with_source(
        "typecheck",
        "let main() {\
            let mut count = 0;\
            let outer = () => { let inner = move () => { count += 1; }; };\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let kinds: Vec<CaptureKind> = checked
        .captures
        .values()
        .flatten()
        .map(|capture| capture.kind)
        .collect();
    assert!(
        !kinds.contains(&CaptureKind::BorrowMutable),
        "{:?}",
        checked.captures
    );
}

#[test]
fn rejects_a_closure_whose_signature_differs_from_the_dyn_fn() {
    let diagnostics = check_source(
        "",
        "let apply(f: dyn Fn(i32) -> i32): i32 { return f(1); }\
         let main(): i32 {\
            let flip = (y: bool) => { return 1; };\
            return apply(flip);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

#[test]
fn accepts_an_unannotated_lambda_parameter_typed_from_a_dyn_fn() {
    let diagnostics = check_source(
        "type Point = { x: i32; y: i32; }",
        "let apply(f: dyn Fn(move Point) -> i32): i32 { return f(Point { x: 1; y: 2; }); }\
         let main(): i32 { return apply((p) => { return p.x; }); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_call_with_missing_arguments_instead_of_currying() {
    for source in [
        "let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 { let f = add(1); return f(2); }",
        "let main(): i32 {\
            let add = (a: i32, b: i32) => { return a + b; };\
            return add(1);\
         }",
        "let apply(f: dyn Fn(i32, i32) -> i32): i32 { return f(1); }",
    ] {
        let diagnostics = check_source("", source);
        assert!(
            diagnostics.iter().any(|d| d.rule == "type.call_arity"),
            "{source}: {diagnostics:?}"
        );
    }
}

/// A closure in a local given to a `&dyn Fn` parameter is borrowed, as any
/// place given to a reference parameter is (02 §06.01.06).
#[test]
fn accepts_a_closure_local_given_to_a_dyn_fn_reference_parameter() {
    let diagnostics = check_source(
        "",
        "let apply(f: dyn Fn(i32) -> i32): i32 { return f(1); }\
         let main(): i32 {\
            let double = (x: i32) => { return x * 2; };\
            return apply(double);\
         }",
    );
    assert!(
        diagnostics.is_empty(),
        "the closure is borrowed: {diagnostics:?}"
    );
}

#[test]
fn rejects_joining_two_different_closures_without_a_dyn_fn() {
    let diagnostics = check_source(
        "",
        "let pick(flag: bool): i32 {\
            let offset = 1;\
            let a = (x: i32) => { return x + offset; };\
            let b = (x: i32) => { return x; };\
            let f = match (flag) { true => { a } false => { b } };\
            return f(1);\
         }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["T0002"], "{diagnostics:?}");
}

#[test]
fn accepts_every_lambda_with_its_own_closure_type() {
    let project = TempProject::with_files(
        "typecheck",
        "type Bin = { value: i32; }",
        "let apply(f: dyn Fn(i32) -> i32 @effects(io), x: i32): i32 { return f(x); }\
         let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 {\
            let offset = 3;\
            let mut b = Bin { value: 1; };\
            let bump = (x: i32) => { b.value = x; return x + offset; };\
            let inc = add($, 1);\
            let keep = move () => { return offset; };\
            let none = () => { return 1; };\
            return apply((y) => { return y * 2; }, apply(bump, inc(keep()))) + none();\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    // The program's own lambdas, not the prelude's.
    let own: Vec<_> = checked
        .captures
        .keys()
        .filter_map(|lambda| {
            checked
                .expressions
                .iter()
                .find(|expression| expression.node == *lambda)
        })
        .filter(|typed| typed.range.path == "src/main.sr")
        .collect();
    assert_eq!(own.len(), 4, "{:?}", checked.captures);
    for typed in own {
        assert!(
            matches!(typed.ty, Type::Closure { .. }),
            "lambda at {:?} is typed {:?}",
            typed.range,
            typed.ty
        );
    }
}

#[test]
fn accepts_a_closure_reference_bound_as_a_dyn_fn_and_passed_on() {
    let diagnostics = check_source(
        "",
        "let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }\
         let main(): i32 {\
            let c = (y: i32) => { return y; };\
            let g: View<dyn Fn(i32) -> i32> = c;\
            return apply(g, 1) + apply((y) => { return y; }, 2);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A closure made in a generic body is a different type in each
// instantiation of that body.
#[test]
fn accepts_giving_a_closure_in_a_generic_body_one_type_per_instantiation() {
    let project = TempProject::with_source(
        "typecheck",
        "let keep<F>(move f: F): i32 { return 1; }\
         let make<T>(move x: T): i32 { let f = () => { return 1; }; return keep(move f); }\
         let main() { let a = make(1i32); let b = make(true); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let keeps = instantiations_of(&checked, "keep");
    assert_eq!(keeps.len(), 2, "{keeps:?}");
}

// A closure or function value boxed with `Box.new`
// coerces to a `Box<dyn Fn>` with its signature, and the box is callable.
#[test]
fn accepts_boxing_closures_and_functions_as_box_dyn_fn() {
    let diagnostics = check_source(
        "",
        "let addOne(x: i32): i32 { return x + 1; }\
         let make(): Box<dyn Fn(i32) -> i32> { return Box.new((x: i32) => { return x + 1; }); }\
         let named(): Box<dyn Fn(i32) -> i32 @effects(io)> { return Box.new(addOne); }\
         let main(): i32 {\
             let f = make();\
             let g: Box<dyn Fn(i32) -> i32 @effects(io)> = named();\
             let number: Box<i32> = Box.new(1);\
             let local = Box.new((x: i32) => { return x * 2; });\
             return f(1) + g(2) + local(3);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 03 §09.01: a lambda passed where a `dyn Fn` is expected takes its
// unannotated parameter types from it, inside `Box.new` too.
#[test]
fn accepts_an_unannotated_lambda_typed_by_the_expected_box_dyn_fn() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let make(): Box<dyn Fn(i32) -> i32> { return Box.new((x) => { return x + 1; }); }\
         let read(): Box<dyn Fn(Bin) -> i32> { return Box.new((b) => { return b.value; }); }\
         let main(): i32 { let g: Box<dyn Fn(Bin) -> i32> = Box.new((b) => { return b.value * 2; });\
             let bin = Bin { value: 1; }; return make()(1) + g(bin) + read()(bin); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_boxed_closure_with_a_different_signature() {
    for code in [
        "let make(): Box<dyn Fn(i32) -> i32> { return Box.new((x: bool) => { return 1; }); }",
        "let make(): Box<dyn Fn(i32) -> i32> { return Box.new((x: i32) => { return true; }); }",
        "let flip(x: bool): bool { return x; }\
         let make(): Box<dyn Fn(i32) -> i32> { return Box.new(flip); }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0002"], "{code}: {diagnostics:?}");
    }
}

// No implicit boxing (03 §09.01).
#[test]
fn rejects_a_closure_where_a_box_dyn_fn_is_expected_without_boxing() {
    for code in [
        "let take(move f: Box<dyn Fn(i32) -> i32>) { }\
         let main() { take((x: i32) => { return x; }); }",
        "let addOne(x: i32): i32 { return x + 1; }\
         let take(move f: Box<dyn Fn(i32) -> i32>) { }\
         let main() { take(addOne); }",
        "let make(): Box<dyn Fn(i32) -> i32> { return (x: i32) => { return x; }; }",
    ] {
        let diagnostics = check_source("", code);
        assert_eq!(codes(&diagnostics), ["T0002"], "{code}: {diagnostics:?}");
    }
}

#[test]
fn accepts_functions_and_closures_for_fn_bounds() {
    let diagnostics = check_source(
        "",
        &format!(
            "{FN_GENERICS}\
             let forward<G: Fn(i32) -> i32>(move g: G): i32 {{ return apply(move g, 1); }}\
             let piped<G: Fn(i32) -> i32>(move g: G): i32 {{ return 1 |> g; }}\
             let main(): i32 {{\
                let k = 2;\
                let a = apply(inc, 1);\
                let b = apply((x) => {{ return x + k; }}, 1);\
                let c = twice((x: i32) => {{ return x * 2; }}, 3);\
                let d: bool = map(1, (x: i32) => {{ return x > 0; }});\
                let e = map(true, (x) => {{ return if (x) {{ 1 }} else {{ 0 }}; }});\
                return a + b + c + e + forward(inc) + piped(inc);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Two closure types print apart.
#[test]
fn rejects_one_lambda_for_another_naming_both() {
    let code = "let main(): i32 {\n\
                let mut f = Box.new(() => { return 1; });\n\
                f = Box.new(() => { return 2; });\n\
                return 0;\n\
                }";
    let diagnostics = check_source("", code);
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    let message = &diagnostics[0].message;
    assert!(
        message.contains("expected `closure at 2:21 () -> _`, found `closure at 3:13 () -> _`"),
        "{message}"
    );
}

#[test]
fn accepts_a_closure_argument_typed_by_a_later_argument() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let main(): i32 {{ return applyTo((x) => {{ return x + 1; }}, 2); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_bound_methods_on_a_lambda_parameter_inferred_as_a_type_parameter() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let g<T: Echo>(move a: T): char {{ let f = (x) => {{ return x.echo(); }}; return f(move a); }}\
             let main(): char {{ return g(1); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_method_no_bound_gives_on_a_lambda_parameter_inferred_as_a_type_parameter() {
    let diagnostics = check_source(
        INFERENCE,
        &format!(
            "{INFERENCE_BODIES}\
             let g<T>(move a: T): char {{ let f = (x) => {{ return x.echo(); }}; return f(move a); }}"
        ),
    );
    assert_eq!(codes(&diagnostics), ["T0036"], "{diagnostics:?}");
}

#[test]
fn rejects_a_mut_self_bound_method_on_an_immutable_lambda_parameter() {
    let diagnostics = check_source(
        "trait Bump = { let bump(mut this): unit; }",
        "let g<T: Bump>(move a: T): unit { let f = (x) => { x.bump(); }; f(move a); }",
    );
    assert_eq!(codes(&diagnostics), ["T0073"], "{diagnostics:?}");
}

// A method named after its type is a function value (03 §09.01).
const SQUARE: &str = "type Square = { side: f32; }\
     impl Square = { let area(this): f32; let unit(): Square; }";
const SQUARE_BODIES: &str = "impl Square = {\
        let area(this) { return this.side * this.side; }\
        let unit() { return { side: 1.0 }; }\
     }";

#[test]
fn accepts_a_method_named_as_a_value() {
    let diagnostics = check_source(
        SQUARE,
        &format!(
            "{SQUARE_BODIES} let apply<F: Fn(Square) -> f32>(move f: F, s: Square): f32 {{ return f(s); }}\
             let main(): f32 {{\
                let s = Square.unit();\
                let g = Square.area;\
                return apply(Square.area, s) + g(s);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_trait_method_named_as_a_value() {
    let diagnostics = check_source(
        &format!("{TRAITS} impl Circle = {{ when Shape2d {{ }} }}"),
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         let main(): f32 { let c = Circle { radius: 2.0; }; let f = Circle.area; return f(c); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_static_method_named_as_a_value() {
    let diagnostics = check_source(
        SQUARE,
        &format!(
            "{SQUARE_BODIES} let main(): f32 {{ let make = Square.unit; let s: Square = make(); return s.side; }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_bound_method_named_as_a_value() {
    let diagnostics = check_source(
        TRAITS,
        "let total<S: Shape2d>(s: S): f32 { let f = S.area; return f(s); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_name_that_is_neither_variant_nor_method() {
    let diagnostics = check_source(
        SQUARE,
        &format!("{SQUARE_BODIES} let main(): unit {{ let f = Square.perimeter; }}"),
    );
    assert_eq!(codes(&diagnostics), ["T0006"], "{diagnostics:?}");
    assert!(
        diagnostics[0]
            .message
            .contains("variant or method `perimeter`"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_an_overloaded_method_value_without_an_expected_type() {
    let types = format!(
        "{TRAITS} impl Meters = {{ when Convert<i32> {{ }} }}\
         impl Meters = {{ when Convert<f32> {{ }} }}"
    );
    let bodies = "impl Meters = { when Convert<i32> { let from(value) { return { value: 1.0 }; } } }\
                  impl Meters = { when Convert<f32> { let from(value) { return { value: value }; } } }";
    let diagnostics = check_source(
        &types,
        &format!("{bodies} let main(): unit {{ let f = Meters.from; }}"),
    );
    assert_eq!(codes(&diagnostics), ["T0046"], "{diagnostics:?}");
    let picked = check_source(
        &types,
        &format!(
            "{bodies} let make<F: Fn(f32) -> Meters>(move f: F): Meters {{ return f(2.0); }}\
             let main(): Meters {{ return make(Meters.from); }}"
        ),
    );
    assert!(picked.is_empty(), "the expected type picks one: {picked:?}");
}

#[test]
fn accepts_a_generic_operation_as_a_value() {
    let diagnostics = check_source(
        "",
        "let apply<F: Fn(Vec<i32>) -> usize>(move f: F, v: Vec<i32>): usize { return f(v); }\
         let main(): usize { let v: Vec<i32> = Vec.new(); return apply(Vec.len, v); }\
         let lengths(rows: Slice<Vec<i32>>): Vec<usize> { return Slice.map(rows, Vec.len); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A number conversion named as a value takes its source type from the
// expected `Fn` type (03 §09.01 rule 7).
#[test]
fn accepts_a_number_conversion_as_a_value() {
    let diagnostics = check_source(
        "",
        "let ap<F: Fn(i32) -> i64>(move f: F, x: i32): i64 { return f(x); }\
         let main(): i64 { return ap(i64.from, 3); }\
         let halves(xs: Slice<f64>): Vec<f32> { return Slice.map(xs, f32.fromLossy); }\
         let fits(xs: Slice<i64>): Vec<Option<u8>> { return Slice.map(xs, u8.tryFrom); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A conversion value is checked as its call is: `i8.from` of an `i32` may
// lose the value (T0059), and nothing fixing the source is T0003.
#[test]
fn rejects_a_number_conversion_value_that_loses_or_has_no_source() {
    let narrowing = check_source(
        "",
        "let ap<F: Fn(i32) -> i8>(move f: F, x: i32): i8 { return f(x); }\
         let main(): i8 { return ap(i8.from, 3); }",
    );
    assert!(has_code(&narrowing, "T0059"), "{narrowing:?}");
    let unfixed = check_source("", "let main() { let f = i64.from; }");
    assert!(has_code(&unfixed, "T0003"), "{unfixed:?}");
}

// `Pointer.of` takes the place its argument names: a function value gets
// a copy, so naming it as a value is T0101 (03 §09.01 rule 7).
#[test]
fn rejects_pointer_of_as_a_value() {
    for ty in ["Pointer", "PointerMut"] {
        let diagnostics = check_source(
            "",
            &format!(
                "let ap<F: Fn(i32) -> {ty}<i32>>(move f: F): i32 {{ return 1; }}\
                 let main(): i32 {{ return ap({ty}.of); }}"
            ),
        );
        assert_eq!(codes(&diagnostics), vec!["T0101"], "{ty}: {diagnostics:?}");
    }
}

// `Box.new` named as a value takes its element type from the expected
// `Fn` type (03 §09.01 rule 7).
#[test]
fn accepts_box_new_as_a_value() {
    let diagnostics = check_source(
        "",
        "let bx<F: Fn(i32) -> Box<i32>>(move f: F, x: i32): Box<i32> { return f(x); }\
         let main(): Box<i32> { return bx(Box.new, 4); }\
         let boxed(o: Option<i32>): Option<Box<i32>> { return Option.map(o, Box.new); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Array.len` named as a value takes the array's length from the bound
// (03 §09.01 rule 7).
#[test]
fn accepts_array_len_as_a_value() {
    let diagnostics = check_source(
        "",
        "let al<F: Fn(Array<i32, 2>) -> usize>(move f: F, a: Array<i32, 2>): usize { return f(a); }\
         let main(): usize { return al(Array.len, [1, 2]); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_generic_operation_value_with_a_turbofish() {
    let types =
        "type Pair<T> = { first: T; } impl<T> Pair<T> = { let pick<U>(this, move u: U): U; }";
    let diagnostics = check_source(
        types,
        "impl<T> Pair<T> = { let pick<U>(this, move u: U): U { return u; } }\
         let main(): bool { let p = Pair { first: 1; }; let f = Pair.pick::<bool>; return f(p, true); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_generic_operation_value_with_unknown_arguments() {
    let diagnostics = check_source("", "let main(): unit { let f = Vec.len; }");
    assert!(codes(&diagnostics).contains(&"T0003"), "{diagnostics:?}");
}

#[test]
fn rejects_a_chain_operation_as_a_value() {
    let diagnostics = check_source(
        "",
        "let apply<F: Fn(Slice<i32>) -> Sequence<View<i32>>>(move f: F, s: Slice<i32>): usize { return 0; }\
         let main(s: Slice<i32>): usize { return apply(Slice.sequence, s); }",
    );
    assert_eq!(codes(&diagnostics), ["T0076"], "{diagnostics:?}");
}

// A generic operation named as a value is a use: two values of one
// argument list are one instantiation (01 §05.06).
#[test]
fn accepts_recording_an_operation_value_once_per_argument_list() {
    let project = TempProject::with_files(
        "typecheck",
        "type Pair<T> = { first: T; } impl<T> Pair<T> = { let pick<U>(this, move u: U): U; }",
        "impl<T> Pair<T> = { let pick<U>(this, move u: U): U { return u; } }\
         let main(): bool {\
           let p = Pair { first: 1i32; };\
           let f = Pair.pick::<bool>; let g = Pair.pick::<bool>; let h = Pair.pick::<i32>;\
           let a = h(p, 2i32);\
           return f(p, g(p, true));\
         }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let picks: Vec<_> = checked
        .instantiations
        .iter()
        .filter(|instantiation| {
            // `pick` has the impl's `T` and its own `U`; the prelude's
            // methods instantiated at `i32` have one.
            matches!(instantiation.generic, Generic::Method(_))
                && instantiation.arguments.len() == 2
                && instantiation.arguments.first()
                    == Some(&Type::Integer {
                        signed: true,
                        bits: 32,
                    })
        })
        .map(|instantiation| format!("{:?}", instantiation.arguments))
        .collect();
    assert_eq!(picks.len(), 2, "{picks:?}");
}
