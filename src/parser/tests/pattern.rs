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

/// The statements of the first function's body.
fn body_of(output: &ParseOutput) -> &Block {
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    function.body.as_ref().expect("a body")
}

// 06 §15.10 "Let-else": `let <pattern> = <value> else <block>;` is a
// `match` over the rest of the block, the `else` block its `_` arm.
#[test]
fn accepts_let_else_as_a_match_over_the_rest_of_the_block() {
    let text = "let f(o: Option<i32>): i32 {\n  let n = 1;\n  let .Some(x) = o else {\n    return 0;\n  };\n  let y = x + n;\n  return y;\n}\n";
    let output = parse_code(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let body = body_of(&output);
    assert_eq!(body.statements.len(), 2, "{body:?}");
    let Statement::Expression { expression, .. } = &body.statements[1] else {
        panic!("a match statement {:?}", body.statements[1]);
    };
    let ExpressionKind::Match { scrutinee, arms } = &expression.kind else {
        panic!("a match {expression:?}");
    };
    let span_text = |span: Span| &text[span.start as usize..span.end as usize];
    assert_eq!(
        span_text(expression.span),
        "let .Some(x) = o else {\n    return 0;\n  };"
    );
    assert_eq!(span_text(scrutinee.span), "o");
    assert_eq!(arms.len(), 2, "{arms:?}");
    assert!(arms.iter().all(|arm| arm.from_let_else), "{arms:?}");
    assert_eq!(span_text(arms[0].pattern.span), ".Some(x)");
    assert_eq!(
        arms[0].block.statements.len(),
        2,
        "the rest of the block {:?}",
        arms[0].block
    );
    assert!(
        matches!(arms[1].pattern.kind, PatternKind::Ignore),
        "{:?}",
        arms[1].pattern
    );
    assert_eq!(span_text(arms[1].block.span), "{\n    return 0;\n  }");
}

#[test]
fn accepts_let_else_with_a_qualified_variant_and_a_tuple() {
    for text in [
        "let f(s: Shape): i32 { let Shape.Circle { r } = s else { return 0; }; return r; }",
        "let f(p: (i32, Option<i32>)): i32 { let (a, .Some(b)) = p else { return 0; }; return a + b; }",
    ] {
        let output = parse_code(text);
        assert!(output.diagnostics.is_empty(), "{text}: {:?}", output.diagnostics);
        let body = body_of(&output);
        assert!(
            matches!(&body.statements[..], [Statement::Expression { expression, .. }] if matches!(expression.kind, ExpressionKind::Match { .. })),
            "{text}: {body:?}"
        );
    }
}

#[test]
fn rejects_let_else_without_a_block() {
    for text in [
        "let f(o: Option<i32>): i32 { let .Some(x) = o; return x; }",
        "let f(o: Option<i32>): i32 { let .Some(x) = o else; return x; }",
    ] {
        let output = parse_code(text);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"P0001"), "{text}: {:?}", output.diagnostics);
    }
}
