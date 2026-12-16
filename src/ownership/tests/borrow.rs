use super::*;

#[test]
fn rejects_shared_borrows_but_mutation_while_borrowed() {
    let diagnostics = check_source(
        "",
        "let main() {\
         let mut value: i32 = 1;\
         let first: View<i32> = value;\
         let second: View<i32> = value;\
         let cpy: i32 = first;\
         value = 2;\
         let unused = cpy;\
         let alsoUnused: i32 = second;\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_enforcing_mutable_borrow_exclusivity_and_allows_writes_through_it() {
    let allowed = check_source(
        "",
        "let main() {\
         let mut value: i32 = 1;\
         let reference: ViewMut<i32> = value;\
         reference = 2;\
     }",
    );
    assert!(allowed.is_empty(), "{:?}", allowed);

    let diagnostics = check_source(
        "",
        "let main() {\
         let mut value: i32 = 1;\
         let reference: ViewMut<i32> = value;\
         let other: View<i32> = value;\
         let copyOf: i32 = reference;\
         let also = other;\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_conflicting_borrows_in_call_arguments_and_escaping_references() {
    let diagnostics = check_source(
        "",
        "let use(mut value: Vec<i32>, other: Vec<i32>) { }\
     let main() {\
         let mut value: Vec<i32> = Vec.new();\
         use(mut value, value);\
     }\
     let escape(): View<i32> {\
         let value: i32 = 1;\
         return value;\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0005"),
        "{diagnostics:?}"
    );
}

#[test]
fn accepts_a_returned_view_from_a_str_method_of_a_parameter() {
    // `trim` gives a view of its receiver (02 §07.06.15), so the result
    // views the parameter.
    let allowed = check_source("", "let f(s: str): str { return s.trim(); }");
    assert!(allowed.is_empty(), "{allowed:?}");

    let local = temp_project(
        "",
        "let g(): str { let o = String.from(\" a \"); let t: str = o; return t.trim(); }",
    );
    assert!(
        local.diagnostics().iter().any(|d| d.code == "O0005"),
        "a view of a local escapes {:?}",
        local.diagnostics()
    );
}

// A binding of a local view of a parameter's field views the parameter, so
// it may be returned; one of a local's field may not (02 §06.01.01 rule 1).
#[test]
fn accepts_a_returned_binding_of_a_local_view_of_a_parameter() {
    let types = "type Kind =\n  | Pair { left: Box<Node>; right: Box<Node> }\n  | Leaf { n: i32 }\ntype Node = { kind: Kind; }";
    let allowed = check_source(
        types,
        "let f(node: Node): View<Node> { let kind: View<Kind> = node.kind; if (kind is .Pair { left: _, right }) { return right; } return node; }",
    );
    assert!(allowed.is_empty(), "{allowed:?}");

    // Through a local that holds a call's view of the parameter.
    let called = check_source(
        types,
        "let inner(node: Node): View<Node> { return node; } let f(node: Node): View<Node> { let n = inner(node); let kind: View<Kind> = n.kind; if (kind is .Pair { left: _, right }) { return right; } return node; }",
    );
    assert!(called.is_empty(), "{called:?}");

    let local = check_source(
        types,
        "let g(node: Node): View<Node> { let own = Node { kind: Kind.Leaf { n: 1 } }; let kind: View<Kind> = own.kind; if (kind is .Pair { left: _, right }) { return right; } return node; }",
    );
    assert!(
        local.iter().any(|d| d.code == "O0005"),
        "a view of a local escapes {local:?}"
    );
}

// The parts `split` and `lines` give view their text, so the `String`
// can't be pushed to while their sequence lives (02 §07.06.15).
#[test]
fn rejects_a_push_while_a_split_of_the_string_lives() {
    for parts in [
        "String.split(s, \",\")",
        "String.lines(s)",
        "s.split(\",\")",
        "s.lines()",
    ] {
        let source = format!(
            "let main(): usize {{ let mut s = String.from(\"a,b\"); let parts = {parts};\
             String.push(mut s, \"x\"); return Sequence.count(move parts); }}"
        );
        let diagnostics = check_source("", &source);
        assert!(
            diagnostics.iter().any(|d| d.code == "O0004"),
            "{parts}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_direct_return_of_the_sole_borrowed_parameter() {
    let allowed = check_source("", "let first(value: i32): View<i32> { return value; }");
    assert!(allowed.is_empty(), "{:?}", allowed);

    // With two borrowed parameters the source is the one the body returns.
    let inferred = check_source(
        "",
        "let pick(value: i32, other: i32): View<i32> { return value; }",
    );
    assert!(inferred.is_empty(), "{inferred:?}");

    let local = temp_project(
        "",
        "let escape(): View<i32> { let value: i32 = 1; return value; }",
    );
    assert!(local
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code == "O0005"));
}

#[test]
fn rejects_borrowing_a_moved_value_and_allows_borrow_after_reinitialization() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let moveValue(move value: Bin) { }\
     let useRef(value: Bin) { }\
     let main() {\
         let mut owned: Bin = Bin { value: 1 };\
         moveValue(move owned);\
         useRef(owned);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );

    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let moveValue(move value: Bin) { }\
     let useRef(value: Bin) { }\
     let main() {\
         let mut owned: Bin = Bin { value: 1 };\
         moveValue(move owned);\
         owned = Bin { value: 2 };\
         useRef(owned);\
     }",
    );
    assert!(
        !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001" || diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_merging_moves_across_branches_before_allowing_borrows() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let moveValue(move value: Bin) { }\
     let useRef(value: Bin) { }\
     let main(flag: bool) {\
         let mut owned: Bin = Bin { value: 1 };\
         if (flag) { moveValue(move owned); }\
         useRef(owned);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0001"),
        "{diagnostics:?}"
    );
}

// A `ViewMut` passed to a call is reborrowed for the call, not
// moved, so it is usable afterwards (02 §06.01).
#[test]
fn accepts_mutable_references_are_lent_to_calls_and_usable_after() {
    let diagnostics = check_source(
        "",
        "let take(mut value: i32) { }\
     let main() {\
         let mut value: i32 = 1;\
         let reference: ViewMut<i32> = value;\
         take(reference);\
         reference = 2;\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_reference_flows_without_lifetime_tracking() {
    let conditional = temp_project(
        "",
        "let main(flag: bool) {\
         let mut value: i32 = 1;\
         let reference: View<i32> = if (flag) { value } else { value };\
     }",
    );
    assert!(conditional
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code == "O0004"));

    let diagnostics = check_source(
        "",
        "let main() {\
         let mut value: i32 = 1;\
         let mut reference: View<i32> = value;\
         reference = value;\
     }",
    );
    // A `let mut` reference can be pointed elsewhere;
    // the first loan ends at the reassignment, so the second does not
    // conflict with it.
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_treating_implicit_method_receivers_as_shared_borrows() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let inspect(this, mut value: i32): unit; }",
        "impl Bin = { let inspect(this, mut value: i32) { value = this.value; } }\
     let main() {\
         let mut value: Bin = Bin { value: 1; };\
         value.inspect(mut value.value);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

// A method whose body uses no field of `this` lends nothing of the
// receiver (02 §06.01.08 "At the call").
#[test]
fn accepts_a_receiver_whose_method_uses_none_of_its_fields() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let inspect(this, mut value: i32): unit; }",
        "impl Bin = { let inspect(this, mut value: i32) { } }\
     let main() {\
         let mut value: Bin = Bin { value: 1; };\
         value.inspect(mut value.value);\
     }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_field_assignment_through_a_mutable_receiver() {
    let allowed = check_source(
        "type Point = { value: i32; }\
     impl Point = { let set(mut this, value: i32): unit; }",
        "impl Point = {\
         let set(mut this, value: i32) { this.value = value; }\
     }\
     let main() {\
         let mut p: Point = Point { value: 1 };\
         p.set(2);\
     }",
    );
    assert!(allowed.is_empty(), "{:?}", allowed);
}

#[test]
fn rejects_field_assignment_through_shared_receivers() {
    for (types, source) in [
        (
            "type Point = { value: i32; }\
             impl Point = { let bump(this) : Point; }",
            "impl Point = { let bump(this): Point { this.value = 1; return this; } }\
             let main() { let p: Point = Point { value: 1 }; p.bump(); }",
        ),
        (
            "type Point = { value: i32; }\
             impl Point = { let bump(this): unit; }",
            "impl Point = { let bump(this) { this.value = 1; } }\
             let main() { let p: Point = Point { value: 1 }; p.bump(); }",
        ),
    ] {
        let diagnostics = check_source(types, source);
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "T0013"),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn rejects_moving_out_of_a_borrowed_receiver() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let leak(mut this): unit; }",
        "let take(move value: Bin) { }\
     impl Bin = { let leak(mut this) { take(move this); } }\
     let main() { let mut b: Bin = Bin { value: 1 }; b.leak(); }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_exclusive_borrows_of_disjoint_fields_and_whole_values() {
    let allowed = check_source(
        "type Bin = { value: i32; }\
     type Pair = { left: Bin; right: Bin; }",
        "let useBox(mut value: Bin) { }\
     let usePair(mut left: Bin, mut right: Bin) {\
         useBox(left);\
         useBox(right);\
     }\
     let main() {\
         let mut x: i32 = 1;\
         let f(mut reference: i32) { }\
         f(mut x);\
         let mut pair: Pair = Pair { left: Bin { value: 1 }; right: Bin { value: 2 }; };\
         usePair(mut pair.left, mut pair.right);\
     }",
    );
    assert!(allowed.is_empty(), "{:?}", allowed);

    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     type Pair = { left: Bin; right: Bin; }",
        "let useBox(mut value: Bin) { }\
     let usePair(mut left: Bin, mut right: Bin) {\
         useBox(left);\
         useBox(right);\
     }\
     let main() {\
         let mut pair: Pair = Pair { left: Bin { value: 1 }; right: Bin { value: 2 }; };\
         usePair(mut pair.left, mut pair.left);\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );
}

#[test]
fn rejects_mutable_receiver_calls_conflict_with_live_borrows_of_the_receiver() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let increment(mut this): unit; }",
        "impl Bin = { let increment(mut this) { this.value = 1; } }\
     let main() {\
         let mut b: Bin = Bin { value: 1 };\
         let r: View<i32> = b.value;\
         b.increment();\
         let copyOf: i32 = r;\
     }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0004"),
        "{diagnostics:?}"
    );

    let allowed = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let read(this): unit; }",
        "impl Bin = { let read(this) { let copyOf = this.value; } }\
     let main() {\
         let mut b: Bin = Bin { value: 1 };\
         let r: View<i32> = b.value;\
         b.read();\
     }",
    );
    assert!(allowed.is_empty(), "{:?}", allowed);
}

#[test]
fn rejects_borrows_of_values_moved_on_an_earlier_iteration() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let inspect(value: Bin) { }\
     let main(move value: Bin, count: i32) {\
         let mut index = 0;\
         while (index < count) { inspect(value); consume(move value); index = index + 1; }\
     }",
    );
    assert!(
        count_code(&diagnostics, "O0001") + count_code(&diagnostics, "O0004") >= 1,
        "{diagnostics:?}"
    );
}

// Values behind a reference cannot be moved out.
#[test]
fn rejects_moving_out_of_a_dereferenced_shared_reference() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(reference: Bin) { consume(reference); }",
    );
    assert_eq!(count_code(&diagnostics, "O0010"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_moving_out_of_a_dereferenced_mutable_reference() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let consume(move value: Bin) { }\
     let main(mut reference: Bin) { consume(reference); }",
    );
    assert_eq!(count_code(&diagnostics, "O0010"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_moving_a_field_out_through_a_reference() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     type Pair = { left: Bin; right: Bin; }",
        "let consume(move value: Bin) { }\
     let main(pair: Pair) { consume(move pair.left); }",
    );
    assert_eq!(count_code(&diagnostics, "O0010"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_copying_values_through_references() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let scalar(reference: i32): i32 { return reference; }\
     let field(reference: Bin): i32 { return reference.value; }\
     let nested(mut reference: Bin): i32 { return reference.value + 1; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A reference returned from a call borrows from the
// call's single borrowed argument (02 §06.01, elision rule 2).
#[test]
fn accepts_a_local_reference_returned_from_a_call() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let id(b: Bin): View<Bin> { return b; }\
         let main(): i32 { let b = Bin { value: 1; }; let r = id(b); return r.value; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_moving_a_value_borrowed_by_a_returned_reference() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let id(b: Bin): View<Bin> { return b; }\
         let consume(move b: Bin) { }\
         let main(): i32 { let b = Bin { value: 1; }; let r = id(b); consume(move b); return r.value; }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].message.contains("cannot move `b`"),
        "{diagnostics:?}"
    );
}

// A returned view's source is inferred from the body (02 §06.01.07): a call
// keeps borrowed only the arguments the body may return.
#[test]
fn rejects_writing_only_the_inferred_source_of_a_returned_view() {
    for (written, expected) in [("a", 1), ("b", 0)] {
        let diagnostics = check_source(
            "type Bin = { value: i32; }",
            &format!(
                "let pick(a: Bin, b: Bin): View<Bin> {{ return a; }}\
                 let main(): i32 {{ let mut a = Bin {{ value: 1; }}; let mut b = Bin {{ value: 2; }};\
                 let r = pick(a, b); {written}.value = 3; return r.value; }}"
            ),
        );
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            expected,
            "{written}: {diagnostics:?}"
        );
    }
}

#[test]
fn accepts_a_write_after_the_last_use_of_a_mutable_borrow() {
    let diagnostics = checked(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; touch(r); b.value = 1; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_write_before_the_last_use_of_a_mutable_borrow() {
    let diagnostics = checked(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; b.value = 1; touch(r); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_a_borrow_used_on_one_branch_is_live_only_on_that_branch() {
    let allowed = checked(
        "let main(flag: bool) { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b;\
             if (flag) { touch(r); } else { b.value = 2; } }",
    );
    assert!(allowed.is_empty(), "{allowed:?}");

    let rejected = checked(
        "let main(flag: bool) { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b;\
             if (flag) { b.value = 2; } touch(r); }",
    );
    assert_eq!(count_code(&rejected, "O0004"), 1, "{rejected:?}");
}

#[test]
fn accepts_a_borrow_taken_in_a_loop_body_ends_each_iteration() {
    let diagnostics = checked(
        "let main(count: i32) { let mut b = Bin { value: 1; }; let mut index = 0;\
             while (index < count) { let r: ViewMut<Bin> = b; touch(r); b.value = index; index = index + 1; } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_reference_copied_to_another_local_keeps_the_borrow_live() {
    let diagnostics = checked(
        "let main() { let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; let s = r;\
             b.value = 1; touch(s); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A `mut this` receiver is a two-phase borrow (02 §06.01,
// rule 8): the arguments may read the receiver.
const COUNTER_TYPES: &str = "type Counter = { value: i32; }\
     impl Counter = { let add(mut this, amount: i32): unit; let get(this): i32;\
         let bump(mut this): i32; }";

const COUNTER_SOURCE: &str = "impl Counter = {\
         let add(mut this, amount: i32) { this.value = this.value + amount; }\
         let get(this): i32 { return this.value; }\
         let bump(mut this): i32 { this.value = this.value + 1; return this.value; }\
     }";

#[test]
fn accepts_reading_the_receiver_in_a_mutable_method_call_argument() {
    let diagnostics = check_source(
        COUNTER_TYPES,
        &format!(
        "{COUNTER_SOURCE} let main() {{ let mut c = Counter {{ value: 1; }}; c.add(c.get()); }}"
    ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_mutating_the_receiver_in_a_mutable_method_call_argument() {
    let diagnostics = check_source(
        COUNTER_TYPES,
        &format!(
        "{COUNTER_SOURCE} let main() {{ let mut c = Counter {{ value: 1; }}; c.add(c.bump()); }}"
    ),
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// Reborrowing (02 §06.01). A `mut` parameter or `ViewMut` passed to a call is lent
// for the call and usable again afterwards; a binding still moves it.
#[test]
fn accepts_reusing_a_mutable_reference_after_passing_it_to_calls() {
    let diagnostics = checked(
        "let main(mut p: Bin) { touch(p); touch(p); \
             let mut b = Bin { value: 1; }; let r: ViewMut<Bin> = b; touch(r); touch(r); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_using_a_mutable_reference_after_binding_moved_it() {
    let diagnostics = checked("let main(mut p: Bin) { let q = p; touch(q); touch(p); }");
    assert_eq!(count_code(&diagnostics, "O0001"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_reporting_each_reborrow_as_a_safety_fact() {
    let project = temp_project(
        BOX_TYPES,
        &format!("{BOX_SOURCE} let main(mut p: Bin) {{ touch(p); touch(p); touch(p); }}"),
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let reborrows = output
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == SafetyOperation::Reborrow)
        .count();
    assert_eq!(reborrows, 3, "{:?}", output.safety_facts);
}

#[test]
fn accepts_method_calls_on_a_mutable_reference() {
    let diagnostics = check_source(
        COUNTER_TYPES,
        &format!(
            "{COUNTER_SOURCE} let main(mut c: Counter) {{ c.add(1); c.add(c.get()); c.add(2); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Two-phase borrows for every `mut` argument (02 §06.01, rule 8).
const SLOT_TYPES: &str = "type Bin = { value: i32; }";

const SLOT_SOURCE: &str = "let size(b: Bin): i32 { return b.value; }\
     let bump(mut b: Bin): i32 { b.value = b.value + 1; return b.value; }\
     let put(mut b: Bin, value: i32) { b.value = value; }";

#[test]
fn accepts_reading_a_mutably_borrowed_argument_in_another_argument() {
    let diagnostics = check_source(
        SLOT_TYPES,
        &format!(
            "{SLOT_SOURCE} let main() {{ let mut b = Bin {{ value: 1; }}; put(mut b, size(b)); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_mutating_a_mutably_borrowed_argument_in_another_argument() {
    let diagnostics = check_source(
        SLOT_TYPES,
        &format!(
        "{SLOT_SOURCE} let main() {{ let mut b = Bin {{ value: 1; }}; put(mut b, bump(mut b)); }}"
    ),
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn accepts_returning_a_borrow_declared_from_its_parameters() {
    let diagnostics = check_source(
        PICK_TYPES,
        &format!(
            "{PICK_SOURCE} let main() {{ let a = P {{ x: 1; }}; let b = P {{ x: 2; }}; \
             let r = pick(a, b, true); read(r); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_returning_a_field_borrow_from_a_parameter() {
    let diagnostics = check_source(
        "type Player = { health: i32; }",
        "let health(t: Player): View<i32> { return t.health; }\
         let elided(t: Player): View<i32> { return t.health; }\
         let both(t: Player, u: Player): View<i32> { return t.health; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_returning_a_conditional_choice_between_two_sources() {
    let diagnostics = check_source(
        "type Player = { health: i32; }",
        "let pick(a: Player, b: Player): View<Player> {\
             return if (a.health > b.health) { a } else { b }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_ref_mut_while_the_scrutinee_is_borrowed() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let read(b: Bin): i32 { return b.value; }\
         let main() { let mut b = Bin { value: 1; }; let r: View<Bin> = b;\
             match (b) { mut m => { m.value = 2; } }; read(r); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

#[test]
fn rejects_writing_a_place_while_its_view_is_live() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }",
        "let read(b: Bin): i32 { return b.value; }\
         let main() { let mut b = Bin { value: 1; };\
             let m: View<Bin> = b; b.value = 2; read(m); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A method declared in a `.srd` signature takes its view's source from its
// `.sr` body.
const SPLIT_PICK_TYPES: &str = "type P = { x: i32; }\
     impl P = { let pick(this, b: P): View<P>; let read(this): i32; }";

const SPLIT_PICK: &str =
    "impl P = { let pick(this, b) { return b; } let read(this) { return this.x; } }";

#[test]
fn rejects_writing_the_source_a_split_method_body_returns() {
    let diagnostics = check_source(
        SPLIT_PICK_TYPES,
        &format!(
            "{SPLIT_PICK} let main() {{ let a = P {{ x: 1; }}; let b = P {{ x: 2; }};\
             let r = a.pick(b); r.read(); }}"
        ),
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for (written, expected) in [("a", 0), ("b", 1)] {
        let diagnostics = check_source(
            SPLIT_PICK_TYPES,
            &format!(
                "{SPLIT_PICK} let main() {{ let mut a = P {{ x: 1; }}; let mut b = P {{ x: 2; }};\
                 let r = a.pick(b); {written}.x = 3; r.read(); }}"
            ),
        );
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            expected,
            "{written}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_mutably_borrowing_a_value_a_reference_argument_borrows_in_the_same_call() {
    let diagnostics = checked(
        "let run(f: Bin, mut b: Bin): i32 { return 1; }\
         let main(): i32 { let mut b = Bin { value: 1; }; let r: View<Bin> = b; return run(r, mut b); }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0004"], "{diagnostics:?}");
}

// A call or stage returning a reference may be
// an argument; it lends what the inner call's result borrows.
#[test]
fn accepts_reference_returning_calls_and_stages_as_arguments() {
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let peek(b: Bin): i32 { return b.value; }\
         let view(b: Bin): View<Bin> { return b; }\
         let main(mut p: Bin) {\
             let q = p |> pass |> pass;\
             touch(q);\
             touch(p);\
             p |> pass |> touch;\
             touch(pass(p));\
             let mut bin = Bin { value: 1; };\
             touch(pass(mut bin));\
             let n = peek(view(bin));\
             bin.value = n;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_reference_returning_argument_that_conflicts_with_a_borrow() {
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main() {\
             let mut b = Bin { value: 1; };\
             let r: View<Bin> = b;\
             touch(pass(mut b));\
             let n = r.value;\
         }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    assert!(
        !diagnostics[0].message.contains("direct borrows"),
        "a borrow conflict, not the unsupported-argument error: {diagnostics:?}"
    );
    // The result's loan lasts through the outer call only.
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let both(mut a: Bin, b: Bin) { }\
         let main() { let mut b = Bin { value: 1; }; both(pass(mut b), b); }",
    );
    // `&b` is read and borrowed while the inner result's loan is live.
    assert!(
        !diagnostics.is_empty()
            && diagnostics
                .iter()
                .all(|d| d.code == "O0004" && d.message.contains("while it is borrowed")),
        "{diagnostics:?}"
    );
    // A local bound to a chain holds the loan of the chain's input.
    let diagnostics = checked(
        "let pass(mut x: Bin): ViewMut<Bin> { return x; }\
         let main(mut p: Bin) { let q = p |> pass |> pass; touch(p); touch(q); }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// A reference-returning receiver keeps its
// loans through the call.
#[test]
fn rejects_a_reference_returning_receiver_that_conflicts_with_an_argument() {
    let types = "type Bin = { value: i32; }\
             impl Bin = { let take(mut this, other: Bin): unit; }";
    let source = |main: &str| {
        format!(
            "impl Bin = {{ let take(mut this, other: Bin) {{ }} }}\
             let pass(mut x: Bin): ViewMut<Bin> {{ return x; }}\
             {main}"
        )
    };
    let diagnostics = check_source(
        types,
        &source("let main() { let mut b: Bin = Bin { value: 1 }; pass(mut b).take(b); }"),
    );
    assert!(
        !diagnostics.is_empty() && diagnostics.iter().all(|d| d.code == "O0004"),
        "{diagnostics:?}"
    );
    let diagnostics = check_source(types, &source(
        "let main() { let mut b: Bin = Bin { value: 1 }; let c: Bin = Bin { value: 2 }; pass(mut b).take(c); (b |> pass(mut $)).take(c); }",
    ));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// The temporary that holds a call's result is new each time the call
// runs: its loans end at the call it is passed to, in a loop as outside one
// (02 §06.01, rule 7).
#[test]
fn accepts_a_reference_result_passed_to_a_call_in_a_loop_before_a_change() {
    let types = "type Bin = { value: i32; }\
                 impl Bin = { let same(this, n: i32): bool; }";
    let source = |body: &str| {
        format!(
            "impl Bin = {{ let same(this, n) {{ return this.value == n; }} }}\
             let pass(x: Bin): View<Bin> {{ return x; }}\
             let positive(x: Bin): bool {{ return x.value > 0; }}\
             let main() {{ let mut b: Bin = Bin {{ value: 1 }};\
               {body} }}"
        )
    };
    for body in [
        "let seen = positive(pass(b));",
        "let seen = pass(b).same(1);",
    ] {
        let once = source(&format!("{body} b.value = 2;"));
        let diagnostics = check_source(types, &once);
        assert!(
            diagnostics.is_empty(),
            "outside a loop `{body}` {diagnostics:?}"
        );
        let looped = source(&format!(
            "for (let mut k = 0; k < 2; k = k + 1) {{ {body} b.value = k; }}"
        ));
        let diagnostics = check_source(types, &looped);
        assert!(diagnostics.is_empty(), "in a loop `{body}` {diagnostics:?}");
    }
}

// A borrow conflict names the access in words, not the
// checker's enum variant.
#[test]
fn rejects_a_borrow_conflict_with_a_message_in_words() {
    let messages =
        |body: &str| -> Vec<String> { checked(body).into_iter().map(|d| d.message).collect() };
    assert_eq!(
        messages(
            "let both(mut a: Bin, b: Bin) { }\
             let main() { let mut b = Bin { value: 1; }; both(mut b, b); }"
        ),
        ["cannot mutably borrow `b` while it is borrowed"]
    );
    assert_eq!(
        messages(
            "let main() { let mut b = Bin { value: 1; }; let r: View<Bin> = b; b.value = 2; let s = r; }"
        ),
        ["cannot assign to `b` while it is borrowed"]
    );
}

// A `let mut` reference local can be pointed elsewhere.
// `r = &b` ends the loans `r` held (unless another live reference still
// holds them) and holds the new one until `r`'s last use, on every path.
const REBIND_TYPES: &str = "type Bin = { value: i32; }";

fn rebind_codes(body: &str) -> Vec<String> {
    check_source(REBIND_TYPES, body)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn accepts_pointing_a_mutable_reference_local_elsewhere() {
    let cases = [
        // "best so far": the reference moves to the larger value.
        "let main(move a: Bin, move b: Bin): i32 { let mut best: View<Bin> = a; \
             if (b.value > best.value) { best = b; } return best.value; }",
        // once `r` points at `y`, `x` is free again.
        "let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; r = y; x.value = 3; return r.value; }",
        // after `r`'s last use and before it is pointed elsewhere, `x` is free.
        "let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; let n = r.value; x.value = 3; r = y; return n + r.value; }",
        // a view name.
        "let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let s: View<Bin> = y; let mut r: View<Bin> = x; r = s; x.value = 3; let n = r.value; \
             return n; }",
        // in a loop, each iteration points it at the current value.
        "let main(): i32 { let x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; let mut i = 0; \
             while (i < 3) { if (i == 1) { r = y; } else { r = x; } i = i + 1; } \
             return r.value; }",
    ];
    for source in cases {
        let codes = rebind_codes(source);
        assert!(codes.is_empty(), "{source}: {codes:?}");
    }
}

#[test]
fn rejects_a_conflict_with_what_a_pointed_elsewhere_reference_may_hold() {
    let cases = [
        // the new target is borrowed until `r`'s last use.
        "let main(): i32 { let x = Bin { value: 1 }; let mut y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; r = y; y.value = 3; return r.value; }",
        // reassigned on one branch only: `r` may still point at `x`.
        "let main(c: bool): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; if (c) { r = y; } x.value = 3; return r.value; }",
        // a loan taken inside a branch lasts past the branch's block.
        "let main(c: bool): i32 { let x = Bin { value: 1 }; let mut y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; if (c) { r = y; } y.value = 3; return r.value; }",
        // a loop that may not run leaves `r` pointing at `x`.
        "let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; let mut i = 0; while (i < 3) { r = y; i = i + 1; } \
             x.value = 3; return r.value; }",
        // another reference still holds the old loan.
        "let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let mut r: View<Bin> = x; let s = r; r = y; x.value = 3; return s.value + r.value; }",
        // in a loop, an alias made before the reassignment holds the loan
        // the previous iteration's reassignment took.
        "let main(c: bool): i32 { let a = Bin { value: 1 }; let mut b = Bin { value: 2 }; \
             let mut r: View<Bin> = a; let mut n = 0; \
             while (c) { let s = r; b.value = 5; n = s.value; r = b; } return n; }",
        // the same through a closure that captures the reference.
        "let main(c: bool): i32 { let a = Bin { value: 1 }; let mut b = Bin { value: 2 }; \
             let mut r: View<Bin> = a; let mut n = 0; \
             while (c) { let f = () => { return r.value; }; b.value = 5; n = f(); r = b; } \
             return n; }",
    ];
    for source in cases {
        let codes = rebind_codes(source);
        assert_eq!(codes, ["O0004"], "{source}");
    }
}

#[test]
fn accepts_parameters_as_what_a_reference_local_points_at() {
    let codes = rebind_codes(
        "let larger(a: Bin, b: Bin): i32 { let mut best = a; \
             if (b.value > best.value) { best = b; } return best.value; }\
         let main(): i32 { let mut x = Bin { value: 1 }; let y = Bin { value: 2 }; \
             let n = larger(x, y); x.value = n; return x.value; }",
    );
    assert!(codes.is_empty(), "{codes:?}");
    // A reference local holding only the parameter's borrow may be
    // returned; one pointed at a local may not.
    let codes = rebind_codes("let first(a: Bin): View<Bin> { let r = a; return r; }");
    assert!(codes.is_empty(), "{codes:?}");
    let codes = rebind_codes(
        "let first(a: Bin, c: bool): View<Bin> { let b = Bin { value: 1 }; let mut r = a; \
         if (c) { r = b; } return r; }",
    );
    assert!(codes.contains(&"O0005".to_owned()), "{codes:?}");
}

#[test]
fn rejects_what_a_pointed_elsewhere_reference_keeps_or_lets_escape() {
    let cases = [
        // a local's borrow cannot be returned, whatever `r` held first.
        (
            "let keep(a: Bin): View<Bin> { let local = Bin { value: 1 }; let mut r = a; \
                 r = local; return r; }",
            "O0005",
        ),
        // a closure cannot point a captured reference elsewhere.
        (
            "let main(): i32 { let x = Bin { value: 1 }; let y = Bin { value: 2 }; \
                 let mut r: View<Bin> = x; let f = () => { r = y; }; return r.value; }",
            "O0004",
        ),
    ];
    for (source, code) in cases {
        let codes = rebind_codes(source);
        assert!(codes.contains(&code.to_owned()), "{source}: {codes:?}");
    }
}

#[test]
fn rejects_writing_a_source_a_container_still_borrows() {
    for source in [
        // A tuple holding `&p`.
        "let main(): i32 { let mut p = P { x: 1; }; let rp: View<P> = p; let t = (rp, 2); p.x = 2; let (r, _) = t; return r.x; }",
        // An `Option` built around `&p`.
        "let main(): i32 { let mut p = P { x: 1; }; let rp: View<P> = p; let o = Option.Some { value: rp }; p.x = 2; \
         return match (o) { Some { value: r } => { r.x } None => { 0 } }; }",
        // A function's `Option<View<P>>` result, a view of its argument.
        "let pick(p: P): Option<View<P>> { return Option.Some { value: p }; } \
         let main(): i32 { let mut p = P { x: 1; }; let o = pick(p); p.x = 2; \
         return match (o) { Some { value: r } => { r.x } None => { 0 } }; }",
        // A `Vec<View<P>>` the view was pushed into.
        "let main(): i32 { let mut p = P { x: 1; }; let mut v: Vec<View<P>> = Vec.new(); \
         Vec.push(mut v, p); p.x = 2; let n = Vec.len(v); return 0; }",
        // A box holding `&p`.
        "let main(): i32 { let mut p = P { x: 1; }; let rp: View<P> = p; let b = Box.new(rp); p.x = 2; return b.x; }",
        // `Vec.get`'s `Some` reference held across a push.
        "let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); \
         let o = Vec.get(v, 0); Vec.push(mut v, 2); \
         return match (o) { Some { value: r } => { r } None => { 0 } }; }",
        // A reference matched out of the `Option` keeps the borrow.
        "let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); \
         return match (Vec.get(v, 0)) { Some { value: r } => { Vec.push(mut v, 2); r } None => { 0 } }; }",
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source} {diagnostics:?}");
    }
}

#[test]
fn accepts_containers_of_references_used_within_their_sources_borrows() {
    for source in [
        "let pick(p: P): Option<View<P>> { return Option.Some { value: p }; } \
         let main(): i32 { let mut p = P { x: 1; }; let o = pick(p); \
         let n = match (o) { Some { value: r } => { r.x } None => { 0 } }; p.x = 2; return n; }",
        "let first(o: Option<View<P>>): i32 { return match (o) { Some { value: r } => { r.x } None => { 0 } }; } \
         let main(): i32 { let mut p = P { x: 1; }; let n = first(Option.Some { value: p }); p.x = 2; return n; }",
        "let main(): i32 { let p = P { x: 1; }; let q = P { x: 2; }; \
         let mut v: Vec<View<P>> = Vec.new(); Vec.push(mut v, p); Vec.push(mut v, q); let n = Vec.len(v); return 0; }",
        "let main(): i32 { let p = P { x: 1; }; let q = P { x: 2; }; \
         let mut b: Box<View<P>> = Box.new(p); b = q; return b.x; }",
        "let main(): i32 { let p = P { x: 1; }; let rp: View<P> = p; let (a, b) = (rp, rp); return a.x + b.x; }",
    ] {
        let diagnostics = check_source(P, source);
        assert!(diagnostics.is_empty(), "{source} {diagnostics:?}");
    }
}

// A returned container may hold only views of the function's parameters.
#[test]
fn rejects_returning_a_container_of_a_local_borrow() {
    for (source, code) in [
        (
            "let f(): Option<View<P>> { let p = P { x: 1; }; return Option.Some { value: p }; }",
            "O0005",
        ),
        (
            "let f(p: P): (View<P>, i32) { let q = P { x: 1; }; return (q, 1); }",
            "O0005",
        ),
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(
            count_code(&diagnostics, code),
            1,
            "{source} {diagnostics:?}"
        );
    }
}

// Only the standard containers' own operations store a reference: a user
// function can't put a reference parameter into a container it receives,
// nor write one through a reference (02 §07.03).
#[test]
fn rejects_storing_a_borrow_into_a_received_container() {
    for source in [
        "let keep(mut v: Vec<View<P>>, p: P) { Vec.push(v, p); }",
        "let keep(mut o: Option<View<P>>, p: P) { o = Option.Some { value: p }; }",
        "let keep(mut v: Vec<View<P>>) { let p = P { x: 1; }; Vec.push(v, p); }",
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(
            count_code(&diagnostics, "O0005"),
            1,
            "{source} {diagnostics:?}"
        );
    }
}

// A read argument lent to a call while a `ViewMut` of the same place is
// live is one conflict, reported once.
#[test]
fn rejects_a_borrowed_argument_under_a_live_mutable_borrow_once() {
    let diagnostics = check_source(
        P,
        "let read(p: P): i32 { return p.x; } \
         let main(): i32 { let mut p = P { x: 1; }; let r: ViewMut<P> = p; let n = read(p); r.x = 2; return n; }",
    );
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
}

// A value that lends nothing (`None`) may be stored through
// a reference; what comes out of a parameter may be returned; an
// element of a local `Vec<View<P>>` may be re-pointed.
#[test]
fn accepts_container_writes_and_returns_that_keep_no_foreign_borrow() {
    for source in [
        "let keep(mut o: Option<View<P>>, p: P) { o = Option.None; }",
        "let keep(mut v: Vec<Option<View<P>>>) { Vec.push(v, Option.None); }",
        "let f(o: Option<View<P>>): View<P> { return match (o) { Some { value: r } => { r } None => { panic(\"x\") } }; }",
        "let f(o: Option<View<P>>): Option<View<P>> { \
         return match (o) { Some { value: r } => { Option.Some { value: r } } None => { Option.None } }; }",
        "let f(t: (View<P>, i32)): View<P> { let (r, _) = t; return r; }",
        "let main(): i32 { let p = P { x: 1; }; let q = P { x: 2; }; let mut v: Vec<View<P>> = Vec.new(); \
         Vec.push(mut v, q); v[0] = p; return v[0].x; }",
    ] {
        let diagnostics = check_source(P, source);
        assert!(diagnostics.is_empty(), "{source} {diagnostics:?}");
    }
}

// An element re-pointed in a local `Vec<View<P>>` freezes its new
// source; one reached through a reference can't take a borrow.
#[test]
fn rejects_element_writes_that_break_a_containers_borrow() {
    for (source, code) in [
        (
            "let main(): i32 { let mut p = P { x: 1; }; let q = P { x: 2; }; \
             let mut v: Vec<View<P>> = Vec.new(); Vec.push(mut v, q); v[0] = p; p.x = 3; return v[0].x; }",
            "O0004",
        ),
        ("let keep(mut v: Vec<View<P>>, p: P) { v[0] = p; }", "O0005"),
        ("let keep(mut b: Box<View<P>>, p: P) { b = p; }", "O0005"),
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(count_code(&diagnostics, code), 1, "{source} {diagnostics:?}");
        assert!(
            diagnostics
                .iter()
                .all(|d| !d.message.contains("only a reference local")),
            "{source} {diagnostics:?}"
        );
    }
}

#[test]
fn accepts_a_block_local_borrowed_only_inside_its_block() {
    let source = "let main(flag: bool): i32 { let p = P { x: 1; }; let mut r: View<P> = p; \
                  if (flag) { let q = P { x: 2; }; r = q; let n = r.x; r = p; } return r.x; }";
    let diagnostics = check_source(P, source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A returned local is checked once the function is lowered: a re-point
// later in a loop counts.
#[test]
fn rejects_returning_a_local_that_may_hold_a_foreign_borrow() {
    let source = "let f(a: P): View<P> { let q = P { x: 1; }; let mut r = a; let mut i = 0; \
         while (i < 2) { if (i == 1) { return r; } r = q; i = i + 1; } return a; }";
    let diagnostics = check_source(P, source);
    assert_eq!(
        count_code(&diagnostics, "O0005"),
        1,
        "{source} {diagnostics:?}"
    );
}

#[test]
fn rejects_a_split_half_used_after_its_parent_is_borrowed_again() {
    for source in [
        "let f(mut v: Vec<f32>) { let (a, b) = Slice.splitAtMut(v, 1); v[0] = 1.0; a[0] = 2.0; }",
        "let f(mut v: Vec<f32>) { let (a, b) = Slice.splitAtMut(v, 1); let n = v[0]; b[0] = n; }",
        "let f(mut v: Vec<f32>) { let (a, b) = Slice.splitAt(v, 1); Vec.push(v, 1.0); let n = a[0]; }",
        "let f(mut t: Table<Player>) { let (a, _) = Slice.splitAtMut(mut t.health, 1); \
         let (c, _) = Slice.splitAtMut(mut t.health, 1); a[0] = c[0]; }",
        "let f(mut v: Vec<f32>) { let (a, b) = Slice.splitAtMut(v, 1); let (c, d) = Slice.splitAtMut(b, 1); \
         b[0] = 1.0; c[0] = 2.0; }",
    ] {
        let diagnostics = check_source(TABLES, source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source}: {diagnostics:?}");
    }
}

// The halves are disjoint, so one call may take both,
// one mutably and one shared; a half lent twice, or with its parent, is
// still a conflict (02 §07.04).
#[test]
fn accepts_split_halves_lent_to_one_call() {
    let source = "let f(mut v: Vec<i32>) {\
           let (lo, hi) = Slice.splitAtMut(v, 1);\
           for (let (mut x, y) in Slice.zipMut(mut lo, hi)) { x = y; } }\
         let g(mut t: Table<Player>) {\
           let (lo, hi) = Slice.splitAtMut(mut t.health, 1);\
           let pairs = Slice.zipMut(hi, lo); }";
    let diagnostics = check_source(TABLES, source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_split_half_lent_with_itself_or_its_parent() {
    for source in [
        "let f(mut v: Vec<i32>) { let (lo, hi) = Slice.splitAtMut(v, 1); let p = Slice.zipMut(lo, lo); }",
        "let f(mut v: Vec<i32>) { let (lo, hi) = Slice.splitAtMut(v, 1); let p = Slice.zipMut(lo, v); hi[0] = 1; }",
        "let f(mut v: Vec<i32>) { let (lo, hi) = Slice.splitAtMut(v, 1); \
         let (a, b) = Slice.splitAtMut(lo, 1); let p = Slice.zipMut(a, lo); b[0] = 1; }",
    ] {
        let diagnostics = check_source(TABLES, source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source}: {diagnostics:?}");
    }
}

// The reference a step gives its function is valid only
// for that call (02 §07.03 "Callbacks"), so the function can't return it or
// keep it in a capture.
#[test]
fn rejects_a_callback_keeping_its_reference() {
    for (source, code) in [
        (
            "let f(v: Vec<String>): usize { let m = Slice.map(v, (x: String) => { return x; }); return Vec.len(m); }",
            "O0005",
        ),
        (
            "let f(v: Vec<i32>): i32 { let zero = 0; \
             let z: View<i32> = zero; let r = Slice.fold(v, z, (acc: i32, x: i32) => { return x; }); return r; }",
            "O0005",
        ),
        (
            "let pass(x: i32): View<i32> { return x; } \
             let f(v: Vec<i32>): usize { let m = Slice.map(v, pass); return Vec.len(m); }",
            "O0005",
        ),
        // Piped, the same.
        (
            "let f(v: Vec<String>): usize { return v |> Slice.map((x: String) => { return x; }) |> Vec.count(); }",
            "O0005",
        ),
        (
            "let pass(x: i32): View<i32> { return x; } \
             let f(v: Vec<i32>): usize { return v |> Slice.map(pass) |> Vec.count(); }",
            "O0005",
        ),
        (
            "let f(v: Vec<i32>): bool { let mut kept: Vec<View<i32>> = Vec.new(); \
             return Slice.any(v, (x: i32) => { Vec.push(mut kept, x); return true; }); }",
            "O0005",
        ),
        // Called directly, the same: the view of `x` ends with the call.
        (
            "let f(): usize { let mut kept: Vec<View<i32>> = Vec.new(); \
             let keep = (x: i32) => { Vec.push(mut kept, x); }; keep(3); return Vec.len(kept); }",
            "O0005",
        ),
        (
            "let f(): usize { let mut kept: Vec<View<i32>> = Vec.new(); \
             let keep = (x: i32) => { let y = x; Vec.push(mut kept, y); }; keep(3); return Vec.len(kept); }",
            "O0005",
        ),
        (
            "let f(v: Vec<i32>): i32 { let zero = 0; let mut last: View<i32> = zero; \
             let t = Slice.any(v, (x: i32) => { last = x; return true; }); return last; }",
            "O0004",
        ),
    ] {
        let diagnostics = check_source("", source);
        assert_eq!(count_code(&diagnostics, code), 1, "{source}: {diagnostics:?}");
    }
}

#[test]
fn accepts_a_callback_returning_what_it_does_not_borrow_from_its_argument() {
    let source = "let other(v: Vec<i32>, w: Vec<i32>): usize { let y = 3; \
           let m = Slice.map(v, (x: i32) => { return x + y; }); \
           let k = Slice.fold(v, 0, (acc: i32, x: i32) => { return acc + x; }); \
           return Vec.len(m) + Slice.count(w); }";
    let diagnostics = check_source("", source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // Only a step's or consumer's function is a callback: a function value
    // stored with `Vec.push` is just an element.
    let stored = "let pass(x: i32): View<i32> { return x; }\
         let keep(): usize { let mut fs = Vec.new(); Vec.push(mut fs, pass); return Vec.len(fs); }";
    let diagnostics = check_source("", stored);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_private_field_read_outside_its_module() {
    let project = TempProject::new("ownership");
    project.write("types/geo.srd", "type Point = { x: i32; pub y: i32; }");
    project.write(
        "src/main.sr",
        "import geo(Point); let f(p: Point): i32 { return p.x + p.y; }\
         let g(move p: Point): i32 { let r: View<i32> = p.x; return r; }",
    );
    let diagnostics = project.diagnostics();
    assert_eq!(count_code(&diagnostics, "R0024"), 2, "{diagnostics:?}");
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
}

#[test]
fn rejects_a_record_literal_that_sets_a_private_field_outside_its_module() {
    let project = TempProject::new("ownership");
    project.write("types/geo.srd", "type Point = { x: i32; pub y: i32; }");
    project.write(
        "src/geo.sr",
        "let origin(): Point { return Point { x: 0; y: 0 }; }",
    );
    project.write(
        "src/main.sr",
        "let f(): i32 { let p = Point { x: 1; y: 2 }; return p.y; }",
    );
    let diagnostics = project.diagnostics();
    // Only `x` in `main`: `geo` builds its own record freely.
    assert_eq!(count_code(&diagnostics, "R0024"), 1, "{diagnostics:?}");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert!(
        diagnostics[0].primary.path == "src/main.sr",
        "{diagnostics:?}"
    );
}

// A `RefCell` guard borrows its cell, as a reference does (02 §06.04): it
// can't be returned past the cell, and the cell can't move while it lives.
#[test]
fn rejects_a_refcell_guard_that_outlives_its_cell() {
    for (source, code) in [
        (
            "let leak(): Ref<i32> { let r = RefCell.new(1); return RefCell.borrow(r); }",
            "O0005",
        ),
        (
            "let main(): i32 { let r = RefCell.new(1); let g = RefCell.borrow(r); let moved = r; return g; }",
            "O0004",
        ),
        (
            "let main(): i32 { let first = RefCell.new(0); let mut g = RefCell.borrow(first); if (true) { let r = RefCell.new(1); g = RefCell.borrow(r); } return g; }",
            "O0004",
        ),
    ] {
        let diagnostics = check_source("", source);
        let found: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(found, [code], "{source}: {diagnostics:?}");
    }
    let diagnostics = check_source(
        "",
        "let main(): i32 { let r = RefCell.new(1); let g = RefCell.borrow(r); return g; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A borrow of a module-level `let` holds no loan, so a move out of the
// global is still O0003 (01 §04.01).
#[test]
fn rejects_a_move_out_of_a_borrowed_global() {
    let diagnostics = check_source(
        "",
        "let GREETING = String.from(\"hi\");\
         let take(move s: String): unit { }\
         let main(): unit { let r: View<String> = GREETING; take(GREETING); print(r); }",
    );
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "O0003"),
        "{diagnostics:?}"
    );
}

// A value made for a call is destroyed at the end of its statement
// (02 §06.05 rule 3), so a result that views it can't be kept.
#[test]
fn rejects_keeping_a_view_of_a_value_made_for_the_call() {
    for source in [
        "let same(n: P): View<P> { return n; } let main(): i32 { let w = same(P { x: 3; }); return w.x; }",
        "let same(n: i32): View<i32> { return n; } let main(): i32 { let k = 2; let w = same(k + 1); return w; }",
        "let same(n: P): View<P> { return n; } let main(): i32 { let p = P { x: 1; }; let mut w: View<P> = p; w = same(P { x: 3; }); return w.x; }",
    ] {
        let diagnostics = check_source("type P = { x: i32; }", source);
        assert_eq!(count_code(&diagnostics, "O0004"), 1, "{source}: {diagnostics:?}");
    }
}

// Used within its statement, the view is fine.
#[test]
fn accepts_a_view_of_a_value_made_for_the_call_used_in_its_statement() {
    let diagnostics = check_source(
        "type P = { x: i32; }",
        "let same(n: P): View<P> { return n; } let read(p: P): i32 { return p.x; }\
         let main(): i32 { return read(same(P { x: 3; })) + same(P { x: 4; }).x; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §06.01.01 rule 1: a body that returns only static text views no
// parameter, so a temporary argument may be destroyed after the call, and
// a caller that returns the result views nothing either.
#[test]
fn accepts_a_temporary_given_to_a_function_returning_static_text() {
    let diagnostics = check_source(
        "",
        "let describe(n: Vec<i32>): str { return if (Vec.len(n) > 2) { \"many\" } else { \"few\" }; }\
         let pair(a: Vec<i32>, b: Vec<i32>): str { return \"x\"; }\
         let wrap(a: Vec<i32>, b: Vec<i32>): str { return pair(a, b); }\
         let main() {\
           let word = describe(Vec.new());\
           let other = wrap(Vec.new(), Vec.new());\
           print(word); print(other);\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_temporary_kept_through_a_function_that_may_return_it() {
    let diagnostics = check_source(
        "",
        "let pick(s: str, short: bool): str { return if (short) { \"x\" } else { s }; }\
         let main() {\
           let n = 3;\
           let word = pick(\"n{n}\", false);\
           print(word);\
         }",
    );
    assert!(
        diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>()
            == ["O0004"],
        "{diagnostics:?}"
    );
}
