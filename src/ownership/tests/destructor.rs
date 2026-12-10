use super::*;

#[test]
fn accepts_destructor_bodies_with_proven_pure_calls() {
    let project = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "let leaf(value: i32) { }\
     let step(value: i32) { leaf(value); }\
     impl Bin = { let drop(mut this) { step(this.value); } }",
    );
    assert!(project.is_empty(), "{:?}", project);
}

#[test]
fn rejects_destructor_misdeclarations() {
    let no_receiver = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(): unit; }",
        "impl Bin = { let drop() { } }",
    );
    assert!(
        no_receiver
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        no_receiver.diagnostics()
    );

    let consuming = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(move this: Self): unit; }",
        "impl Bin = { let drop(move this: Self) { } }",
    );
    assert!(
        consuming
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        consuming.diagnostics()
    );

    let shared = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(this): unit; }",
        "impl Bin = { let drop(this) { } }",
    );
    assert!(
        shared
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        shared.diagnostics()
    );

    let foreign_parameter = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(value: i32): unit; }",
        "impl Bin = { let drop(value: i32) { } }",
    );
    assert!(
        foreign_parameter
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        foreign_parameter.diagnostics()
    );

    let with_result = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this) : i32; }",
        "impl Bin = { let drop(mut this): i32 { return 1; } }",
    );
    assert!(
        with_result
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        with_result.diagnostics()
    );
}

#[test]
fn rejects_direct_destructor_calls() {
    let project = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { } }\
     let main() {\
         let b: Bin = Bin { value: 1 };\
         b.drop();\
     }",
    );
    assert!(
        project
            .diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == "O0009"),
        "{:?}",
        project.diagnostics()
    );
}

#[test]
fn accepts_tracking_destruction_obligations_in_reverse_initialization_order() {
    let project = temp_project(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) { } }\
     let main() {\
         let a: Bin = Bin { value: 1 };\
         let b: Bin = Bin { value: 2 };\
     }",
    );
    let output = project.output();
    let destroys: Vec<&crate::safety::SafetyFact> = output
        .safety_facts
        .iter()
        .filter(|fact| fact.operation == crate::safety::SafetyOperation::Destroy)
        .collect();
    let root_destroys = destroys
        .iter()
        .filter(|fact| matches!(&fact.place, Some(place) if place.projections.is_empty()))
        .copied()
        .collect::<Vec<_>>();
    assert!(
        root_destroys.iter().any(|fact| fact
            .place
            .as_ref()
            .and_then(|place| match &place.root {
                crate::safety::PlaceRoot::Local { name, .. } if name == "a" => Some(()),
                _ => None,
            })
            .is_some()),
        "missing destruction of `a`: {destroys:?}"
    );
    assert!(
        root_destroys.iter().any(|fact| fact
            .place
            .as_ref()
            .and_then(|place| match &place.root {
                crate::safety::PlaceRoot::Local { name, .. } if name == "b" => Some(()),
                _ => None,
            })
            .is_some()),
        "missing destruction of `b`: {destroys:?}"
    );
    // Field destruction obligations appear for the `value` field of each
    // record, linked to the declaring destructor body.
    for name in ["a", "b"] {
        let root = root_destroys
            .iter()
            .find(|fact| {
                fact.place
                    .as_ref()
                    .and_then(|place| match &place.root {
                        crate::safety::PlaceRoot::Local { name: local, .. } if local == name => {
                            Some(())
                        }
                        _ => None,
                    })
                    .is_some()
            })
            .copied()
            .unwrap();
        assert!(
            root.related
                .iter()
                .any(|range| range.path.contains("main.sr")),
            "destruction of `{name}` must link its destructor body: {root:?}"
        );
        assert!(
            root.state == crate::safety::OwnershipState::Initialized,
            "{root:?}"
        );
        assert!(
            destroys
                .iter()
                .any(|fact| fact.place.as_ref().is_some_and(|place| {
                    matches!(&place.root,
                    crate::safety::PlaceRoot::Local { name: root_name, .. }
                    if root_name == name)
                        && matches!(
                            &place.projections[..],
                            [crate::safety::PlaceProjection::Field { name: field }]
                            if field == "value"
                        )
                })),
            "missing field destruction of `{name}.value`: {destroys:?}"
        );
    }
}

#[test]
fn accepts_arithmetic_and_local_helpers_in_destructors() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { let drop(mut this): unit; }",
        "impl Bin = { let drop(mut this) {\
         let twice(value: i32): i32 { return value + value; }\
         let total = twice(this.value) * 2;\
     } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_foreign_teardown_calls_inside_unsafe_in_destructors() {
    let diagnostics = check_source(
        "type Bin = { value: i32; }\
     impl Bin = { @effects(unsafe) let drop(mut this): unit; }",
        "extern \"C\" { @effects() import let release(handle: i32): i32; }\
     impl Bin = { let drop(mut this) { unsafe { release(this.value); } } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Found by the SAI fuzzer: T0030 is reported on the schema module, so the
// code module is still checked, and dropping an infinitely sized record
// recursed through its fields until the stack overflowed.
#[test]
fn rejects_dropping_an_infinitely_sized_record_terminates() {
    let project = temp_project(
        "type Bin = { main: Bin; }\
         type A = { b: B; } type B = { a: A; }",
 "let consume(move value: Bin) { }\
         let main(flag: bool, move value: Bin, move pair: A) { if (flag) { consume(move value); } consume(move value); }",
    );
    let project_source = load_project(project.path()).unwrap();
    let analysis = analyze(&mut resolve_project(&project_source));
    assert!(
        analysis.diagnostics.iter().any(|d| d.code == "T0030"),
        "{:?}",
        analysis.diagnostics
    );
}

// A block's local can't be dropped while a view or a
// container declared outside the block still borrows it.
#[test]
fn rejects_a_local_dropped_while_an_outer_holder_borrows_it() {
    for source in [
        "let main(flag: bool): i32 { let p = P { x: 1; }; let mut r: View<P> = p; \
         if (flag) { let q = P { x: 2; }; r = q; } return r.x; }",
        "@effects(alloc) let main(flag: bool): i32 { let mut v: Vec<View<P>> = Vec.new(); \
         if (flag) { let q = P { x: 1; }; Vec.push(mut v, q); } let n = Vec.len(v); return 0; }",
        "let main(flag: bool): i32 { let p = P { x: 1; }; let rp: View<P> = p; let mut o = Option.Some { value: rp }; \
         if (flag) { let q = P { x: 2; }; o = Option.Some { value: q }; } \
         return match (o) { Some { value: r } => { r.x } None => { 0 } }; }",
    ] {
        let diagnostics = check_source(P, source);
        assert_eq!(
            count_code(&diagnostics, "O0004"),
            1,
            "{source} {diagnostics:?}"
        );
        assert!(
            diagnostics[0].message.contains("still borrowed"),
            "{source} {diagnostics:?}"
        );
    }
}
