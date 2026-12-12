use super::*;

/// Applies `code.fix` until it changes nothing, then checks that the project
/// has no diagnostics left and that `main` runs as it did before.
fn fixes_and_runs_the_same(project: &TempProject) -> Value {
    let sai = sai(project);
    let fixed = call(&sai, "code.fix", json!({}));
    let again = call(&sai, "code.fix", json!({}));
    assert_eq!(again["diagnostics"], json!([]), "{fixed}\n{again}");
    fixed
}

// 06 §15.16: `export` belongs before a function or binding of a `.sr`
// file; on a `.srd` declaration it is P0007, whose proven repair deletes it.
#[test]
fn accepts_fixing_export_on_a_schema_declaration() {
    let project = TempProject::with_files(
        "sai",
        "export type Point = { x: i32; y: i32; }",
        "let main(): i32 {\n  let p = Point { x: 3; y: 4 };\n  return p.x + p.y;\n}\n",
    );
    let fixed = fixes_and_runs_the_same(&project);
    let text = std::fs::read_to_string(project.path().join("types/main.srd")).unwrap();
    assert_eq!(text, "type Point = { x: i32; y: i32; }", "{fixed}");
    assert!(run_main(&project).contains('7'), "{text}");
}

// 06 §15.06 "The declaration decides the call form": a function without `this` is called through
// its type; on a value it is T0099, whose repair writes the type.
#[test]
fn accepts_fixing_a_function_without_this_called_on_a_value() {
    let project = TempProject::with_files(
        "sai",
        "type Rect = { w: i32; }\nimpl Rect = { let unit(): Rect; }",
        "impl Rect = { let unit() { return Rect { w: 7; }; } }\nlet main(): i32 {\n  let r = Rect.unit();\n  let s = r.unit();\n  return s.w;\n}\n",
    );
    let fixed = fixes_and_runs_the_same(&project);
    let text = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(text.contains("let s = Rect.unit();"), "{fixed}\n{text}");
    assert!(run_main(&project).contains('7'), "{text}");
}

// 06 §15.03 "Naming": a name in the wrong case is R0031, whose repair
// renames the declaration with every use.
#[test]
fn accepts_fixing_names_in_the_wrong_case() {
    let project = TempProject::with_source(
        "sai",
        "let max_mana: i32 = 3;\nlet add_mana(n: i32): i32 {\n  let Extra = n + max_mana;\n  return Extra;\n}\nlet main(): i32 { return add_mana(4); }\n",
    );
    let fixed = fixes_and_runs_the_same(&project);
    let text = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert_eq!(
        text,
        "let MAX_MANA: i32 = 3;\nlet addMana(n: i32): i32 {\n  let extra = n + MAX_MANA;\n  return extra;\n}\nlet main(): i32 { return addMana(4); }\n",
        "{fixed}"
    );
    assert!(run_main(&project).contains('7'), "{text}");
}
