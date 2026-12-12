use super::*;

#[test]
fn rejects_moving_non_copy_module_values() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let SHARED_BOX: Bin = Bin { value: 1; };\
     let consume(move value: Bin) { }\
     let main() { consume(SHARED_BOX); }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0003"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_copying_a_value_of_a_copy_bounded_type_parameter() {
    let diagnostics = check_source(
        "",
        "let keep<T>(move value: T): T { return value; }\
         let twice<T: Copy>(value: T): T { let first = keep(value); return keep(value); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §06.01 rule 5: a returned `Box<dyn Fn>` that captures a borrow keeps
// its source borrowed while the caller uses it.
#[test]
fn accepts_a_returned_box_dyn_fn_capturing_a_borrow() {
    let used = checked(
        "let reader(b: Bin): Box<dyn Fn() -> i32> { return Box.new(() => { return b.value; }); }\
         let main() { let mut bin = Bin { value: 1; }; let read = reader(bin); read(); bin.value = 2; }",
    );
    assert!(used.is_empty(), "{used:?}");
    let owned = checked(
        "let counter(start: i32): Box<dyn Fn() -> i32> { return Box.new(move () => { return start; }); }",
    );
    assert!(owned.is_empty(), "{owned:?}");
    let local = checked(
        "let reader(): Box<dyn Fn() -> i32> { let bin = Bin { value: 1; }; return Box.new(() => { return bin.value; }); }",
    );
    // A returned closure moves the locals it captures (02 §06.01.06 "Modes").
    assert!(local.is_empty(), "{local:?}");
}

// The caller holds what the returned box borrows, as long as it uses it.
#[test]
fn rejects_mutating_a_source_while_a_box_dyn_fn_borrowing_it_is_live() {
    for body in [
        "let reader(b: Bin): Box<dyn Fn() -> i32> { return Box.new(() => { return b.value; }); }\
         let main() { let mut bin = Bin { value: 1; }; let read = reader(bin); bin.value = 2; read(); }",
        "let main() { let mut bin = Bin { value: 1; }; let read = Box.new(() => { return bin.value; }); bin.value = 2; read(); }",
        // Every constructor's box keeps its closure's borrows, the `try`
        // forms inside their `Result` too.
        "let main() { let mut bin = Bin { value: 1; }; let read = Box.tryNew(() => { return bin.value; }); bin.value = 2; let kept = read; }",
        "let main() { let mut bin = Bin { value: 1; }; let arena = Arena.new(); \
         let read: Box<dyn Fn() -> i32, Arena> = Box.newIn(() => { return bin.value; }, arena); bin.value = 2; read(); }",
    ] {
        let diagnostics = checked(body);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{body}: {diagnostics:?}");
    }
}

// Every index and sub-slice of a `Vec`, `Array` or
// `Slice` is a bounds check, recorded as a fact so the native backend can report the
// ones it can't remove (02 §07.04). Iterating checks nothing.
#[test]
fn accepts_reporting_each_index_and_sub_slice_as_a_bounds_check() {
    let project = temp_project(
        "",
        "let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1);\
         let a: Array<i32, 2> = Array.filled(0);\
         let x = v[0]; v[0] = 4; let r: View<i32> = v[0]; let s: Slice<i32> = v[0..1]; let y = a[1];\
         for (let e in v) { } for (let i in 0..2) { }\
         return x + r + y + s[0]; }",
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let checks: Vec<String> = output
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == crate::safety::SafetyOperation::BoundsCheck)
        .map(|fact| format!("{}..{}", fact.range.start_byte, fact.range.end_byte))
        .collect();
    assert_eq!(checks.len(), 6, "{checks:?}");
}

// User types can't hold borrows (02 §06.01 rule 5): a `Box<dyn Fn>` that keeps
// one can't be stored in a record, passed by value or assigned, where
// nothing would track it.
#[test]
fn rejects_a_borrowing_box_dyn_fn_stored_passed_or_assigned() {
    let types = "type Bin = { value: i32; } type H = { f: Box<dyn Fn() -> i32>; }";
    let source = "let take(move f: Box<dyn Fn() -> i32>) { }";
    for body in [
        "let main() { let bin = Bin { value: 1; }; let f = Box.new(() => { return bin.value; }); take(move f); }",
        "let keep(b: Bin): H { return H { f: Box.new(() => { return b.value; }) }; }",
        "let main() { let bin = Bin { value: 1; }; let mut f: Box<dyn Fn() -> i32> = Box.new(move () => { return 1; });\
             f = Box.new(() => { return bin.value; }); }",
    ] {
        let diagnostics = check_source(types, &format!("{source} {body}"));
        assert_eq!(count_code(&diagnostics, "O0005"), 1, "{body}: {diagnostics:?}");
    }
    let owned = check_source(types, &format!(
        "{source} let main() {{ let h = H {{ f: Box.new(move () => {{ return 1; }}); }}; take(Box.new(move () => {{ return 2; }})); }}"
    ));
    assert!(owned.is_empty(), "{owned:?}");
    // A lambda in a record field moves the locals it captures (03 §09.02).
    let moved = check_source(types, &format!(
        "{source} let main() {{ let bin = Bin {{ value: 1; }}; let h = H {{ f: Box.new(() => {{ return bin.value; }}); }}; }}"
    ));
    assert!(moved.is_empty(), "{moved:?}");
}

// A method called through a trait bound takes
// `this` the trait's way.
#[test]
fn rejects_using_a_value_after_a_consuming_method_called_through_a_bound() {
    let rejected = temp_project(
        "trait Spend = { let spend(move this: Self): i32; }",
        "let twice<T: Spend>(move value: T): i32 {\
             let first = value.spend();\
             return first + value.spend();\
         }",
    );
    let codes: Vec<String> = rejected
        .diagnostics()
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect();
    assert_eq!(codes, ["O0001"], "{:?}", rejected.diagnostics());
}

// A `&dyn Trait` borrows like any reference, and
// each call through `dyn Trait` is a dynamic call.
const DYN_SHAPES_TYPES: &str = "type Circle = { radius: f32; } type Counter = { count: i32; }\
     @dyn trait Shape2d = { let area(this): f32; }\
     @dyn trait Step = { let step(mut this): i32; }\
     impl Circle = { when Shape2d; }\
     impl Counter = { when Step; }";

const DYN_SHAPES: &str = "impl Circle = { when Shape2d { let area(this) { return this.radius; } } }\
     impl Counter = { when Step { let step(this) { this.count = this.count + 1; return this.count; } } }";

#[test]
fn accepts_reporting_each_call_through_a_dyn_trait_as_a_dynamic_call() {
    let project = temp_project(
        DYN_SHAPES_TYPES,
        &format!(
            "{DYN_SHAPES}\
         let main(): f32 {{\
            let circle: Circle = {{ radius: 2.0; }};\
            let mut counter: Counter = {{ count: 0; }};\
            let shape: View<dyn Shape2d> = circle;\
            let stepper: ViewMut<dyn Step> = counter;\
            let n = stepper.step();\
            return shape.area() + circle.area();\
         }}"
        ),
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let dynamic = output
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == crate::safety::SafetyOperation::DynamicCall)
        .count();
    assert_eq!(dynamic, 2, "{:?}", output.safety_facts);
}

#[test]
fn rejects_mutating_a_value_a_dyn_trait_reference_borrows() {
    let around = check_source(
        DYN_SHAPES_TYPES,
        &format!(
            "{DYN_SHAPES}\
         let main(): f32 {{\
            let mut circle: Circle = {{ radius: 2.0; }};\
            let shape: View<dyn Shape2d> = circle;\
            circle.radius = 3.0;\
            return shape.area();\
         }}"
        ),
    );
    let around: Vec<&str> = around.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(around, ["O0004"], "{around:?}");
}

#[test]
fn rejects_using_a_value_an_operator_moved() {
    assert_eq!(
        operator_codes(
            "let main(move a: Vec2, move b: Vec2): Vec2 { let c = a + b; return a + c; }"
        ),
        ["O0001"]
    );
    assert_eq!(
        operator_codes("let main(move a: Vec2): Vec2 { let b = -a; return a; }"),
        ["O0001"]
    );
}

// A user type with `impl Copy` is copied, not moved.
#[test]
fn accepts_reusing_a_value_of_a_copy_user_type() {
    let codes: Vec<String> = check_source(
        "type Point = { x: i32; y: i32; } impl Point = { when Copy; }\
         type Dir = | Up | Down; impl Dir = { when Copy; }",
        "let main(p: Point, d: Dir): i32 {\
            let q = p; let e = d; let f = d;\
            let r: View<Point> = p; let s = r.x;\
            return p.x + q.y + s;\
         }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_reusing_a_value_of_a_user_type_without_copy() {
    let codes: Vec<String> = check_source(
        "type Point = { x: i32; y: i32; }",
        "let main(move p: Point): i32 { let q = p; return p.x; }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert_eq!(codes, ["O0001"]);
}

#[test]
fn accepts_a_scrutinee_after_arms_that_bind_ref_or_copy_fields() {
    let diagnostics = payload_moves(
        "let v: View<Holder> = h; match (v) { Full { bin: b, n } => { read(b); let m = n; } Empty => {} };\
         match (v) { Full { bin: b, n: _ } => { read(b); } Empty => {} };\
         let again = h;",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_using_a_scrutinee_after_an_arm_bound_its_whole_payload() {
    let diagnostics = payload_moves(
        "match (h) { Full f => { let g = f; } Empty => {} };\
         let again = h;",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_copy_binding_of_a_non_copy_field() {
    let diagnostics = payload_moves(
        "match (h) { Full { bin: copy b, n: copy m } => { take(move b); } Empty => {} };",
    );
    assert_eq!(count_code(&diagnostics, "O0007"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_copying_an_array_of_copy_elements() {
    // 02 §07: `Array<T, N>` is `Copy` when `T` is.
    let diagnostics = check_source(
        "",
        "let main(): i64 {\
         let mut a: Array<i64, 4> = Array.filled(1);\
         let b = a;\
         a[0] = 5;\
         return a[0] + b[0];\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A default body is checked once, with `Self` a type that
// is not `Copy`.
#[test]
fn rejects_a_default_body_that_moves_this_twice() {
    let diagnostics = check_source(
        "trait Eat = {\
            let eat(this: Self): i32;\
            let eatTwice(move this: Self): i32 { let a = this; let b = this; return 1; }\
         }",
        "",
    );
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}
