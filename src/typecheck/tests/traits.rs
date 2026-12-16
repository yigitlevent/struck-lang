use super::*;

#[test]
fn rejects_record_updates_and_keeps_default_literal_types_explicit() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Point = { x: i32; y: i32; }");
    project.write(
        "src/main.sr",
        "let update(move point: Point): Point { return Point { x: 2; ...point; }; }\
         let hex(): i32 { return 0x1f32; }\
         let widen(): f64 { return 1; }",
    );
    let checked = project.check();
    assert_eq!(
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "T0002")
            .count(),
        1,
        "{:?}",
        checked.diagnostics
    );
}

#[test]
fn accepts_resolving_record_field_types_in_the_defining_module() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Coord = { value: bool; }");
    project.write(
        "src/main.sr",
        "import z_geometry(Point);\
         let get(move point: Point): i32 { return point.value; }",
    );
    project.write("types/z_geometry.srd", "type Point = { pub value: i32; }");
    project.write("src/z_geometry.sr", "let HELPER = 1;");
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
}

#[test]
fn rejects_resolving_field_constraints_after_parameter_types_are_inferred() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Point = { value: i32; }");
    project.write(
        "src/main.sr",
        "let get(point) { return point.value; }\
         let main(move point: Point): i32 { return get(move point); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);

    let invalid = TempProject::new("typecheck");
    invalid.write(
        "src/main.sr",
        "let get(value) { return value.missing; }\
         let main() { return get(1); }",
    );
    let checked = invalid.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0006"));
}

#[test]
fn rejects_impl_on_schema_type() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type schema Color = { r: f32; g: f32; }\
         impl Color = { let brighten(this): Color; }",
    );
    project.write(
        "src/main.sr",
        "impl Color = { let brighten(this): Color { return this; } }",
    );
    let checked = project.check();
    assert!(
        checked
            .diagnostics
            .iter()
            .any(|d| d.code == "T0021" || d.code == "T0012"),
        "impl on schema type should be rejected; got {:?}",
        checked.diagnostics
    );
}

#[test]
fn accepts_bare_this_as_defaulting_to_shared_receiver() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Rectangle = { width: f32; }\
         impl Rectangle = { let widthValue(this): f32; }",
    );
    project.write(
        "src/main.sr",
        "impl Rectangle = { let widthValue(this): f32 { return this.width; } }\
         let getRect(): Rectangle { return Rectangle { width: 1.0; }; }\
         let main(): f32 { let r = getRect(); return r.widthValue(); }",
    );
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    assert!(checked
        .expressions
        .iter()
        .any(|ex| ex.ty == Type::Float { bits: 32 }));
}

// `&dyn Fn` borrows a closure or a function value.
#[test]
fn accepts_calling_through_a_dyn_fn_reference() {
    let diagnostics = check_source(
        "",
        "let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }\
         let main(): i32 {\
            let offset = 3;\
            let add = (y: i32) => { return y + offset; };\
            let first = apply(add, 2);\
            return apply((y: i32) => { return y * 2; }, first);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A read parameter reads a `dyn Fn` (02 §06.01.06 "Modes"); a `move`
// parameter would take one by value.
#[test]
fn rejects_a_dyn_fn_type_by_value() {
    let diagnostics = check_source("", "let apply(f: dyn Fn(i32) -> i32): i32 { return f(1); }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let apply(move f: dyn Fn(i32) -> i32): i32 { return 1; }",
    );
    assert_eq!(codes(&diagnostics), ["T0034"], "{diagnostics:?}");
}

#[test]
fn rejects_a_schema_field_typed_dyn_fn_by_value() {
    let project = TempProject::with_files(
        "typecheck",
        "type Bin = { value: dyn Fn(i32) -> i32; }",
        "let main(): i32 { return 1; }",
    );
    let checked = project.check();
    let codes: Vec<&str> = checked
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert_eq!(codes, ["T0034"], "{:?}", checked.diagnostics);
}

#[test]
fn rejects_a_used_dyn_fn_field_by_value_once() {
    let project = TempProject::with_files(
        "typecheck",
        "type Holder = | Run { call: dyn Fn(i32) -> i32; } | Idle;",
 "let first(move h: Holder): i32 { return match (h) { Run r => { r.call(1) + r.call(2) } Idle => { 0 } }; }",
    );
    let checked = project.check();
    let count = checked
        .diagnostics
        .iter()
        .filter(|d| d.code == "T0034")
        .count();
    assert_eq!(count, 1, "{:?}", checked.diagnostics);
}

#[test]
fn accepts_bounds_in_where_clauses() {
    let diagnostics = check_source(
        "",
        "let larger<T>(a: T, b: T): T where T: Ord + Copy { if (a < b) { return b; } return a; }\
         let main(): f64 { return larger(1.5f64, 2.5); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_type_arguments_that_do_not_satisfy_a_bound() {
    let diagnostics = check_source(
        GENERIC_TYPES,
        "let larger<T: Ord>(move a: T, move b: T): bool { return a < b; }\
         let duplicate<T>(value: T): T where T: Copy { return value; }\
         let main(move p: Plain, move q: Plain, move r: Plain) {\
            let ordered = larger(move p, move q);\
            let copied = duplicate(move r);\
            let fine = larger(1, 2);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0037", "T0037"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Ord") && diagnostics[1].message.contains("Copy"),
        "{diagnostics:?}"
    );
}

// `Box` is compiler-known: only `Box.new` builds one, and only its argument
// may be a `dyn Fn` by value.
#[test]
fn rejects_building_a_box_without_box_new_or_a_bare_dyn_fn_elsewhere() {
    let diagnostics = check_source("", "let main() { let b: Box<i32> = Box {}; }");
    assert_eq!(codes(&diagnostics), ["T0039"], "{diagnostics:?}");
    let diagnostics = check_source(
        "type Pair<T, U = i32> = { first: T; second: U; }",
        "let take(p: Pair<dyn Fn(i32) -> i32>) { }",
    );
    assert_eq!(codes(&diagnostics), ["T0034"], "{diagnostics:?}");
}

#[test]
fn accepts_calling_trait_methods_on_a_concrete_type() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             impl Circle = {{ when Shape2d {{ }} }}\
             impl Counter = {{ when Stream {{ type Item = i32; }} }}\
             impl Meters = {{ when Convert<f32> {{ }} }}"
        ),
        "impl Circle = { when Shape2d { let area(this) { return this.radius * this.radius; } } }\
         impl Counter = { when Stream { let next(this) {\
            this.count = this.count + 1;\
            let item: Self.Item = this.count;\
            return Option.Some { value: item };\
         } } }\
         impl Meters = { when Convert<f32> { let from(value) { return { value: value }; } } }\
         let main(): f32 {\
            let circle: Circle = { radius: 2.0; };\
            let mut counter: Counter = { count: 0; };\
            let next: Option<i32> = counter.next();\
            let meters = Meters.from(1.5);\
            return circle.area() + meters.value;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_an_impl_missing_a_trait_method_or_associated_type() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             impl Circle = {{ when Shape2d; }}\
             impl Counter = {{ when Stream {{ let next(mut this): Option<i32>; }} }}"
        ),
        "impl Counter = { when Stream { let next(this) { return Option.None; } } }",
    );
    assert_eq!(codes(&diagnostics), ["T0040", "T0040"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("area"), "{diagnostics:?}");
    assert!(diagnostics[1].message.contains("Item"), "{diagnostics:?}");
}

#[test]
fn rejects_an_impl_item_the_trait_does_not_declare() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             impl Circle = {{ when Shape2d {{ type Item = i32; let perimeter(this): f32; }} }}\
             impl Circle = {{ type Unit = f32; }}"
        ),
        "impl Circle = { when Shape2d {\
            let area(this) { return 1.0; }\
            let perimeter(this) { return 2.0; }\
         } }",
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0041", "T0041", "T0041"],
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_an_impl_method_whose_signature_differs_from_the_trait() {
    for (signature, body) in [
        ("let area(this): f64;", "let area(this) { return 1.0; }"),
        ("let area(mut this): f32;", "let area(this) { return 1.0; }"),
        (
            "let area(this, scale: f32): f32;",
            "let area(this, scale) { return scale; }",
        ),
    ] {
        let diagnostics = check_source(
            &format!("{TRAITS} impl Circle = {{ when Shape2d {{ {signature} }} }}"),
            &format!("impl Circle = {{ when Shape2d {{ {body} }} }}"),
        );
        assert_eq!(
            codes(&diagnostics),
            ["T0042"],
            "{signature}: {diagnostics:?}"
        );
        assert_eq!(diagnostics[0].related.len(), 1, "{diagnostics:?}");
    }
    // `Self.Item` in the trait is the impl's binding.
    let diagnostics = check_source(
        &format!(
            "{TRAITS} impl Counter = {{ when Stream {{ type Item = i32; let next(mut this): Option<bool>; }} }}"
        ),
        "impl Counter = { when Stream { let next(this) { return Option.None; } } }",
    );
    assert_eq!(codes(&diagnostics), ["T0042"], "{diagnostics:?}");
}

#[test]
fn rejects_wrong_trait_argument_counts() {
    for (trait_ref, signature, body) in [
        (
            "Convert",
            "let from(value: f32): Self;",
            "let from(value) { return { value: value }; }",
        ),
        (
            "Convert<f32, i32>",
            "let from(value: f32): Self;",
            "let from(value) { return { value: value }; }",
        ),
        (
            "Shape2d<i32>",
            "let area(this): f32;",
            "let area(this) { return 1.0; }",
        ),
    ] {
        let diagnostics = check_source(
            &format!("{TRAITS} impl Meters = {{ when {trait_ref} {{ {signature} }} }}"),
            &format!("impl Meters = {{ when {trait_ref} {{ {body} }} }}"),
        );
        assert!(
            codes(&diagnostics).contains(&"T0035"),
            "{trait_ref}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_trait_used_as_a_type() {
    let diagnostics = check_source(TRAITS, "let take(shape: Shape2d) { }");
    assert_eq!(codes(&diagnostics), ["T0043"], "{diagnostics:?}");
}

// Method lookup through bounds, bound satisfaction,
// several impls of one generic trait, and associated type bounds.
const BOUND_IMPLS: &str = "impl Circle = { when Shape2d; }\
     impl Counter = { when Stream { type Item = i32; } }\
     impl Meters = { when Convert<f32>; }";
const BOUND_BODIES: &str = "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
     impl Counter = { when Stream { let next(this) { return Option.Some { value: this.count }; } } }\
     impl Meters = { when Convert<f32> { let from(value) { return { value: value }; } } }";

#[test]
fn accepts_calling_trait_methods_through_bounds() {
    let diagnostics = check_source(
        &format!("{TRAITS}{BOUND_IMPLS}"),
        &format!(
            "{BOUND_BODIES}\
             let area<S: Shape2d>(shape: S): f32 {{ return shape.area(); }}\
             let first<S: Stream<Item = E>, E>(mut s: S): Option<E> {{ return s.next(); }}\
             let convert<T>(value: f32): T where T: Convert<f32> {{ return T.from(value); }}\
             let main(): f32 {{\
                let circle: Circle = {{ radius: 2.0; }};\
                let mut counter: Counter = {{ count: 0; }};\
                let next: Option<i32> = first(mut counter);\
                let again = first(mut counter);\
                let meters: Meters = convert(1.5);\
                return area(circle) + meters.value;\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_method_no_bound_declares() {
    let diagnostics = check_source(
        TRAITS,
        "let area<S>(shape: S): f32 { return shape.area(); }\
         let perimeter<S: Shape2d>(shape: S): f32 { return shape.perimeter(); }",
    );
    assert_eq!(codes(&diagnostics), ["T0036", "T0036"], "{diagnostics:?}");
    // The one trait that declares `area` is the bound to add.
    assert!(
        diagnostics[0].message.contains("S: Shape2d"),
        "{diagnostics:?}"
    );
}

// An associated type the bound leaves open is the projection `S.Item`
// (01 §05.06).
#[test]
fn accepts_an_associated_type_the_bound_leaves_unpinned() {
    let diagnostics = check_source(
        TRAITS,
        "let first<S: Stream>(mut s: S): unit { let item: Option<S.Item> = s.next(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_type_arguments_that_miss_a_trait_bound() {
    let diagnostics = check_source(
        &format!("{TRAITS}{BOUND_IMPLS}"),
        &format!(
            "{BOUND_BODIES}\
             let area<S: Shape2d>(shape: S): f32 {{ return shape.area(); }}\
             let first<S: Stream<Item = E>, E>(mut s: S): Option<E> {{ return s.next(); }}\
             let main() {{\
                let meters: Meters = {{ value: 1.0; }};\
                let wrong = area(meters);\
                let mut counter: Counter = {{ count: 0; }};\
                let item = first::<Counter, bool>(mut counter);\
             }}"
        ),
    );
    assert_eq!(codes(&diagnostics), ["T0037", "T0037"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Shape2d")
            && diagnostics[1].message.contains("Stream<Item = bool>"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_call_no_impl_or_several_impls_accept() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             impl Meters = {{ when Convert<i32> {{ }} }}\
             impl Meters = {{ when Convert<i64>; }}"
        ),
        "impl Meters = { when Convert<i32> { let from(value) { return { value: 1.0 }; } } }\
         impl Meters = { when Convert<i64> { let from(value) { return { value: 2.0 }; } } }\
         let main() {\
            let none = Meters.from(true);\
            let both = Meters.from(1);\
            let typed = Meters.from(1i64);\
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0045", "T0046"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Convert<i32>")
            && diagnostics[1].message.contains("Convert<i64>"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_an_associated_type_binding_that_misses_its_bound() {
    let diagnostics = check_source(
        "type Circle = { radius: f32; }\
         trait Holder = { type Item: Copy; let get(this): Self.Item; }\
         trait Scaled<T: Ord> = { let scale(this): T; }\
         impl Circle = { when Holder { type Item = Circle; } }\
         impl Circle = { when Scaled<UnorderedSet<i32>>; }",
        "impl Circle = { when Holder { let get(this) { return { radius: this.radius }; } } }\
         impl Circle = { when Scaled<UnorderedSet<i32>> { let scale(this) { return UnorderedSet.new(); } } }",
    );
    assert_eq!(codes(&diagnostics), ["T0037", "T0037"], "{diagnostics:?}");
}

// One impl of a trait, at one set of arguments,
// per type.
#[test]
fn rejects_two_impls_of_one_trait_for_one_type() {
    let diagnostics = check_source(
        &format!(
            "{TRAITS}\
             trait Pair<T, U = T> = {{ let left(this): T; }}\
             impl Circle = {{ when Shape2d {{ }} }}\
             impl Circle = {{ when Shape2d {{ }} }}\
             impl Meters = {{ when Convert<f32> {{ }} }}\
             impl Meters = {{ when Convert<bool>; }}\
             impl Counter = {{ when Pair<i32> {{ }} }}\
             impl Counter = {{ when Pair<i32, i32> {{ }} }}"
        ),
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         impl Meters = { when Convert<f32> { let from(value) { return { value: value }; } } }\
         impl Meters = { when Convert<bool> { let from(value) { return { value: 1.0 }; } } }\
         impl Counter = { when Pair<i32> { let left(this) { return this.count; } } }\
         impl Counter = { when Pair<i32, i32> { let left(this) { return this.count; } } }",
    );
    assert_eq!(codes(&diagnostics), ["T0047", "T0047"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("Shape2d")
            && diagnostics[1].message.contains("Pair<i32, i32>"),
        "{diagnostics:?}"
    );
}

// The orphan rule lets the project implement its own
// trait for a builtin type.
#[test]
fn accepts_a_project_trait_implemented_for_a_builtin_type() {
    let diagnostics = check_source(
        "trait Double = { let double(this): Self; }\
         trait Zero = { let zero(): Self; }\
         impl i32 = { when Double; }\
         impl f32 = { when Zero; }",
        "impl i32 = { when Double { let double(this) { return this + this; } } }\
         impl f32 = { when Zero { let zero() { return 0.0; } } }\
         let twice<T: Double>(move value: T): T { return value.double(); }\
         let main(): f32 {\
            let x: i32 = 2;\
            let four: i32 = x.double();\
            let eight: i32 = twice(four);\
            return f32.zero();\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `@dyn` traits and `dyn Trait` types.
const DYN_TRAITS: &str = "type Circle = { radius: f32; }\
     type Square = { side: f32; }\
     type Counter = { count: i32; }\
     @dyn trait Shape2d = { let area(this): f32; }\
     @dyn trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
     impl Circle = { when Shape2d; }\
     impl Square = { when Shape2d; }\
     impl Counter = { when Stream { type Item = i32; } }";

const DYN_BODIES: &str =
    "impl Circle = { when Shape2d { let area(this) { return this.radius * this.radius; } } }\
     impl Square = { when Shape2d { let area(this) { return this.side * this.side; } } }\
     impl Counter = { when Stream { let next(this) {\
        this.count = this.count + 1;\
        return Option.Some { value: this.count };\
     } } }";

#[test]
fn accepts_calling_methods_through_a_dyn_trait_reference() {
    let diagnostics = check_source(
        DYN_TRAITS,
        &format!(
            "{DYN_BODIES}\
             let total(a: dyn Shape2d, b: dyn Shape2d): f32 {{ return a.area() + b.area(); }}\
             let first(mut s: dyn Stream<Item = i32>): Option<i32> {{ return s.next(); }}\
             let main(): f32 {{\
                let circle: Circle = {{ radius: 2.0; }};\
                let square: Square = {{ side: 3.0; }};\
                let mut counter: Counter = {{ count: 0; }};\
                let shape: View<dyn Shape2d> = circle;\
                let item: Option<i32> = first(mut counter);\
                return total(shape, square);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_record_literal_passed_to_a_dyn_trait_parameter() {
    let diagnostics = check_source(
        DYN_TRAITS,
        &format!(
            "{DYN_BODIES}\
             let area(shape: dyn Shape2d): f32 {{ return shape.area(); }}\
             let main(): f32 {{\
                return area(Circle {{ radius: 2.0 }}) + area(Square {{ side: 1.0 }});\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_dyn_trait_with_a_method_that_cannot_be_called_dynamically() {
    let diagnostics = check_source(
        "@dyn trait Make = { let make(value: f32): Self; }\
         @dyn trait Consume = { let take(this: Self): i32; }\
         @dyn trait Compare = { let same(this, other: Self): bool; }\
         @dyn trait Fine = { type Item; let area(this): f32; let grow(mut this): Self.Item; }",
        "",
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0050", "T0050", "T0050"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].message.contains("`make`")
            && diagnostics[1].message.contains("`take`")
            && diagnostics[2].message.contains("`same`"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_dyn_types_the_trait_does_not_allow() {
    let diagnostics = check_source(
        &format!("{DYN_TRAITS} trait Plain = {{ let area(this): f32; }}"),
        &format!(
            "{DYN_BODIES}\
             let a(s: dyn Plain) {{ }}\
             let b(s: dyn Circle) {{ }}\
             let c(mut s: dyn Stream) {{ }}\
             let d(s: dyn Shape2d<Item = i32>) {{ }}\
             let e(move s: dyn Shape2d) {{ }}\
             let f(): f32 {{\
                let counter: Counter = {{ count: 0; }};\
                let shape: View<dyn Shape2d> = counter;\
                return 0.0;\
             }}"
        ),
    );
    let mut found = codes(&diagnostics);
    found.sort();
    assert_eq!(
        found,
        ["T0002", "T0041", "T0044", "T0048", "T0048", "T0049"],
        "{diagnostics:?}"
    );
}

// A `mut this` method borrows its receiver mutably, so the receiver must be
// a writable place: a `mut` binding, a `mut` parameter or a `ViewMut`
// (01 §05.02).
const BUMP: &str = "type Counter = { count: i32; }\
     trait Step = { let bump(mut this): unit; }\
     @dyn trait Tick = { let tick(mut this): unit; }\
     impl Counter = { let add(mut this, by: i32): unit; let get(this): i32; }\
     impl Counter = { when Step; }\
     impl Counter = { when Tick; }";

const BUMP_BODIES: &str = "impl Counter = {\
        let add(this, by) { this.count = this.count + by; }\
        let get(this) { return this.count; }\
     }\
     impl Counter = { when Step { let bump(this) { this.add(1); } } }\
     impl Counter = { when Tick { let tick(this) { this.add(1); } } }";

#[test]
fn accepts_mutating_methods_on_writable_receivers() {
    let diagnostics = check_source(
        BUMP,
        &format!(
            "{BUMP_BODIES}\
             let local(): i32 {{ let mut c = Counter {{ count: 0; }}; c.add(2); c.bump(); c.tick(); return c.get(); }}\
             let through(mut c: Counter): i32 {{ c.add(1); c.bump(); return c.get(); }}\
             let bound<T: Step>(mut s: T): unit {{ s.bump(); }}\
             let dynamic(mut t: dyn Tick) {{ t.tick(); }}\
             let read(c: Counter): i32 {{ return c.get(); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_mutating_methods_on_receivers_that_cannot_be_written() {
    let diagnostics = check_source(
        BUMP,
        &format!(
            "{BUMP_BODIES}\
             let local() {{ let c = Counter {{ count: 0; }}; c.add(2); }}\
             let shared(c: Counter) {{ c.add(1); }}\
             let bound<T: Step>(s: T): unit {{ s.bump(); }}\
             let dynamic(t: dyn Tick) {{ t.tick(); }}\
             let inherent(c: Counter) {{ c.bump(); }}"
        ),
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0073", "T0073", "T0073", "T0073", "T0073"],
        "{diagnostics:?}"
    );
}

// Operators on user types go through the prelude's
// operator traits (01 §05.04).
const OPERATORS: &str = "type Vec2 = { x: f32; y: f32; }\
     type Version = { major: i32; }\
     type Grid = { cell: i32; }\
     @dyn trait Area = { let area(this): f32; }\
     type Plain = { value: i32; shape: Box<dyn Area>; }\
     impl Vec2 = { when Add { type Output = Vec2; } }\
     impl Vec2 = { when Mul<f32> { type Output = Vec2; } }\
     impl Vec2 = { when Neg { type Output = Vec2; } }\
     impl Vec2 = { when AddAssign; }\
     impl Version = { when Eq; }\
     impl Version = { when Ord; }\
     impl Grid = { when Index<i32> { type Output = i32; } }\
     impl Grid = { when IndexMut<i32> { type Output = i32; } }";

const OPERATOR_BODIES: &str = "impl Vec2 = { when Add { let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; } } }\
     impl Vec2 = { when Mul<f32> { let mul(this, other) { return Vec2 { x: this.x * other; y: this.y * other; }; } } }\
     impl Vec2 = { when Neg { let neg(this) { return Vec2 { x: -this.x; y: -this.y; }; } } }\
     impl Vec2 = { when AddAssign { let addAssign(this, other) { this.x += other.x; this.y += other.y; } } }\
     impl Version = { when Eq { let eq(this, other) { return this.major == other.major; } } }\
     impl Version = { when Ord { let cmp(this, other) {\
        if (this.major < other.major) { return Ordering.Less; }\
        if (this.major > other.major) { return Ordering.Greater; }\
        return Ordering.Equal;\
     } } }\
     impl Grid = { when Index<i32> { let index(this, at) { return this.cell; } } }\
     impl Grid = { when IndexMut<i32> { let indexMut(this, at) { return this.cell; } } }";

#[test]
fn accepts_operators_on_user_types_through_their_impls() {
    let diagnostics = check_source(
        OPERATORS,
        &format!(
            "{OPERATOR_BODIES}\
             let use(move a: Vec2, move b: Vec2, move v: Version, move w: Version, move g: Grid): f32 {{\
                let mut c: Vec2 = a + b;\
                c += Vec2 {{ x: 1.0; y: 1.0; }};\
                let d: Vec2 = -c * 2.0;\
                let equal: bool = v == w;\
                let older: bool = v < w && w >= v && v != w;\
                let mut h = g;\
                h[0] = h[1] + 1;\
                let cell: i32 = h[2];\
                return d.x;\
             }}\
             let sum<T: Add<Output = T>>(move a: T, move b: T): T {{ return a + b; }}\
             let larger<T: Ord + Copy>(a: T, b: T): T {{ if (a < b) {{ return b; }} return a; }}\
             let same<T: Eq>(a: T, b: T): bool {{ return a == b; }}\
             let calls(move v: Version): bool {{\
                let total: Vec2 = sum(Vec2 {{ x: 1.0; y: 2.0; }}, Vec2 {{ x: 3.0; y: 4.0; }});\
                let n: i32 = sum(1, 2) + larger(3, 4);\
                return same(v, v) && same(n, n);\
             }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_operators_a_user_type_does_not_implement() {
    let diagnostics = check_source(
        OPERATORS,
        &format!(
            "{OPERATOR_BODIES}\
             let missing(move a: Vec2, move p: Plain, move q: Plain, move g: Grid) {{\
                let difference = a - a;\
                let squared = a * a;\
                let same = p == q;\
                let older = p < q;\
                let negated = -p;\
                let read = p[0];\
             }}"
        ),
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0051", "T0051", "T0051", "T0051", "T0051", "T0051"],
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_operators_a_type_parameter_is_not_bounded_for() {
    let diagnostics = check_source(
        "type Version = { major: i32; }",
        "let same<T>(a: T, b: T): bool { return a == b; }\
         let sum<T>(move a: T, move b: T): T { return a + b; }\
         let call(): bool { let v = Version { major: 1; }; return same(v, v); }",
    );
    assert!(
        codes(&diagnostics)
            .iter()
            .filter(|code| **code == "T0036")
            .count()
            == 2,
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_writing_through_an_index_without_index_mut() {
    let diagnostics = check_source(
        "type Grid = { cell: i32; }\
         impl Grid = { when Index<i32> { type Output = i32; } }",
        "impl Grid = { when Index<i32> { let index(this, at) { return this.cell; } } }\
         let write(move g: Grid) { let mut h = g; h[0] = 1; }",
    );
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("IndexMut"),
        "{diagnostics:?}"
    );
}

// `Copy` and `Clone` for user types.
const COPY_TYPES: &str = "type Point = { x: i32; y: f32; }\
     impl Point = { when Copy; }\
     type Line = { start: Point; end: Point; }\
     impl Line = { when Copy; }\
     type Dir = | Up | Down | Step { by: i32; }\
     impl Dir = { when Copy; }\
     type Ticket = { id: i32; }\
     impl Ticket = { when Clone; }";

#[test]
fn accepts_copy_and_clone_impls_on_user_types() {
    let diagnostics = check_source(
        COPY_TYPES,
        "impl Ticket = { when Clone { let clone(this) { return Ticket { id: this.id; }; } } }\
         let twice<T: Copy>(value: T): T { return value; }\
         let copied<T: Clone>(value: T): T { return value.clone(); }\
         let use(l: Line, d: Dir, move h: Ticket): i32 {\
            let p: Point = twice(l.start);\
            let e: Dir = twice(d);\
            let three = 3;\
            let n: i32 = copied(three);\
            let k: Ticket = copied(h);\
            return p.x + n + k.id;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_copy_impls_on_types_with_a_non_copy_field_or_a_drop() {
    let diagnostics = check_source(
        "type Owner = { inner: Box<i32>; }\
         impl Owner = { when Copy; }\
         type Holder = { handle: Ticket; }\
         impl Holder = { when Copy; }\
         type Choice = | Empty | Full { handle: Ticket; }\
         impl Choice = { when Copy; }\
         type Outer = { holder: Holder; }\
         impl Outer = { when Copy; }\
         type Guard = { id: i32; }\
         impl Guard = { let drop(mut this): unit; }\
         impl Guard = { when Copy; }\
         type Ticket = { id: i32; }",
        "impl Guard = { let drop(mut this) {} }",
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0052", "T0052", "T0052", "T0052", "T0052"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics.iter().any(|d| d.message.contains("drop")),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_a_copy_bound_a_non_copy_user_type_misses() {
    let diagnostics = check_source(
        "type Ticket = { id: i32; }",
        "let twice<T: Copy>(value: T): T { return value; }\
         let use(move h: Ticket): Ticket { return twice(move h); }",
    );
    assert_eq!(codes(&diagnostics), ["T0037"], "{diagnostics:?}");
}

#[test]
fn rejects_arguments_that_miss_an_fn_bound() {
    let diagnostics = check_source(
        "",
        &format!(
            "{FN_GENERICS}\
             let flip(b: bool): bool {{ return !b; }}\
             let other<G: Fn(bool) -> bool>(move g: G): i32 {{ return apply(move g, 1); }}\
             let main(): i32 {{\
                let a = apply(flip, 1);\
                let b = apply(5, 1);\
                let c = apply((x: i32, y: i32) => {{ return x + y; }}, 1);\
                return a + b + c;\
             }}"
        ),
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0037", "T0037", "T0037", "T0037"],
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_two_fn_bounds_on_one_parameter() {
    let diagnostics = check_source(
        "",
        "let both<F: Fn(i32) -> i32 + Fn(bool) -> bool>(move f: F): i32 { return f(1); }",
    );
    assert_eq!(codes(&diagnostics), ["T0053"], "{diagnostics:?}");
}

#[test]
fn rejects_impl_parameters_an_impl_does_not_pin() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         type Plain = { v: i32; }\
         trait Marker = {}\
         impl Pair<i32> = {}\
         impl<T> Plain = {}\
         impl<T> i32 = { when Marker; }\
         impl<T, U> Pair<T> = {}",
        "",
    );
    assert_eq!(
        codes(&diagnostics),
        ["T0054", "T0055", "T0055", "T0055"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[0].message.contains("impl<T> Pair<T>"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_a_blanket_impl_method_on_a_bounded_type_parameter() {
    let diagnostics = check_source(
        GENERIC_IMPLS,
        &format!(
            "{GENERIC_IMPL_BODIES}\
             let shout<T: Echo>(x: T): char {{ return x.loud(); }}\
             let main(): char {{ let five: i32 = 5; return shout(five); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A `.sr` body takes the bounds and `where` clause its
// `.srd` signature gives its type parameters, so it can call through them.
#[test]
fn accepts_a_method_body_calling_through_its_signature_bounds() {
    let diagnostics = check_source(
        "type Pair<T> = { a: T; b: T; }\
         trait Echo = { let echo(this): char; }\
         impl i32 = { when Echo; }\
         impl<T> Pair<T> = {\
            let apply<U, F: Fn(move T) -> U>(move pair: Self, move f: F): U;\
            let twice<F: Fn(i32) -> i32>(this, move f: F): i32;\
            let shown<U>(this, move u: U): char where U: Echo;\
            let shownToo<U: Echo>(this, move u: U): char;\
         }",
        "impl i32 = { when Echo { let echo(this) { return 'n'; } } }\
         impl<T> Pair<T> = {\
            let apply<U, F>(pair, f) { return f(move pair.a); }\
            let twice<F>(this, f) { return f(1); }\
            let shown<U>(this, u) { return u.echo(); }\
            let shownToo<U>(this, u) { return u.echo(); }\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A builtin type's operator-trait and `Clone` methods
// can be called by name.
#[test]
fn accepts_operator_trait_methods_by_name_on_builtins() {
    let diagnostics = check_source(
        "",
        "let main(a: i32, n: i32, x: f32, y: f32): unit {\
            let o: Ordering = a.cmp(n);\
            let same: bool = x.eq(y);\
            let sum: i32 = a.add(n);\
            let cloned: i32 = n.clone();\
            let negated: f32 = x.neg();\
            let flipped: bool = true.not();\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_an_operator_trait_method_a_builtin_lacks() {
    let diagnostics = check_source("", "let main(): unit { let r = true.add(false); }");
    assert_eq!(codes(&diagnostics), ["T0006"], "{diagnostics:?}");
    let diagnostics = check_source("", "let main(a: i32): unit { let o: bool = a.cmp(a); }");
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
}

// `addAssign` by name takes `mut this`, so
// the receiver must be `mut` (T0024, as for any such method).
#[test]
fn rejects_add_assign_by_name_on_an_immutable_builtin() {
    let diagnostics = check_source("", "let main(): unit { let n = 1; n.addAssign(2); }");
    assert_eq!(codes(&diagnostics), ["T0073"], "{diagnostics:?}");
    let diagnostics = check_source("", "let main(): unit { let mut n = 1; n.addAssign(2); }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A generic function bounds on the arithmetic traits.
#[test]
fn accepts_a_bound_on_an_arithmetic_trait() {
    let diagnostics = check_source(
        "",
        "let double<T: WrappingArithmetic + Copy>(x: T): T { return x.wrappingAdd(x); }\
         let main(a: u16): unit { let r: u16 = double(a); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let diagnostics = check_source(
        "",
        "let double<T: WrappingArithmetic + Copy>(x: T): T { return x.wrappingAdd(x); }\
         let main(a: f64): unit { let r = double(a); }",
    );
    assert_eq!(codes(&diagnostics), ["T0037"], "{diagnostics:?}");
}

// A record field may own a `dyn Trait` whatever order the declarations
// come in.
#[test]
fn accepts_a_dyn_trait_in_a_record_field() {
    let diagnostics = check_source(
        "type H = { s: Box<dyn Echo>; } @dyn trait Echo = { let echo(this): i32; }",
        "let take(move h: H): unit { }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Only the outermost type of an impl target may be unsized; a `str`
// inside it is a view (02 §06.01.07).
#[test]
fn accepts_a_view_as_a_type_argument_in_an_impl_target() {
    let diagnostics = check_source(
        "trait Echo = { let echo(this): i32; } \
         impl Option<str> = { when Echo; }",
        "impl Option<str> = { when Echo { let echo(this) { return 0; } } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let diagnostics = check_source(
        "trait Echo = { let echo(this): i32; } \
         impl Option<View<str>> = { when Echo; }",
        "impl Option<View<str>> = { when Echo { let echo(this) { return 0; } } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A tuple of `Copy` elements is `Copy`; one holding a `Vec` moves.
#[test]
fn rejects_a_tuple_copy_only_when_every_element_is() {
    let accepted = check_source(
        "",
        "let main(): i32 { let t = (1, true); let u = t; let (a, _) = t; return a; }",
    );
    assert!(accepted.is_empty(), "{accepted:?}");
    let diagnostics = check_source(
        "",
        "let main(): i32 { let v: Vec<i32> = Vec.new(); let t = (1, v); \
         let u = t; let (a, _) = t; return a; }",
    );
    assert!(has_code(&diagnostics, "O0001"), "{diagnostics:?}");
}

// Trait default method bodies.
const DEFAULTS: &str = "type Circle = { radius: f32; }\
     type Square = { side: f32; }\
     trait Shape2d = {\
        let area(this): f32;\
        let describe(this): f32 { return this.area() * 2.0; }\
     }";

// The body is checked once, in the trait, against `Self: Shape2d`.
#[test]
fn accepts_a_default_body_that_calls_another_trait_method() {
    let diagnostics = check_source(DEFAULTS, "let main(): i32 { return 0; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_default_body_with_a_type_error() {
    let types = "type Circle = { radius: f32; }\
         type Square = { side: f32; }\
         trait Shape2d = {\
            let area(this): f32;\
            let describe(this): f32 { let flag: bool = this.area(); return 1.0; }\
         }\
         impl Circle = { when Shape2d; }\
         impl Square = { when Shape2d; }";
    let diagnostics = check_source(
        types,
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         impl Square = { when Shape2d { let area(this) { return this.side; } } }\
         let main(): f32 { let c: Circle = { radius: 1.0; }; let s: Square = { side: 1.0; }; return c.describe() + s.describe(); }",
    );
    // Reported once, however many impls inherit the body.
    assert_eq!(codes(&diagnostics), ["T0002"], "{diagnostics:?}");
    let at = types.find("this.area(); return").unwrap() as u32;
    assert_eq!(diagnostics[0].primary.start_byte, at, "{diagnostics:?}");
}

#[test]
fn rejects_a_default_body_calling_a_method_the_trait_lacks() {
    let types = "trait Shape2d = {\
            let area(this): f32;\
            let describe(this): f32 { return this.perimeter(); }\
         }";
    let diagnostics = check_source(types, "let main(): i32 { return 0; }");
    assert_eq!(codes(&diagnostics), ["T0036"], "{diagnostics:?}");
}

// In a default body `Self` is the implementing type as a type parameter, so
// `Self.unit()` calls the trait's associated function (01 §05.04.01).
#[test]
fn accepts_self_call_in_a_default_body() {
    let types = "trait Shape = {\
            let unit(): Self;\
            let area(this): f64;\
            let unitArea(): f64 { return Self.unit().area(); }\
         }";
    let diagnostics = check_source(types, "let main(): i32 { return 0; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// The trait knows neither the variants nor the fields of the type it is
// implemented for (01 §05.04.01).
#[test]
fn rejects_self_variant_in_a_default_body() {
    let types = "trait Shape = {\
            let unit(): Self;\
            let pick(): Self { return Self.Circle { radius: 1.0 }; }\
            let blank(): Self { return Self { side: 1.0 }; }\
         }";
    let project = TempProject::with_files("typecheck", types, "let main(): i32 { return 0; }");
    let mut resolved = resolve_project(&load_project(project.path()).unwrap());
    assert_eq!(
        codes(&resolved.diagnostics),
        ["R0007"],
        "`Self.Circle` names no associated type {:?}",
        resolved.diagnostics
    );
    let diagnostics = crate::driver::analyze(&mut resolved).diagnostics;
    assert_eq!(
        codes(&diagnostics),
        ["R0007", "T0008", "T0008"],
        "{diagnostics:?}"
    );
    assert!(
        diagnostics[2].message.contains("type parameter"),
        "the message says why the record cannot be built {diagnostics:?}"
    );
}

// Impls inherit the body.
#[test]
fn accepts_an_impl_that_leaves_out_a_default_method() {
    let diagnostics = check_source(
        &format!("{DEFAULTS} impl Circle = {{ when Shape2d {{ }} }}"),
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         let main(): f32 {\
            let c: Circle = { radius: 1.0; };\
            return c.describe();\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_an_impl_that_overrides_a_default_method() {
    let diagnostics = check_source(
        &format!("{DEFAULTS} impl Circle = {{ when Shape2d {{ }} }}"),
        "impl Circle = { when Shape2d {\
            let area(this) { return this.radius; }\
            let describe(this) { return 0.0; }\
         } }\
         let main(): f32 { let c: Circle = { radius: 1.0; }; return c.describe() + c.area(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_an_impl_missing_a_method_without_a_default() {
    let diagnostics = check_source(
        &format!("{DEFAULTS} impl Circle = {{ when Shape2d; }}"),
        "let main(): i32 { return 0; }",
    );
    assert_eq!(codes(&diagnostics), ["T0040"], "{diagnostics:?}");
    assert!(diagnostics[0].message.contains("area"), "{diagnostics:?}");
    assert!(
        !diagnostics[0].message.contains("describe"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_calling_an_inherited_method_through_a_bound() {
    let diagnostics = check_source(
        &format!("{DEFAULTS} impl Circle = {{ when Shape2d {{ }} }}"),
        "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
         let twice<S: Shape2d>(shape: S): f32 { return shape.describe(); }\
         let main(): f32 { let c: Circle = { radius: 1.0; }; return twice(c); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_an_inherited_method_of_a_blanket_impl() {
    let diagnostics = check_source(
        "type Circle = { radius: f32; }\
         trait Echo = { let echo(this): i32; }\
         trait Loud = { let loud(this): i32; let louder(this): i32 { return this.loud() * 2; } }\
         impl Circle = { when Echo; }\
         impl<T: Echo> T = { when Loud; }",
        "impl Circle = { when Echo { let echo(this) { return 1; } } }\
         impl<T: Echo> T = { when Loud { let loud(this) { return this.echo(); } } }\
         let main(): i32 { let c: Circle = { radius: 1.0; }; return c.louder(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A call through a generic trait records the trait's
// arguments, so later stages run the impl the checker picked.
const TWO_GROW_TYPES: &str = "type Meters = { value: i32; }\
     trait Grow<T> = {\
        let grow(this, move by: T): i32;\
        let growTwice(this, move by: T): i32 { return this.grow(move by) * 2; }\
     }\
     impl Meters = { when Grow<i32>; }\
     impl Meters = { when Grow<bool>; }";
const TWO_GROW_SOURCE: &str =
    "impl Meters = { when Grow<i32> { let grow(this, by) { return this.value + by; } } }\
     impl Meters = { when Grow<bool> { let grow(this, by) { return this.value; } } }\
     let main(): i32 { let m: Meters = { value: 1; }; return m.grow(3) + m.grow(true) + m.growTwice(true); }";

fn trait_arguments_at(
    checked: &TypeCheckOutput,
    path: &str,
    source: &str,
    needle: &str,
) -> Vec<Type> {
    let start = source.find(needle).expect("needle") as u32;
    checked
        .method_calls
        .values()
        .find(|call| call.range.path.ends_with(path) && call.range.start_byte == start)
        .unwrap_or_else(|| panic!("no call at {needle} {:?}", checked.method_calls))
        .trait_arguments
        .clone()
}

#[test]
fn accepts_recording_the_impl_an_overloaded_call_picks() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", TWO_GROW_TYPES);
    project.write("src/main.sr", TWO_GROW_SOURCE);
    let checked = project.check();
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let int = trait_arguments_at(&checked, "main.sr", TWO_GROW_SOURCE, "m.grow(3)");
    let boolean = trait_arguments_at(&checked, "main.sr", TWO_GROW_SOURCE, "m.grow(true)");
    let inherited = trait_arguments_at(&checked, "main.sr", TWO_GROW_SOURCE, "m.growTwice(true)");
    assert!(
        matches!(int.as_slice(), [Type::Integer { .. }]),
        "the i32 impl {int:?}"
    );
    assert_eq!(boolean, vec![Type::Bool], "the bool impl");
    assert_eq!(inherited, vec![Type::Bool], "the inherited bool impl");
}

#[test]
fn accepts_recording_the_trait_arguments_of_a_bound_call() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", TWO_GROW_TYPES);
    project.write("src/main.sr", TWO_GROW_SOURCE);
    let checked = project.check();
    let inside = trait_arguments_at(&checked, "main.srd", TWO_GROW_TYPES, "this.grow(move by)");
    assert!(
        matches!(inside.as_slice(), [Type::Parameter { .. }]),
        "the trait's own parameter {inside:?}"
    );
}

const TEXT_TRAIT: &str = "trait Text = { let size(this): usize; }";

// A type parameter is sized (02 §07.03), so `View<T>` never stands for
// `str` or `Slice<U>`: the impls don't overlap.
#[test]
fn accepts_a_reference_impl_beside_a_str_impl() {
    let found = check_codes(
        &format!(
            "{TEXT_TRAIT}\
             impl View<str> = {{ when Text {{ }} }}\
             impl View<Slice<i32>> = {{ when Text {{ }} }}\
             impl<T: Text> View<T> = {{ when Text {{ }} }}"
        ),
        "impl View<str> = { when Text { let size(this) { return 1; } } }\
         impl View<Slice<i32>> = { when Text { let size(this) { return 2; } } }\
         impl<T: Text> View<T> = { when Text { let size(this) { return 3; } } }",
    );
    assert!(found.is_empty(), "no overlap: {found:?}");
}

#[test]
fn rejects_two_reference_impls_that_overlap() {
    let found = check_codes(
        &format!(
            "{TEXT_TRAIT}\
             impl i32 = {{ when Text {{ }} }}\
             impl View<i32> = {{ when Text {{ }} }}\
             impl<T: Text> View<T> = {{ when Text {{ }} }}"
        ),
        "impl i32 = { when Text { let size(this) { return 0; } } }\
         impl View<i32> = { when Text { let size(this) { return 1; } } }\
         impl<T: Text> View<T> = { when Text { let size(this) { return 3; } } }",
    );
    assert_eq!(found, ["T0047"], "`&T` covers `&i32`: {found:?}");
}

// `String.with` needs its value's type to implement `Show` (02 §07.06).
#[test]
fn rejects_string_with_for_a_type_without_show() {
    let codes = check_codes(
        "@dyn trait Area = { let area(this): f32; }\
         type Point = { x: i32; shape: Box<dyn Area>; }",
        "let main(p: Point) { let s = String.with(String.new(), p); }",
    );
    assert_eq!(codes, ["T0037"], "{codes:?}");
}

#[test]
fn rejects_a_static_call_with_the_wrong_receiver_type() {
    let diagnostics = check_source(
        "type Circle = { pub radius: i32; } type Square = { pub side: i32; }\
         impl Circle = { let describe(this): i32; }",
        "impl Circle = { let describe(this): i32 { return this.radius; } }\
         let main(): i32 { let s = Square { side: 1; }; return Circle.describe(s); }",
    );
    assert!(has_code(&diagnostics, "T0002"), "{diagnostics:?}");
    assert!(!has_code(&diagnostics, "T0005"), "{diagnostics:?}");
}

// In an impl for a view, `Self` is the target as written, `View` and
// all, so `this` is a `View<str>`, a `View<Slice<i32>>` or a `View<P>`
// (01 §05.04.01).
#[test]
fn accepts_this_as_the_written_reference_in_a_reference_impl() {
    let found = check_codes(
        &format!(
            "{TEXT_TRAIT} type P = {{ pub a: usize; }}\
             impl View<str> = {{ when Text {{ }} }}\
             impl View<Slice<i32>> = {{ when Text {{ }} }}\
             impl View<P> = {{ when Text {{ }} }}"
        ),
        "impl View<str> = { when Text { let size(this) { let text: str = this; return String.len(text); } } }\
         impl View<Slice<i32>> = { when Text { let size(this) { let items: Slice<i32> = this; return Slice.len(items); } } }\
         impl View<P> = { when Text { let size(this) { let p: View<P> = this; return p.a; } } }",
    );
    assert!(found.is_empty(), "`this` is the written target: {found:?}");
}

// `Float` is a bound only `f32` and `f64` meet, and it gives what `Number`
// gives (01 §05.04.09).
const HALF: &str = "let half<T: Float>(x: T, two: T): T { return x / two; }";

#[test]
fn accepts_f32_and_f64_for_a_float_bound() {
    let source = format!(
        "{HALF}\
         let main(): i32 {{ let a: f32 = half(3.0, 2.0); let b: f64 = half(5.0, 2.0); return i32.fromLossy(b); }}"
    );
    let codes = crate::driver::test_helpers::check_codes("", &source);
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_an_integer_for_a_float_bound() {
    let source = format!("{HALF} let main(): i32 {{ return half(4, 2); }}");
    let codes = crate::driver::test_helpers::check_codes("", &source);
    assert_eq!(codes, ["T0037"], "{codes:?}");
}

#[test]
fn accepts_arithmetic_from_a_float_bound_alone() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let double<T: Float>(x: T): T { return x + x; }\
         let main(): f64 { return double(1.5); }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// 01 §05.04.09: every float type is signed, so `Float` gives `Neg`.
#[test]
fn accepts_negation_from_a_float_bound_alone() {
    let codes = crate::driver::test_helpers::check_codes(
        "",
        "let flip<T: Float>(x: T): T { return -x; }\
         let main(): f64 { return flip(1.5); }",
    );
    assert!(codes.is_empty(), "{codes:?}");
}

// 01 §05.04.02 "How an operator is resolved": an unsuffixed literal on the
// right takes the `Rhs` of the one impl whose `Rhs` is a number of its
// kind, through `+`, `+=` and a bound.
#[test]
fn accepts_a_literal_operand_that_takes_the_impls_rhs() {
    let diagnostics = check_source(
        "type Fraction = { num: i64; den: i64; }\
         impl Fraction = { when Add { type Output = Fraction; } when Add<i64> { type Output = Fraction; } when AddAssign<i64>; }",
        "impl Fraction = {\
           when Add { let add(this, other) { return this; } }\
           when Add<i64> { let add(this, other) { return this; } }\
           when AddAssign<i64> { let addAssign(this, other) { } }\
         }\
         let bump<T: Add<i64, Output = T>>(move x: T): T { return x + 2; }\
         let main(): i64 { let mut f = Fraction { num: 1; den: 2 } + 2; f += 3; return bump(f).num; }",
    );
    assert!(
        diagnostics.is_empty(),
        "each literal is an `i64` {diagnostics:?}"
    );
}

// 01 §05.04.04 rule 3: a typed value given to a read parameter is lent, so
// it picks the impl whose parameter has its type.
#[test]
fn accepts_a_typed_argument_picking_a_generic_trait_impl_by_its_read_parameter() {
    let codes = crate::driver::test_helpers::check_codes(
        "type Rng = { state: u64; }\n\
         trait Ranged<T> = { let range(mut this, low: T, high: T): T; }\n\
         impl Rng = { when Ranged<i32>; when Ranged<u8>; }",
        "impl Rng = {\n\
           when Ranged<i32> { let range(this, low, high) { return low; } }\n\
           when Ranged<u8> { let range(this, low, high) { return high; } }\n\
         }\n\
         let main(): i32 {\n\
           let mut r = Rng { state: 0; };\n\
           let x: u8 = 10;\n\
           let b = r.range(x, x);\n\
           return r.range(1i32, 7i32) + i32.from(b);\n\
         }",
    );
    assert!(codes.is_empty(), "each call picks its impl {codes:?}");
}

/// A unit variant named like a record of another module is a unit
/// variant: only a schema of the union's own module is adopted
/// (06 §15.05.01), so the union may be `Copy`.
#[test]
fn accepts_a_copy_union_whose_unit_variant_names_another_modules_record() {
    let project = TempProject::new("typecheck");
    project.write(
        "types/main.srd",
        "type Effect =\n  | Block\n  | Io;\n\nimpl Effect = {\n  when Copy;\n}",
    );
    project.write("types/other.srd", "type Block = { statements: Vec<i32>; }");
    project.write("src/other.sr", "");
    project.write(
        "src/main.sr",
        "let main(): i32 { let e = Effect.Block; let f = e; let g = e; return 0; }",
    );
    let checked = project.check();
    let codes: Vec<&str> = checked
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert!(codes.is_empty(), "{:?}", checked.diagnostics);
}
