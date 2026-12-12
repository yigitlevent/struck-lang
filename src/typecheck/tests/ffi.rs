use super::*;

#[test]
fn rejects_requiring_explicit_exported_signatures_and_unsafe_casts() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "export let identity(value) { return value; }\
         let main() { return identity(1i32); }",
    );
    let checked = project.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0001"));
}

#[test]
fn rejects_inferring_return_types_and_checks_record_fields() {
    let project = TempProject::new("typecheck");
    project.write("types/main.srd", "type Point = { x: i32; y: i32; }");
    project.write(
        "src/main.sr",
        "let make(): Point { return Point { x: 1; y: 2; }; }\
         let invalid(): Point { return Point { x: true; }; }",
    );
    let checked = project.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0002"));
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0009"));
}

#[test]
fn rejects_boolean_conditions_and_call_arity() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let one(value: i32): i32 { return value; }\
         let main() { if (1) { one(); } }\
         let incomplete(flag: bool): i32 { if (flag) { return 1; } }\
         let complete(flag: bool): i32 {\
            if (flag) { return 1; } else { return 2; }\
         }",
    );
    let checked = project.check();
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0002"));
    assert!(checked
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "T0005"));
    assert_eq!(
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "T0011")
            .count(),
        1
    );
}

#[test]
fn rejects_inferring_private_parameters_from_calls_and_unconstrained_parameters() {
    let project = TempProject::new("typecheck");
    project.write(
        "src/main.sr",
        "let identity(value) { return value; }\
         let main() { return identity(1); }\
         let unconstrained(value) { return value; }",
    );
    let checked = project.check();
    assert_eq!(
        checked
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "T0003")
            .count(),
        1,
        "{:?}",
        checked.diagnostics
    );
    assert!(checked.diagnostics[0].primary.start_byte > 0);
}

// 02 §06.06: an `unsafe` block returns when the block it holds returns.
#[test]
fn accepts_a_function_whose_only_return_is_in_an_unsafe_block() {
    let diagnostics = check_source(
        "",
        "let first(p: Pointer<i32>): i32 { unsafe { return Pointer.read(p); } }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_an_unsafe_block_with_a_path_that_does_not_return() {
    let diagnostics = check_source(
        "",
        "let first(p: Pointer<i32>, ready: bool): i32 { unsafe { if (ready) { return Pointer.read(p); } } }",
    );
    assert_eq!(codes(&diagnostics), ["T0011"], "{diagnostics:?}");
}
