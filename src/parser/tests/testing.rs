use super::*;

fn only_function(output: &ParseOutput) -> (&Declaration, &Function) {
    let declaration = &output.module.declarations[0];
    let DeclarationKind::Function(function) = &declaration.kind else {
        panic!("expected a function {:?}", output.module);
    };
    (declaration, function)
}

#[test]
fn accepts_a_test_block() {
    let text = "test \"circle\" {\n    let r = 1;\n}\ntest \"square\" {\n}";
    let output = parse_code(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert!(
        output.module.declarations.len() == 2,
        "two tests {:?}",
        output.module
    );
    let (declaration, function) = only_function(&output);
    let (name, span) = function.test.clone().expect("the written name");
    assert!(name == "circle", "the name without quotes {name:?}");
    assert!(
        &text[span.start as usize..span.end as usize] == "\"circle\"",
        "the name's range is the string {span:?}"
    );
    assert!(
        function.name == "test#0" && function.parameters.is_empty() && function.result.is_none(),
        "a function no user can name, with no parameters {function:?}"
    );
    assert!(
        declaration.span.start == 0
            && declaration.span.end as usize == text.find("}\n").unwrap() + 1,
        "the declaration's range is the whole test {:?}",
        declaration.span
    );
    let DeclarationKind::Function(second) = &output.module.declarations[1].kind else {
        panic!("expected a function");
    };
    assert!(
        second.name == "test#1",
        "numbered in file order {:?}",
        second.name
    );
}

#[test]
fn accepts_a_test_with_effects() {
    let output = parse_code("@effects(io)\ntest \"prints\" {\n}");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let (_, function) = only_function(&output);
    assert!(
        function.effects.is_some(),
        "the attribute marks the test {function:?}"
    );
}

#[test]
fn rejects_test_as_a_name() {
    let output = parse_code("let skip(test: i32): i32 {\n    return test;\n}");
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(
        codes == ["P0025", "P0025"],
        "each use, and nothing else {:?}",
        output.diagnostics
    );
    let (_, function) = only_function(&output);
    assert!(
        function.parameters[0].name == "test",
        "parsing goes on with the name {function:?}"
    );
}

#[test]
fn rejects_a_test_with_parameters() {
    let output = parse_code("test \"any\" (n: i32) {\n}");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0001"),
        "a test takes no parameters {:?}",
        output.diagnostics
    );
}

#[test]
fn rejects_a_test_in_a_schema_file() {
    let output = parse_schema("test \"circle\" {\n}");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0004"),
        "a test is code {:?}",
        output.diagnostics
    );
}
