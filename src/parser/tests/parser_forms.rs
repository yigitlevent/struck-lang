//! Lambda expression bodies, field shorthand and `|> try` (06 §15.08
//! "Lambdas" and "Field shorthand", 03 §09.05 "Propagation with `try`"):
//! each is a form that exists, with the written span.

use super::*;

/// The body of the function named `name`.
fn body_of<'a>(output: &'a ParseOutput, name: &str) -> &'a Block {
    output
        .module
        .declarations
        .iter()
        .find_map(|declaration| match &declaration.kind {
            DeclarationKind::Function(function) if function.name == name => function.body.as_ref(),
            DeclarationKind::Impl(implementation) => implementation
                .methods
                .iter()
                .find(|method| method.name == name)
                .and_then(|method| method.body.as_ref()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

/// The value of the last statement of `block`, a `return`.
fn returned(block: &Block) -> &Expression {
    match block.statements.last() {
        Some(Statement::Return {
            value: Some(value), ..
        }) => value,
        other => panic!("expected a return, got {other:?}"),
    }
}

fn text(source: &str, span: Span) -> &str {
    &source[span.start as usize..span.end as usize]
}

/// The value of the binding `let name = …;` in the body of `main`.
fn bound<'a>(output: &'a ParseOutput, name: &str) -> &'a Expression {
    body_of(output, "main")
        .statements
        .iter()
        .find_map(|statement| match statement {
            Statement::Binding(binding) if binding.name == name => Some(&binding.value),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no binding `{name}`"))
}

fn lambda_body(expression: &Expression) -> &Expression {
    let ExpressionKind::Lambda {
        parameters, body, ..
    } = &expression.kind
    else {
        panic!("expected a lambda, got {expression:?}");
    };
    assert_eq!(parameters.len(), 1, "one parameter {parameters:?}");
    returned(body)
}

#[test]
fn rejects_a_trailing_expression_in_a_functions_body() {
    // 06 §15.03 rule 6: P0033, whose repair writes the `return`.
    let output = parse_code("let double(x: i32): i32 { x * 2 }");
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0033"], "{:?}", output.diagnostics);
}

#[test]
fn accepts_a_lambda_with_an_expression_body() {
    let source = "let main() {\n  let next = (n: i64) => n + 1;\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(
        text(source, lambda_body(bound(&output, "next")).span),
        "n + 1"
    );
    let ExpressionKind::Lambda { body, .. } = &bound(&output, "next").kind else {
        panic!("expected a lambda");
    };
    assert!(body.holds_only_value(), "{body:?}");
}

#[test]
fn accepts_a_lambda_with_an_expression_body_inside_a_pipe() {
    let source = "let main() {\n  let total = xs |> map((n: i64) => n * 2) |> sum();\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ExpressionKind::Binary { left, .. } = &bound(&output, "total").kind else {
        panic!("expected a pipe");
    };
    let ExpressionKind::Binary { right, .. } = &left.kind else {
        panic!("expected a pipe");
    };
    let ExpressionKind::Call { arguments, .. } = &right.kind else {
        panic!("expected a call");
    };
    assert_eq!(text(source, lambda_body(&arguments[0]).span), "n * 2");
}

#[test]
fn accepts_each_field_shorthand_in_a_call_and_in_a_pipe() {
    let source = "let main() {\n  let a = map(xs, .position);\n  let b = xs |> filter(.health > 0.0);\n  let c = xs |> filter(.name.len() > 3);\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let argument = |name: &str, index: usize| -> &Expression {
        let mut value = bound(&output, name);
        if let ExpressionKind::Binary { right, .. } = &value.kind {
            value = right;
        }
        let ExpressionKind::Call { arguments, .. } = &value.kind else {
            panic!("expected a call {value:?}");
        };
        &arguments[index]
    };
    for (name, index, written) in [
        ("a", 1, ".position"),
        ("b", 0, ".health > 0.0"),
        ("c", 0, ".name.len() > 3"),
    ] {
        let lambda = argument(name, index);
        assert_eq!(text(source, lambda.span), written);
        assert_eq!(text(source, lambda_body(lambda).span), written);
    }
    let ExpressionKind::Field { value, name } = &lambda_body(argument("a", 1)).kind else {
        panic!("expected a field");
    };
    assert_eq!(name, "position");
    assert!(
        matches!(&value.kind, ExpressionKind::Name(name) if name == SHORTHAND_PARAMETER),
        "{value:?}"
    );
}

#[test]
fn accepts_a_variant_after_a_dot_as_no_field_shorthand() {
    let output = parse_code("let main() {\n  let a = f(.Some);\n}");
    assert!(
        !output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P0029" || diagnostic.code == "P0030"),
        "{:?}",
        output.diagnostics
    );
}

#[test]
fn rejects_a_field_shorthand_outside_an_argument() {
    let source = "let main() {\n  let f = .health;\n}";
    let output = parse_code(source);
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0029"], "{:?}", output.diagnostics);
    let diagnostic = &output.diagnostics[0];
    assert_eq!(
        diagnostic.primary.start_byte,
        source.find(".health").unwrap() as u32
    );
    assert_eq!(
        diagnostic.repairs[0].edits[0].replacement,
        "(p) => p.health"
    );
}

#[test]
fn rejects_a_field_shorthand_that_reads_its_value_twice() {
    let source = "let main() {\n  let a = map(xs, .x * .x);\n}";
    let output = parse_code(source);
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0030"], "{:?}", output.diagnostics);
    let diagnostic = &output.diagnostics[0];
    assert_eq!(
        diagnostic.primary.start_byte,
        source.rfind(".x").unwrap() as u32
    );
    assert_eq!(
        diagnostic.repairs[0].edits[0].replacement,
        "(p) => p.x * p.x"
    );
}

#[test]
fn accepts_a_nested_field_shorthand_as_its_own_lambda() {
    let source = "let main() {\n  let a = map(xs, .items |> filter(.alive));\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

/// The `try` node of `expression`, and the operand it propagates.
fn try_operand(expression: &Expression) -> &Expression {
    match &expression.kind {
        ExpressionKind::Unary {
            operator: UnaryOperator::Try,
            operand,
        } => operand,
        other => panic!("expected a try, got {other:?}"),
    }
}

#[test]
fn accepts_try_as_a_last_a_middle_and_an_argument_stage() {
    let source = "let main() {\n  let a = parse(text) |> try;\n  let b = read(path) |> try |> parse($) |> try;\n  let c = rest(tokens, apply(op) |> try, next);\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let a = bound(&output, "a");
    assert_eq!(text(source, a.span), "parse(text) |> try");
    assert_eq!(text(source, try_operand(a).span), "parse(text)");
    let b = bound(&output, "b");
    let ExpressionKind::Binary {
        operator: BinaryOperator::Pipeline,
        left,
        ..
    } = &try_operand(b).kind
    else {
        panic!("expected a pipe under the last try");
    };
    assert_eq!(text(source, try_operand(left).span), "read(path)");
    let ExpressionKind::Call { arguments, .. } = &bound(&output, "c").kind else {
        panic!("expected a call");
    };
    assert_eq!(text(source, try_operand(&arguments[1]).span), "apply(op)");
}

#[test]
fn rejects_a_prefix_try_with_the_stage_as_its_repair() {
    for (written, replacement) in [
        ("let a = try parse(text);", "parse(text) |> try"),
        (
            "let a = try (read(p) |> parse($));",
            "read(p) |> parse($) |> try",
        ),
        ("let a = 1 + try parse(text);", "(parse(text) |> try)"),
        ("let a = try parse(text) + 1;", "(parse(text) |> try)"),
        ("let a = try parse(text) |> f($);", "parse(text) |> try"),
        ("let a = f(try parse(text), 2);", "parse(text) |> try"),
    ] {
        let source = format!("let main() {{\n  {written}\n}}");
        let output = parse_code(&source);
        let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["P0031"], "{written}: {:?}", output.diagnostics);
        let diagnostic = &output.diagnostics[0];
        assert_eq!(
            diagnostic.primary.start_byte,
            source.find("try").unwrap() as u32,
            "{written}"
        );
        assert_eq!(
            diagnostic.repairs[0].edits[0].replacement, replacement,
            "{written}"
        );
    }
}

#[test]
fn accepts_a_match_stage_as_a_match_of_the_piped_value() {
    let source = "let main() {\n  let a = read(path) |> match ($) {\n    .Some(v) => { v }\n    .None => { 0 }\n  } |> double($);\n}";
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let a = bound(&output, "a");
    let ExpressionKind::Binary {
        operator: BinaryOperator::Pipeline,
        left,
        ..
    } = &a.kind
    else {
        panic!("expected the match piped on, got {a:?}");
    };
    let ExpressionKind::Match { scrutinee, arms } = &left.kind else {
        panic!("expected a match, got {left:?}");
    };
    assert!(
        text(source, left.span).starts_with("read(path) |> match ($) {"),
        "the match spans the stage from the piped value {:?}",
        text(source, left.span)
    );
    assert!(text(source, left.span).ends_with('}'), "{left:?}");
    assert_eq!(text(source, scrutinee.span), "read(path)");
    assert_eq!(text(source, arms[0].span), ".Some(v) => { v }");
}

#[test]
fn rejects_a_placeholder_in_a_match_stage_that_is_not_its_subject() {
    let source = "let main() {\n  let a = x |> match (f($)) {\n    .Some(v) => { v }\n  };\n  let b = x |> match ($) {\n    .Some(v) => { add(v, $) }\n  };\n  let c = x |> match (mut $) {\n    .Some(v) => { v }\n  };\n  let d = match ($) {\n    .Some(v) => { v }\n  };\n  let e = x |> match ($) {\n    .Some(v) => { v |> add($, 1) }\n  };\n}";
    let output = parse_code(source);
    let codes: Vec<_> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0032"; 4], "{:?}", output.diagnostics);
    let starts: Vec<_> = output
        .diagnostics
        .iter()
        .map(|d| d.primary.start_byte as usize)
        .collect();
    assert_eq!(source[starts[0]..].chars().next(), Some('$'), "{starts:?}");
    assert!(source[starts[1]..].starts_with("$) }"), "{starts:?}");
    assert!(source[starts[2]..].starts_with("mut $"), "{starts:?}");
    assert!(
        source[starts[3]..].starts_with("$) {\n    .Some(v) => { v }\n  };\n  let e"),
        "{starts:?}"
    );
}

/// A statement's `else if` is an `else` block that holds only the next
/// `if` (06 §15.10): the tree matches the braced form but for its ranges.
#[test]
fn accepts_else_if_as_the_braced_else_block() {
    let written = parse_code(
        "let f(n: i32): i32 { if (n < 0) { return 1; } else if (n == 0) { return 2; } else { return 3; } }",
    );
    let braced = parse_code(
        "let f(n: i32): i32 { if (n < 0) { return 1; } else { if (n == 0) { return 2; } else { return 3; } } }",
    );
    assert!(written.diagnostics.is_empty(), "{:?}", written.diagnostics);
    assert_eq!(
        super::braces::without_spans(&written),
        super::braces::without_spans(&braced),
        "`else if` and `else {{ if … }}` differ"
    );
}

/// A value's `else if` is an `else` block whose value is the next `if`.
#[test]
fn accepts_else_if_as_a_value() {
    let output = parse_code(
        "let f(n: i32): i32 { return if (n < 0) { 1 } else if (n == 0) { 2 } else { 3 }; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let Statement::Return {
        value: Some(value), ..
    } = &function.body.as_ref().unwrap().statements[0]
    else {
        panic!("expected a `return`");
    };
    let ExpressionKind::If { else_block, .. } = &value.kind else {
        panic!("expected an `if` value");
    };
    assert!(else_block.statements.is_empty(), "{else_block:?}");
    assert!(
        matches!(
            else_block.tail.as_deref().map(|tail| &tail.kind),
            Some(ExpressionKind::If { .. })
        ),
        "{else_block:?}"
    );
}

/// The inner `if` and its `else` block start at the inner `if` keyword
/// and end with the chain.
#[test]
fn accepts_else_if_with_the_written_range() {
    let text =
        "let f(n: i32): i32 { if (n < 0) { return 1; } else if (n == 0) { return 2; } return 3; }";
    let output = parse_code(text);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let Statement::If {
        else_block: Some(else_block),
        ..
    } = &function.body.as_ref().unwrap().statements[0]
    else {
        panic!("expected an `if` with an `else`");
    };
    let start = text.find("if (n == 0)").unwrap() as u32;
    let end = (text.find("return 2; }").unwrap() + "return 2; }".len()) as u32;
    assert_eq!((else_block.span.start, else_block.span.end), (start, end));
    let Statement::If { span, .. } = &else_block.statements[0] else {
        panic!("expected the inner `if`");
    };
    assert_eq!((span.start, span.end), (start, end));
}

/// A block's last `if` chain whose branches end in a value is the block's
/// value; one whose branches end in statements stays a statement (06
/// §15.10).
#[test]
fn accepts_an_if_value_as_the_value_of_a_block() {
    let found = crate::driver::test_helpers::check_source(
        "",
        "let pick(o: Option<i32>, big: bool): i32 {\
           return match (o) {\
             | .Some(n) => { if (big) { n * 10 } else if (n > 0) { n } else { 0 } }\
             | .None    => { -1 }\
           };\
         }\
         let main(): i32 {\
           let mut n = 0;\
           if (n == 0) { n = 1; } else { n = 2; }\
           return pick(Option.Some { value: 4 }, true) + n;\
         }",
    );
    assert!(found.is_empty(), "{found:?}");
}
