//! 01 §05.03 "Cheap variants" and "`is` expressions", 06 §15.05
//! "Or-patterns": tools see the variant a `.Name` names and the one
//! binding the patterns of an arm share.

use super::*;

const TYPES: &str = "type Shape = | Circle { r: i32 } | Square { side: i32 } | Dot;\n";

const SOURCE: &str = "let size(s: Shape): i32 {\n\
      return match (s) {\n\
        .Circle { r: x } | .Square { side: x } if (x > 10) => { x * 2 }\n\
        .Circle { r: x } | .Square { side: x } => { x }\n\
        .Dot => { 0 }\n\
      };\n\
    }\n\
    let main(): i32 {\n\
      let s: Shape = .Square { side: 3 };\n\
      let o: Option<i32> = .Some(4);\n\
      if (o is .Some(n) && n > 2) { return n; }\n\
      return size(s) + size(Shape.Dot) + radius(s);\n\
    }\n\
    let radius(s: Shape): i32 {\n\
      return match (s) {\n\
        .Circle(y) => { y }\n\
        .Square | .Dot => { 0 }\n\
      };\n\
    }\n\
    let bare(s: Shape): i32 {\n\
      return match (s) {\n\
        Circle { r } => { r }\n\
        Shape.Square { side } => { side }\n\
        Dot => { 0 }\n\
      };\n\
    }\n";

fn at(sai: &Sai, needle: &str, skip: usize) -> Value {
    let offset = SOURCE.find(needle).expect("needle") + skip;
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )
}

#[test]
fn accepts_hover_on_a_dot_variant_as_the_variant_it_names() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    for (needle, skip, name) in [(".Square { side: 3", 1, "Square"), (".Some(4)", 1, "Some")] {
        let target = &at(&sai, needle, skip)["target"];
        assert!(
            target["name"]
                .as_str()
                .is_some_and(|got| got.ends_with(name)),
            "{needle}: {target}"
        );
    }
}

#[test]
fn accepts_references_to_an_or_pattern_binding_from_every_pattern() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let offset = SOURCE.find("x * 2").expect("needle");
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let found = result["references"].as_array().expect("references").len();
    // Both patterns declare `x`; the guard and the block read it.
    assert!(found >= 3, "{result}");
}

#[test]
fn accepts_hover_on_an_is_binding_as_a_local() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let target = &at(&sai, "n > 2", 0)["target"];
    assert_eq!(target["name"], json!("n"), "{target}");
}

#[test]
fn accepts_definition_of_a_dot_variant_at_its_declaration() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let target = &at(&sai, ".Square { side: 3", 1)["target"];
    let declared = range_text(TYPES, SOURCE, &target["declarations"][0]);
    assert!(
        declared.contains("Square { side: i32 }"),
        "declared in the union {declared:?} {target}"
    );
}

#[test]
fn accepts_a_positional_payload_as_its_variant_and_a_local() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let variant = &at(&sai, ".Circle(y)", 1)["target"];
    assert!(
        variant["name"]
            .as_str()
            .is_some_and(|got| got.ends_with("Circle")),
        "the variant {variant}"
    );
    let binding = &at(&sai, "{ y }", 2)["target"];
    assert!(
        binding["kind"] == "local" && binding["name"] == "y",
        "the payload's field binds `y` {binding}"
    );
    assert!(
        binding["type"]["name"] == "i32",
        "`y` has the field's type {binding}"
    );
}

#[test]
fn accepts_hover_on_a_binding_inside_a_guard() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let target = &at(&sai, "x > 10", 0)["target"];
    assert!(
        target["kind"] == "local" && target["name"] == "x",
        "the guard reads the arm's `x` {target}"
    );
}

#[test]
fn accepts_hover_on_a_variant_a_pattern_names_alone() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    for (needle, skip, name) in [
        (".Circle(y)", 1, "Circle"),
        (".Dot => { 0 }", 1, "Dot"),
        (".Square | .Dot", 1, "Square"),
        (".Some(n)", 1, "Some"),
        ("\nCircle { r } =>", 1, "Circle"),
        ("\nDot => {", 1, "Dot"),
    ] {
        let target = &at(&sai, needle, skip)["target"];
        assert!(
            target["kind"] == "variant" && target["name"] == name,
            "{needle:?}: {target}"
        );
    }
}

#[test]
fn accepts_references_to_a_variant_from_dot_patterns() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let offset = SOURCE.find(".Square | .Dot").expect("needle") + 1;
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let found = result["references"].as_array().expect("references").len();
    // Four dot patterns, one dot expression and `Shape.Square { side }`.
    assert!(found >= 6, "{result}");
}

/// `Shape.Dot` written as a path names the variant, not a field of
/// `Shape`, wherever it stands.
#[test]
fn accepts_a_variant_written_as_a_path_at_its_name() {
    let types = "type Shape = | Circle { r: i32 } | Dot;\n";
    let code = "let size(s: Shape): i32 { return 0; }\n\
                let main(): i32 { let k: Shape = Shape.Dot; return size(Shape.Dot); }\n";
    let project = temp_project(types, code);
    let sai = sai(&project);
    for offset in [
        code.find("Shape.Dot").unwrap() + 7,
        code.rfind("Shape.Dot").unwrap() + 7,
    ] {
        let at = call(
            &sai,
            "symbol.at",
            json!({ "path": "src/main.sr", "offset": offset }),
        );
        assert_eq!(at["target"]["kind"], "variant", "{at}");
        assert_eq!(at["target"]["symbol"]["name"], "Shape.Dot", "{at}");
    }
}
