use super::*;

fn input(name: &str, text: &str) -> StageInput {
    StageInput {
        name: name.to_owned(),
        text: text.to_owned(),
        schema: false,
    }
}

/// A Struck program whose `stage echo` prints each file's text, and panics
/// on a file that starts with `PANIC`.
const ECHO: &str = r#"let main() {
  let args = Process.args();
  let mut index: usize = 3;

  while (index < Vec.len(args)) {
    let path = args[index].clone();
    let text = Result.expect(File.readText(path.clone()), "the input file reads");

    if (text.startsWith("PANIC")) {
      panic("planted");
    }

    print("== {path}");
    print(text);
    index = index + 1;
  }
}
"#;

#[test]
fn rejects_a_planted_difference_naming_its_input() {
    let Some(compiler) = struck_compiler("-O0") else {
        return;
    };
    let inputs = [
        input("first", "let a = 1;\n"),
        input("planted", "let b = 2; // PLANTED\n"),
        input("last", "let c = 3;\n"),
    ];
    let failures = compare_stage(&compiler.path, "lex", &inputs, |source| {
        let text = super::super::stage::stage_text("lex", source).unwrap();
        if source.text().contains("PLANTED") {
            text.replacen("Symbol Assign", "Symbol Plus", 1)
        } else {
            text
        }
    });
    assert!(
        failures.len() == 1 && failures[0].starts_with("planted: line 3: Struck"),
        "one failure, naming the planted input and its line {failures:?}"
    );
}

#[test]
fn rejects_a_planted_panic_only_on_its_input() {
    let project = TempProject::with_source("stage-echo", ECHO);
    let Some(echo) = build_program(project.path(), "-O0") else {
        return;
    };
    let inputs = [
        input("first", "one\n"),
        input("crashes", "PANIC\n"),
        input("after", "three\n"),
        input("differs", "four\n"),
    ];
    let failures = compare_stage(&echo.path, "echo", &inputs, |source| {
        source.text().replace("four", "4")
    });
    assert!(
        failures
            == [
                "crashes: the Struck program ended without finishing it".to_owned(),
                "differs: line 1: Struck Some(\"four\"), Rust Some(\"4\")".to_owned(),
            ],
        "the crash fails its own input, and the inputs after it still run {failures:?}"
    );
}
