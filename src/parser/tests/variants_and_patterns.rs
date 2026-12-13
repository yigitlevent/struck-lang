use super::*;

/// The value of the first binding, `let value = …;`.
fn value_of(output: &ParseOutput) -> &Expression {
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    &binding.value
}

/// The arms of the match `let value = match (x) { … };` holds.
fn arms_of(output: &ParseOutput) -> &[MatchArm] {
    let ExpressionKind::Match { arms, .. } = &value_of(output).kind else {
        panic!("expected a match, got {:?}", value_of(output).kind);
    };
    arms
}

#[test]
fn accepts_dot_variants_with_no_payload_a_position_or_fields() {
    for (text, positional, fields) in [
        ("let value = .None;", 0, 0),
        ("let value = .Some(1);", 1, 0),
        ("let value = .Overflow { at: 3 };", 0, 1),
    ] {
        let output = parse_code(text);
        assert!(
            output.diagnostics.is_empty(),
            "{text}: {:?}",
            output.diagnostics
        );
        let ExpressionKind::Variant { payload, .. } = &value_of(&output).kind else {
            panic!(
                "{text}: expected a variant, got {:?}",
                value_of(&output).kind
            );
        };
        let (got_positional, got_fields) = match payload {
            VariantArguments::None => (0, 0),
            VariantArguments::Positional(values) => (values.len(), 0),
            VariantArguments::Record(values) => (0, values.len()),
        };
        assert!(
            (got_positional, got_fields) == (positional, fields),
            "{text}: {payload:?}"
        );
    }
}

#[test]
fn accepts_or_patterns_guards_and_positional_payloads_in_arms() {
    let output = parse_code(
        "let value = match (s) {\
            .Circle { r } | .Square { side: r } if (r > 1) => { r }\
            Some(n) => { n }\
            .Dot => { 0 }\
         };",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let arms = arms_of(&output);
    let PatternKind::Or(alternatives) = &arms[0].pattern.kind else {
        panic!("expected an or-pattern, got {:?}", arms[0].pattern.kind);
    };
    assert!(alternatives.len() == 2, "{alternatives:?}");
    assert!(arms[0].guard.is_some(), "the first arm has a guard");
    assert!(
        matches!(
            arms[1].pattern.kind,
            PatternKind::Variant {
                payload: VariantPayload::Positional(_),
                ..
            }
        ),
        "{:?}",
        arms[1].pattern.kind
    );
}

// 06 §15.05 "Or-patterns": an arm may start with `|`.
#[test]
fn accepts_a_leading_bar_before_an_arm() {
    let output =
        parse_code("let value = match (s) { | .Circle | .Square => { 1 } | .Dot => { 0 } };");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let arms = arms_of(&output);
    assert!(arms.len() == 2, "two arms {arms:?}");
    assert!(
        matches!(&arms[0].pattern.kind, PatternKind::Or(alternatives) if alternatives.len() == 2),
        "the first arm is one or-pattern {:?}",
        arms[0].pattern.kind
    );
    assert!(
        matches!(arms[1].pattern.kind, PatternKind::Variant { .. }),
        "the second arm is one variant {:?}",
        arms[1].pattern.kind
    );
}

#[test]
fn accepts_an_or_pattern_binding_one_node_in_each_pattern() {
    let output =
        parse_code("let value = match (s) { .Circle { r } | .Square { side: r } => { r } };");
    let PatternKind::Or(alternatives) = &arms_of(&output)[0].pattern.kind else {
        panic!("expected an or-pattern");
    };
    let node = |pattern: &Pattern| match &pattern.kind {
        PatternKind::Variant {
            payload: VariantPayload::Record(fields),
            ..
        } => match &fields[0].pattern {
            Some(inner) => inner.id,
            None => fields[0].id,
        },
        other => panic!("expected a record payload, got {other:?}"),
    };
    assert!(
        node(&alternatives[0]) == node(&alternatives[1]),
        "`r` declares one binding: {alternatives:?}"
    );
}

#[test]
fn accepts_is_at_comparison_precedence_under_and() {
    let output = parse_code("let value = o is .Some(n) && n > 2;");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ExpressionKind::Binary {
        operator: BinaryOperator::And,
        left,
        ..
    } = &value_of(&output).kind
    else {
        panic!(
            "expected `&&` at the root, got {:?}",
            value_of(&output).kind
        );
    };
    assert!(
        matches!(left.kind, ExpressionKind::Is { .. }),
        "{:?}",
        left.kind
    );
}

#[test]
fn accepts_an_or_pattern_on_the_right_of_is() {
    let output = parse_code("let value = s is .Circle { r: _ } | .Dot;");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ExpressionKind::Is { pattern, .. } = &value_of(&output).kind else {
        panic!("expected `is`, got {:?}", value_of(&output).kind);
    };
    assert!(
        matches!(pattern.kind, PatternKind::Or(_)),
        "{:?}",
        pattern.kind
    );
}

#[test]
fn rejects_a_trailing_bar_in_an_or_pattern() {
    let output = parse_code("let value = match (s) { .Circle | => { 1 } .Dot => { 0 } };");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0001"),
        "a `|` needs a pattern after it {:?}",
        output.diagnostics
    );
}

#[test]
fn accepts_is_under_not_as_the_operand_of_not() {
    let output = parse_code("let value = !(x is .Some(n));");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ExpressionKind::Unary { operand, .. } = &value_of(&output).kind else {
        panic!("expected `!`, got {:?}", value_of(&output).kind);
    };
    assert!(
        matches!(operand.kind, ExpressionKind::Is { .. }),
        "`!` applies to the whole test {:?}",
        operand.kind
    );
}
