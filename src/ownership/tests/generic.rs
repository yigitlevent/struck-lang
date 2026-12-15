use super::*;

#[test]
fn rejects_using_a_generic_record_after_moving_it() {
    let diagnostics = check_source(
        "type Pair<T> = { first: T; second: T; }",
        "let consume(move pair: Pair<i32>) { }\
         let main(move pair: Pair<i32>) { consume(move pair); consume(move pair); }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0001"], "{diagnostics:?}");
}

// A generic record's fields are torn down as the types
// its arguments give them, destructors included.
#[test]
fn accepts_destroying_the_fields_of_a_generic_record_as_their_argument_types() {
    let project = temp_project(
        "type Bin = { value: i32; }\
     type Holder<T> = { item: T; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { } }\
     let main() {\
         let held: Holder<Bin> = Holder { item: Bin { value: 1; }; };\
     }",
    );
    let output = project.output();
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let destroys: Vec<_> = output
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
        .filter(|fact| {
            fact.place.as_ref().is_some_and(|place| {
                matches!(&place.root,
                crate::safety::PlaceRoot::Local { name, .. } if name == "held")
            })
        })
        .collect();
    let field_names = |fact: &crate::safety::SafetyFact| -> Vec<String> {
        fact.place
            .iter()
            .flat_map(|place| &place.projections)
            .map(|projection| match projection {
                crate::safety::PlaceProjection::Field { name } => name.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    };
    assert!(
        destroys
            .iter()
            .any(|fact| field_names(fact) == ["item"] && !fact.related.is_empty()),
        "`held.item` must run `Bin.drop`: {destroys:?}"
    );
    assert!(
        destroys
            .iter()
            .any(|fact| field_names(fact) == ["item", "value"]),
        "`held.item.value` must be destroyed: {destroys:?}"
    );
}

// 02 §06.01 rule 3: a generic result whose type parameter is instantiated
// with a reference comes from the parameters that mention it.
#[test]
fn rejects_using_a_mutable_reference_while_a_generic_result_holds_it() {
    let generic = "let id<T>(move x: T): T { return x; }";
    let diagnostics = checked(&format!(
        "{generic} let main(mut p: Bin) {{ let q = id(p); touch(p); touch(q); }}"
    ));
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
    let diagnostics = checked(&format!(
        "{generic} let main() {{ let mut b = Bin {{ value: 1; }}; let q = id(mut b); \
             b.value = 2; touch(q); }}"
    ));
    assert_eq!(count_code(&diagnostics, "O0004"), 1, "{diagnostics:?}");
}

// 02 §06.01.01 "3. Generic results": a callback whose result is a view gives
// a view of what it is given, so the generic result views that argument.
#[test]
fn rejects_writing_what_a_callback_result_views() {
    let drive =
        "let drive<C, T, F: Fn(C, mut usize) -> Option<T>>(source: C, move step: F): Option<T> {\
                   let mut at: usize = 0; return step(source, mut at); }";
    for lambda in [
        "(w: Vec<i32>, mut i: usize) => { let got = Vec.get(w, i); return got; }",
        "(w: Vec<i32>, mut i: usize) => { return Vec.get(w, i); }",
    ] {
        let first =
            format!("let firstAt(v: Vec<i32>): Option<View<i32>> {{ return drive(v, {lambda}); }}");
        let kept = check_source(
            "",
            &format!(
                "{drive} {first} let main(): i32 {{ let mut v: Vec<i32> = Vec.from([1, 2]);\
                   let x = firstAt(v); Vec.push(mut v, 8);\
                   return match (x) {{ | Option.Some {{ value }} => {{ value }} | Option.None => {{ 0 }} }}; }}"
            ),
        );
        assert_eq!(count_code(&kept, "O0004"), 1, "{lambda}: {kept:?}");
        let done = check_source(
            "",
            &format!(
                "{drive} {first} let main(): i32 {{ let mut v: Vec<i32> = Vec.from([1, 2]);\
                   let x = firstAt(v);\
                   let got = match (x) {{ | Option.Some {{ value }} => {{ value }} | Option.None => {{ 0 }} }};\
                   Vec.push(mut v, 8); return got; }}"
            ),
        );
        assert!(done.is_empty(), "{lambda}: {done:?}");
    }
}

#[test]
fn accepts_a_generic_result_after_its_last_use_or_without_references() {
    let generic = "let id<T>(move x: T): T { return x; }\
                   let first<T, U>(move x: T, move y: U): T { return x; }";
    for body in [
        // The borrow ends at the result's last use.
        "let main(mut p: Bin) { let q = id(p); touch(q); touch(p); }",
        // Only parameters that mention the result's type parameter lend.
        "let main(mut p: Bin) { let q = first(1, p); touch(p); let r = q; }",
        // A type parameter instantiated without a reference lends nothing.
        "let main() { let mut b = Bin { value: 1; }; let v = id(b.value); b.value = 2; let w = v; }",
    ] {
        let diagnostics = checked(&format!("{generic} {body}"));
        assert!(diagnostics.is_empty(), "{body}: {diagnostics:?}");
    }
}

#[test]
fn accepts_reusing_a_generic_value_a_where_predicate_makes_copy() {
    let codes: Vec<String> = check_source(
        "type Pair<T> = { a: T; b: T; } impl<T: Copy> Pair<T> = { when Copy; }",
        "let twice<T>(p: Pair<T>): Pair<T> where Pair<T>: Copy { let q = p; let r = p; return q; }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn rejects_reusing_a_generic_value_without_a_copy_predicate() {
    let codes: Vec<String> = check_source(
        "type Pair<T> = { a: T; b: T; } impl<T: Copy> Pair<T> = { when Copy; }",
        "let twice<T>(move p: Pair<T>): Pair<T> { let q = p; let r = p; return q; }",
    )
    .into_iter()
    .map(|diagnostic| diagnostic.code)
    .collect();
    assert_eq!(codes, ["O0001"], "{codes:?}");
}

// `impl<T: Copy> Copy for Wrap<T>` copies
// `Wrap<i32>` and moves `Wrap<Ticket>`.
#[test]
fn accepts_reusing_a_generic_copy_type_at_a_copy_argument() {
    let diagnostics = check_source(
        "type Wrap<T> = { v: T; }\
     impl<T: Copy> Wrap<T> = { when Copy; }",
        "let take<T>(move w: Wrap<T>): unit { }\
     let main(a: Wrap<i32>) { take(a); take(a); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_reusing_a_generic_copy_type_at_a_non_copy_argument() {
    let diagnostics = check_source(
        "type Wrap<T> = { v: T; }\
     impl<T: Copy> Wrap<T> = { when Copy; }\
     type Ticket = { id: i32; }",
        "let take<T>(move w: Wrap<T>): unit { }\
     let main(move h: Wrap<Ticket>) { take(move h); take(move h); }",
    );
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["O0001"], "{diagnostics:?}");
}
