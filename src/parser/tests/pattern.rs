use super::*;

// A match arm ends at its `}`: no `;` needs to follow it.
#[test]
fn accepts_a_last_match_arm_without_a_semicolon() {
    let (patterns, diagnostics) = arm_patterns(
        "let f(s: Shape): i32 { return match (s) { Circle => { 1 } Square => { 2 } }; }",
    );
    assert_eq!(patterns.len(), 2, "both arms are kept");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `Circle c` binds the payload.
#[test]
fn accepts_parsing_a_payload_binding_pattern() {
    let (patterns, diagnostics) =
        arm_patterns("let f(s: Shape): i32 { return match (s) { Circle c => { 1 } }; }");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let PatternKind::Variant {
        path,
        payload: VariantPayload::Binding(name, _, _),
    } = &patterns[0].kind
    else {
        panic!("expected a payload binding, got {:?}", patterns[0]);
    };
    assert_eq!(path, &["Circle"]);
    assert_eq!(name, "c");
}

// `_` skips a field or element.
#[test]
fn accepts_ignore_inside_a_pattern() {
    let (patterns, diagnostics) = arm_patterns(
        "let f(s: Shape): i32 { return match (s) { Circle { radius: _ } => { 1 } }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let PatternKind::Variant {
        payload: VariantPayload::Record(fields),
        ..
    } = &patterns[0].kind
    else {
        panic!("{:?}", patterns[0]);
    };
    assert!(matches!(
        fields[0].pattern.as_ref().map(|p| &p.kind),
        Some(PatternKind::Ignore)
    ));
}

// The C-style loop step accepts compound assignment.
#[test]
fn accepts_compound_assignment_as_a_for_loop_step() {
    let output = parse_code("let f() { for (let mut i = 0; i < 3; i += 1) { } }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

// A tuple pattern in a `for` header destructures each
// element, as `let (i, x) = element;` at the top of the body would.
#[test]
fn accepts_a_tuple_pattern_in_a_for_header() {
    let output = parse_code("let main() { for (let (i, (x, _)) in pairs) { use(i, x); } }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let Some(DeclarationKind::Function(function)) = output
        .module
        .declarations
        .first()
        .map(|declaration| &declaration.kind)
    else {
        panic!("a function {:?}", output.module);
    };
    let Some(Statement::ForEach { binding, body, .. }) = function
        .body
        .as_ref()
        .and_then(|body| body.statements.first())
    else {
        panic!("a `for` loop {function:?}");
    };
    assert_eq!(binding, "(i, (x, _))", "{binding}");
    assert!(
        matches!(body.statements.first(), Some(Statement::Destructure { .. })),
        "{body:?}"
    );
}

#[test]
fn rejects_a_refutable_or_mutable_for_pattern() {
    for text in [
        "let main() { for (let (1, x) in pairs) { } }",
        "let main() { for (let mut (i, x) in pairs) { } }",
    ] {
        let output = parse_code(text);
        let codes: Vec<&str> = output
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert_eq!(codes, ["P0015"], "{text}: {:?}", output.diagnostics);
    }
}
