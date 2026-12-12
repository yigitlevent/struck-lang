//! 06 §15.10 "Let-else": tools see a let-else's bindings in the rest of
//! the block, with their types.

use super::*;

const TYPES: &str = "type Shape =\n  | Square { side: f32; }\n  | Circle { r: f32; }\n";

const SOURCE: &str = "let find(name: str): Option<Shape> {\n\
    \x20 return .None;\n\
    }\n\
    let area(name: str): f32 {\n\
    \x20 let .Some(shape) = find(name) else {\n\
    \x20   return 0.0;\n\
    \x20 };\n\
    \x20 let Shape.Square { side } = shape else {\n\
    \x20   return 0.0;\n\
    \x20 };\n\
    \x20 return side * side;\n\
    }\n";

fn at(sai: &Sai, offset: usize) -> Value {
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )["target"]
        .clone()
}

#[test]
fn accepts_symbol_at_a_let_else_binding_after_the_statement() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let use_of_shape = SOURCE.find("= shape").expect("needle") + 2;
    let target = at(&sai, use_of_shape);
    assert!(
        target["kind"] == "local" && target["name"] == "shape",
        "the binding {target}"
    );
    assert_eq!(target["type"]["name"], json!("Shape"), "{target}");
    let declared = &target["declarations"][0];
    assert_eq!(
        range_text(TYPES, SOURCE, declared),
        "shape",
        "declared in the pattern {target}"
    );
    let use_of_side = SOURCE.rfind("side").expect("needle");
    let target = at(&sai, use_of_side);
    assert!(
        target["kind"] == "local" && target["name"] == "side",
        "the binding {target}"
    );
    assert_eq!(target["type"]["name"], json!("f32"), "{target}");
}
