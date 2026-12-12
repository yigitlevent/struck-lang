//! Argument marks and `mut` patterns (02 §06.01.06).

use super::*;

/// The arguments of the call in `let main() { <call>; }`.
fn call_arguments(output: &ParseOutput) -> Vec<Expression> {
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let Some(Statement::Expression { expression, .. }) =
        function.body.as_ref().unwrap().statements.first()
    else {
        panic!("expected a call statement");
    };
    let ExpressionKind::Call { arguments, .. } = &expression.kind else {
        panic!("expected a call, got {expression:?}");
    };
    arguments.clone()
}

fn mark(expression: &Expression) -> Option<UnaryOperator> {
    match &expression.kind {
        ExpressionKind::Unary {
            operator: operator @ (UnaryOperator::Mut | UnaryOperator::Move),
            ..
        } => Some(*operator),
        _ => None,
    }
}

#[test]
fn accepts_mut_and_move_marks_on_arguments() {
    let output = parse_code("let main() { push(mut history, move entry, count); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let marks: Vec<_> = call_arguments(&output).iter().map(mark).collect();
    assert_eq!(
        marks,
        [Some(UnaryOperator::Mut), Some(UnaryOperator::Move), None],
        "one mark per argument"
    );
}

#[test]
fn accepts_a_mark_on_a_placeholder_and_on_a_field() {
    let output = parse_code("let main() { advance(mut $, mut world.bodies.x, rates); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let arguments = call_arguments(&output);
    let ExpressionKind::Unary { operand, .. } = &arguments[0].kind else {
        panic!("expected a mark, got {:?}", arguments[0]);
    };
    assert!(
        matches!(operand.kind, ExpressionKind::Placeholder),
        "`mut $` marks the placeholder: {operand:?}"
    );
    assert_eq!(
        mark(&arguments[1]),
        Some(UnaryOperator::Mut),
        "{arguments:?}"
    );
}

#[test]
fn accepts_a_move_lambda_as_an_argument() {
    let output = parse_code("let main() { run(move () => { work(); }); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let arguments = call_arguments(&output);
    assert!(
        matches!(
            arguments[0].kind,
            ExpressionKind::Lambda { is_move: true, .. }
        ),
        "`move () =>` stays a lambda: {:?}",
        arguments[0]
    );
}

#[test]
fn accepts_a_mut_pattern_in_a_match_arm_and_a_for_tuple() {
    let (patterns, diagnostics) = arm_patterns(
        "let f(o: Option<Row>): i32 { return match (o) { Some { value: mut row } => { 1 } None => { 0 } }; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let PatternKind::Variant {
        payload: VariantPayload::Record(fields),
        ..
    } = &patterns[0].kind
    else {
        panic!("expected a record variant pattern: {:?}", patterns[0]);
    };
    assert!(
        matches!(
            fields[0].pattern.as_ref().map(|pattern| &pattern.kind),
            Some(PatternKind::Reference { mutable: true, name }) if name == "row"
        ),
        "{fields:?}"
    );
    let output = parse_code(
        "let main() { for (let (mut value, rate) in Slice.zipMut(mut values, rates)) { } }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn rejects_ref_mut_in_a_let_pattern() {
    let output = parse_code("let main() { let (ref mut a, b) = pair; }");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001", "P0015"], "{:?}", output.diagnostics);
}

/// The parameters of the first declaration, a function.
fn parameters(output: &ParseOutput) -> Vec<Parameter> {
    match &output.module.declarations[0].kind {
        DeclarationKind::Function(function) => function.parameters.clone(),
        DeclarationKind::Impl(implementation) => implementation.methods[0].parameters.clone(),
        other => panic!("expected a function, got {other:?}"),
    }
}

#[test]
fn accepts_mut_and_move_parameters_as_their_types() {
    let output = parse_code("let record(mut history: Vec<i32>, move entry: Entry, count: i32) { }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let parameters = parameters(&output);
    let modes: Vec<_> = parameters.iter().map(|parameter| parameter.mode).collect();
    assert_eq!(
        modes,
        [ParameterMode::Mut, ParameterMode::Move, ParameterMode::Read],
        "the written modes"
    );
    let references: Vec<_> = parameters
        .iter()
        .map(|parameter| parameter.ty.as_ref().unwrap().references.clone())
        .collect();
    assert_eq!(
        references,
        [vec![ReferenceKind::Mutable], vec![], vec![]],
        "`mut` is a `&mut` type, `move` a value"
    );
}

#[test]
fn accepts_mut_and_move_receivers_as_their_types() {
    let output = parse_code(
        "impl Counter = { let bump(mut this) { } let take(move this): i32 { return 0; } }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Impl(implementation) = &output.module.declarations[0].kind else {
        panic!("expected an impl");
    };
    let receivers: Vec<_> = implementation
        .methods
        .iter()
        .map(|method| (method.parameters[0].mode, method.declared_receiver()))
        .collect();
    assert_eq!(
        receivers,
        [
            (ParameterMode::Mut, Some(ReceiverMode::Mutable)),
            (ParameterMode::Move, Some(ReceiverMode::Consume)),
        ],
        "`mut this` is `this: &mut Self`, `move this` is `this: Self`"
    );
}

#[test]
fn accepts_a_mut_parameter_in_a_lambda_and_an_extern_function() {
    let output = parse_code("let main() { let f = (mut v: Vec<i32>) => { }; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let output =
        parse_code("extern \"C\" { @effects() import let fill(mut buffer: Buffer): unit; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn accepts_modes_in_a_function_type() {
    let output = parse_code("let apply<F: Fn(mut Vec<u8>, move Entry, i32) -> bool>(f: F) { }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let callable = function.type_parameters[0]
        .bounds
        .first()
        .and_then(|bound| bound.callable.as_ref())
        .expect("a function type");
    assert_eq!(
        callable.modes,
        [ParameterMode::Mut, ParameterMode::Move, ParameterMode::Read],
        "the written modes"
    );
    let references: Vec<_> = callable
        .parameters
        .iter()
        .map(|parameter| parameter.references.clone())
        .collect();
    assert_eq!(
        references,
        [vec![ReferenceKind::Mutable], vec![], vec![]],
        "`mut` is a `&mut` of the type"
    );
}

#[test]
fn accepts_a_move_mut_parameter_as_an_owned_binding_the_body_changes() {
    let output =
        parse_code("let sorted(move mut v: Vec<i32>, move w: Vec<i32>): Vec<i32> { return v; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let parameters = parameters(&output);
    let written: Vec<_> = parameters
        .iter()
        .map(|parameter| (parameter.mode, parameter.mutable))
        .collect();
    assert_eq!(
        written,
        [(ParameterMode::Move, true), (ParameterMode::Move, false)],
        "`move mut` is a `move` parameter the body may change"
    );
    assert!(
        parameters[0].ty.as_ref().unwrap().references.is_empty(),
        "the `mut` is no part of the type"
    );
}

#[test]
fn accepts_modes_on_a_lambda_parameter() {
    let output = parse_code(
        "let main() { let f = move (move e: Entry, mut v: Vec<i32>, move mut w: Vec<i32>) => { }; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let Some(Statement::Binding(binding)) = function
        .body
        .as_ref()
        .and_then(|body| body.statements.first())
    else {
        panic!("expected a `let`");
    };
    let ExpressionKind::Lambda {
        is_move,
        parameters,
        ..
    } = &binding.value.kind
    else {
        panic!("expected a lambda: {:?}", binding.value);
    };
    assert!(
        is_move,
        "`move` before the list still moves the captures in"
    );
    let written: Vec<_> = parameters
        .iter()
        .map(|parameter| (parameter.mode, parameter.mutable))
        .collect();
    assert_eq!(
        written,
        [
            (ParameterMode::Move, false),
            (ParameterMode::Mut, false),
            (ParameterMode::Move, true)
        ],
        "each parameter's mode"
    );
}

// 02 §06.01.04 "A `let` from a place", rule 5: `move` states that a `let`
// moves its place; the mark spans the word and the place.
#[test]
fn accepts_a_move_mark_on_a_let_value() {
    let source = "let main() { let name = move entry.name; let run = move () => { }; }";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let statements = &function.body.as_ref().unwrap().statements;
    let [Statement::Binding(first), Statement::Binding(second)] = statements.as_slice() else {
        panic!("expected two bindings, got {statements:?}");
    };
    assert_eq!(mark(&first.value), Some(UnaryOperator::Move), "{first:?}");
    let span = first.value.span;
    assert_eq!(
        &source[span.start as usize..span.end as usize],
        "move entry.name",
        "the mark's span"
    );
    assert!(
        matches!(second.value.kind, ExpressionKind::Lambda { .. }),
        "`move` before a lambda is a `move` lambda: {second:?}"
    );
}

#[test]
fn rejects_a_move_mark_on_a_global_let() {
    let output = parse_code("let g = move h;");
    assert!(
        !output.diagnostics.is_empty(),
        "a global has no place to move"
    );
}
