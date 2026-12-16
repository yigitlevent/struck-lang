use super::*;
use crate::driver::stage::stage_text;
use crate::source::SourceFile;

fn text_of(path: &str, source: &str) -> String {
    stage_text("parse", &SourceFile::new(path, source).unwrap()).unwrap()
}

#[test]
fn accepts_a_function_as_a_line_for_each_node() {
    let text = text_of("test.sr", "let one(): i32 { return 1; }");
    assert!(
        text == "Module 3
  Declaration 0 28 exported=false
    Function 0 28 id=2 name=\"one\" recursive=false attributeStart=0 effects=- test=-
      Result
        TypeExpression 11 14 id=0 path=\"i32\" package=- references=- dynamic=false tuple=false effects=- send=false sync=false constant=- pathSpan=11-14
      Body
        Block 15 28
          Return 17 26
            Literal 24 25 id=1 integer \"1\"
",
        "got {text}"
    );
}

#[test]
fn accepts_a_diagnostic_after_the_tree() {
    let text = text_of("test.sr", "let f() { return 1 }");
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines
            .last()
            .is_some_and(|line| line.starts_with("diagnostic P0001 ")),
        "the diagnostic ends the text {text}"
    );
}

#[test]
fn accepts_a_nesting_diagnostic_after_the_parse_diagnostics() {
    let source = "let f(a: i32) {\n  if (a == 1) {\n    if (a == 2) {\n      if (a == 3) {\n        if (a == 4) {\n          a = 5;\n        }\n      }\n    }\n  }\n}\n";
    let text = text_of("test.sr", source);
    assert!(
        text.lines()
            .last()
            .is_some_and(|line| line.starts_with("diagnostic W0003 ")),
        "the nesting warning ends the text {text}"
    );
}

#[test]
fn accepts_a_type_with_its_fields_and_variants() {
    let text = text_of("test.srd", "type Shape = | Circle { radius: i32 } | Dot;");
    assert!(
        text.contains("    Type 0 44 name=\"Shape\" table=-\n      Union\n        Variant 13 37 name=\"Circle\" form=Named fields=some constant=-\n          Field 24 35 name=\"radius\" pub=false flatten=false\n"),
        "got {text}"
    );
    assert!(
        text.contains("        Variant 38 43 name=\"Dot\" form=Named fields=none constant=-\n"),
        "got {text}"
    );
}

#[test]
fn accepts_patterns_and_guards_in_a_match() {
    let text = text_of(
        "test.sr",
        "let f(x: Option<i32>): i32 { return match (x) { | Some { value } if (value > 0) => { value } | None => { 0 } }; }",
    );
    assert!(text.contains("          Arm "), "an arm line {text}");
    assert!(text.contains("            Guard\n"), "a guard line {text}");
    assert!(text.contains("VariantPattern "), "a variant pattern {text}");
    assert!(text.contains("FieldPattern "), "a field pattern {text}");
}

#[test]
fn accepts_quoted_names_with_a_control_character() {
    assert!(
        quoted("a\"b\\c\u{1}") == "\"a\\\"b\\\\c\\u1;\"",
        "got {}",
        quoted("a\"b\\c\u{1}")
    );
}
