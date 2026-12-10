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
