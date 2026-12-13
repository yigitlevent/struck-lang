use super::*;

#[test]
fn accepts_expression_precedence_and_associativity_are_preserved() {
    let output = parse_code("let value = 1 + 2 * 3 - 4;");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    let ExpressionKind::Binary {
        operator: BinaryOperator::Subtract,
        left,
        ..
    } = &binding.value.kind
    else {
        panic!("expected subtraction at the root");
    };
    let ExpressionKind::Binary {
        operator: BinaryOperator::Add,
        right,
        ..
    } = &left.kind
    else {
        panic!("expected addition on the left");
    };
    assert!(matches!(
        right.kind,
        ExpressionKind::Binary {
            operator: BinaryOperator::Multiply,
            ..
        }
    ));
}
#[test]
fn accepts_parsing_if_expressions_and_both_loop_forms() {
    let output = parse_code(
        "let choose(flag: bool): i32 {\
            return if (flag) { 1 } else { 2 };\
         }\
         let run() {\
            for (let item in items) { use(item); }\
            for (let mut i = 0; i < 10; i = i + 1) { use(i); }\
            while (ready) { tick(); }\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[1].kind else {
        panic!("expected a function");
    };
    let body = function.body.as_ref().unwrap();
    assert_eq!(body.statements.len(), 3);
    assert!(matches!(&body.statements[0], Statement::ForEach { .. }));
    assert!(matches!(body.statements[1], Statement::ForC(_)));
    assert!(matches!(&body.statements[2], Statement::While { .. }));
}
#[test]
fn accepts_parsing_phase_one_bindings_updates_calls_accesses_and_recursion() {
    let output = parse_files(
        "type Point = { x: i32; y: i32; }",
        "let rec count(n: i32): i32 {\
            if (n == 0) { return 0; } else { return count(n - 1); }\
         }\
         let main() {\
            let mut point: Point = Point { x: 1; y: 2; };\
            point.x = point.x + 1;\
            let updated = Point { x: 3; ...point; };\
            let doubled = updated.x + updated.x;\
            let indexed = items[0];\
            let called = calculate(doubled);\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(output.module.declarations.len(), 3);
    let DeclarationKind::Function(main) = &output.module.declarations[2].kind else {
        panic!("expected main function");
    };
    assert_eq!(main.body.as_ref().unwrap().statements.len(), 6);
    assert!(matches!(
        &main.body.as_ref().unwrap().statements[0],
        Statement::Binding(binding) if binding.mutable
    ));
    assert!(matches!(
        main.body.as_ref().unwrap().statements[1],
        Statement::Assignment { .. }
    ));
}
// Reserved keywords (this, Self, pub)
#[test]
fn accepts_parsing_this_as_parameter_and_expression_name() {
    let source = SourceFile::new(
        "test.srd",
        "impl Vec = { let push(mut this, value: i32) { this.len += value; } }",
    )
    .unwrap();
    let output = parse(&source);
    // May have diagnostics about compound assignments/ownership but should parse
    let impls: Vec<_> = output
        .module
        .declarations
        .iter()
        .filter(|d| matches!(d.kind, DeclarationKind::Impl(_)))
        .collect();
    assert_eq!(impls.len(), 1);
}
#[test]
fn accepts_parsing_this_as_expression_name() {
    let source =
        SourceFile::new("test.sr", "let foo(this: i32): i32 { return this + 1; }").unwrap();
    let output = parse(&source);
    assert!(
        output.diagnostics.is_empty(),
        "should accept this in expressions; got {:?}",
        output.diagnostics
    );
}
/// `Self` heads a path in an expression as a type name does: a name with
/// the keyword's span, and a record's type path (01 §05.04.01).
#[test]
fn accepts_self_as_the_head_of_an_expression_path() {
    let text = "let a = Self.from(0);\nlet b = Self.Circle { radius: 1.0 };\n\
                let c = Self { value: 0.0 };\nlet d = Self;";
    let output = parse_code(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let values: Vec<&Expression> = output
        .module
        .declarations
        .iter()
        .map(|declaration| match &declaration.kind {
            DeclarationKind::Binding(binding) => &binding.value,
            other => panic!("expected a binding, got {other:?}"),
        })
        .collect();
    let spelled = |expression: &Expression| {
        text[expression.span.start as usize..expression.span.end as usize].to_owned()
    };
    let ExpressionKind::Call { callee, .. } = &values[0].kind else {
        panic!("expected a call, got {:?}", values[0]);
    };
    let ExpressionKind::Field { value, name } = &callee.kind else {
        panic!("expected `Self.from`, got {callee:?}");
    };
    assert!(
        matches!(&value.kind, ExpressionKind::Name(head) if head == "Self")
            && spelled(value) == "Self"
            && name == "from",
        "{callee:?}"
    );
    for (expression, path) in [
        (values[1], vec!["Self", "Circle"]),
        (values[2], vec!["Self"]),
    ] {
        assert!(
            matches!(&expression.kind, ExpressionKind::Record { type_path: Some(written), .. } if *written == path),
            "{expression:?}"
        );
    }
    assert!(
        matches!(&values[3].kind, ExpressionKind::Name(head) if head == "Self")
            && spelled(values[3]) == "Self",
        "{:?}",
        values[3]
    );
}

// Lambda detection stops at the parameter list, so a
// parenthesized expression is never mistaken for one.
#[test]
fn accepts_telling_lambdas_from_parenthesized_expressions() {
    let output = parse_code(
        "let f(a: i32): i32 { let g = (mut x: T, y: A.B) => { 1 }; return ((a) + (a)) * (a); }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

// The visitor reaches every expression.
#[test]
fn accepts_the_visitor_reaches_a_call_in_every_position() {
    use crate::ast::{walk_expression, Visitor};
    struct Calls(Vec<String>);
    impl<'a> Visitor<'a> for Calls {
        fn visit_expression(&mut self, expression: &'a Expression) {
            if let ExpressionKind::Call { callee, .. } = &expression.kind {
                if let ExpressionKind::Name(name) = &callee.kind {
                    self.0.push(name.clone());
                }
            }
            walk_expression(self, expression);
        }
    }
    let output = parse_code(
        "let f() {\
             let a = c1();\
             a = c2();\
             a += c3();\
             c4();\
             unsafe { c5(); }\
             if (c6()) { c7(); } else { c8(); }\
             for (let x in c9()) { c10(); }\
             for (let mut i = c11(); c12(); v[c13()] = c14()) { c15(); }\
             while (c16()) { c17(); }\
             let g() { return c18(); }\
             let h = () => { c19() };\
             let r = R { x: c20(); ...c21(); };\
             let m = match (c22()) { A => { c23() } };\
             let t = c24(c25()).y[c26()] + -c27();\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let mut calls = Calls(Vec::new());
    for declaration in &output.module.declarations {
        if let DeclarationKind::Function(function) = &declaration.kind {
            calls.visit_function(function);
        }
    }
    calls
        .0
        .sort_by_key(|name| name[1..].parse::<u32>().unwrap());
    let expected = (1..=27).map(|n| format!("c{n}")).collect::<Vec<_>>();
    assert_eq!(calls.0, expected);
}

// Found by fuzzing SAI: deeply nested code overflowed the stack and killed
// the server. Past the nesting limit the parser reports P0010 and stops.
#[test]
fn rejects_nesting_deeper_than_the_limit() {
    // Reaching the limit takes the large stack SAI runs on, in a debug build.
    for (shape, source) in crate::test_support::deep_sources(10_000) {
        let output =
            crate::driver::on_large_stack(|| parse(&SourceFile::new("deep.sr", source).unwrap()));
        let too_deep = output
            .diagnostics
            .iter()
            .filter(|d| d.code == "P0010")
            .count();
        assert_eq!(
            too_deep,
            1,
            "{shape}: {:?}",
            &output.diagnostics[..output.diagnostics.len().min(3)]
        );
    }
}

#[test]
fn accepts_nesting_within_the_limit() {
    // A shape costs up to three levels per repetition (a lambda is an
    // expression, a block and a statement), so 80 stays within the limit.
    // Code near the limit needs the large stack SAI runs on, in a debug build.
    for (shape, source) in crate::test_support::deep_sources(80) {
        let output =
            crate::driver::on_large_stack(|| parse(&SourceFile::new("deep.sr", source).unwrap()));
        assert!(
            output.diagnostics.iter().all(|d| d.code != "P0010"),
            "{shape}: {:?}",
            output.diagnostics
        );
    }
}

#[test]
fn accepts_dollar_placeholders_as_call_arguments() {
    let output = parse_code("let main() { let later = combine($, 5, $); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(main) = &output.module.declarations[0].kind else {
        panic!("expected main function");
    };
    let Statement::Binding(binding) = &main.body.as_ref().unwrap().statements[0] else {
        panic!("expected a binding");
    };
    let ExpressionKind::Call { arguments, .. } = &binding.value.kind else {
        panic!("expected a call: {:?}", binding.value);
    };
    let placeholders: Vec<bool> = arguments
        .iter()
        .map(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
        .collect();
    assert_eq!(placeholders, [true, false, true], "{arguments:?}");
}

#[test]
fn rejects_a_placeholder_outside_call_arguments() {
    let output = parse_code("let main() { let value = $; }");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P0001"),
        "{:?}",
        output.diagnostics
    );
}

#[test]
fn accepts_turbofish_in_expressions() {
    let output = parse_code(
        "let main() { let size = sizeOf::<Pair<i32, u8>>(); let other = Vec.empty::<i32>; }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(main) = &output.module.declarations[0].kind else {
        panic!("expected main: {:?}", output.module.declarations);
    };
    let statements = &main.body.as_ref().unwrap().statements;
    let Statement::Binding(size) = &statements[0] else {
        panic!("expected a binding: {statements:?}");
    };
    let ExpressionKind::Call { callee, .. } = &size.value.kind else {
        panic!("expected a call: {:?}", size.value);
    };
    let ExpressionKind::Turbofish { value, arguments } = &callee.kind else {
        panic!("expected a turbofish: {callee:?}");
    };
    assert!(
        matches!(&value.kind, ExpressionKind::Name(name) if name == "sizeOf"),
        "{value:?}"
    );
    assert_eq!(arguments[0].path, ["Pair"], "{arguments:?}");
    let Statement::Binding(other) = &statements[1] else {
        panic!("expected a binding: {statements:?}");
    };
    let ExpressionKind::Turbofish { value, .. } = &other.value.kind else {
        panic!("expected a turbofish: {:?}", other.value);
    };
    assert!(
        matches!(&value.kind, ExpressionKind::Field { .. }),
        "{value:?}"
    );
}

#[test]
fn accepts_parallel_for_over_a_range() {
    let output = parse_code(
        "let run(n: usize) {\
            parallel for (let i in 0..n) { use(i); }\
            for (let i in 0..n) { use(i); }\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let body = function.body.as_ref().unwrap();
    assert!(
        matches!(&body.statements[0], Statement::ForEach { parallel: true, span, .. } if span.start == 19),
        "the loop's span starts at `parallel`: {:?}",
        body.statements[0]
    );
    assert!(matches!(
        &body.statements[1],
        Statement::ForEach {
            parallel: false,
            ..
        }
    ));
}

#[test]
fn rejects_parallel_before_a_three_part_for() {
    let output =
        parse_code("let run() { parallel for (let mut i = 0; i < 10; i = i + 1) { use(i); } }");
    let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["P0023"], "{:?}", output.diagnostics);
    assert_eq!(output.diagnostics[0].primary.start_byte, 12);
}

#[test]
fn rejects_parallel_before_a_statement_that_is_not_for() {
    for source in [
        "let run() { parallel while (ready) { tick(); } }",
        "let run() { parallel tick(); }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["P0023"], "{source}: {:?}", output.diagnostics);
    }
}

/// The tree of an interpolated literal's chain. A borrow, a field and a
/// name are followed by `@` and the source their span covers; a call and a
/// text piece must cover the whole literal, `whole`.
fn shape(expression: &Expression, text: &str, whole: Span) -> String {
    let at = &text[expression.span.start as usize..expression.span.end as usize];
    let inner = match &expression.kind {
        ExpressionKind::Call { callee, arguments } => {
            let ExpressionKind::Field { name, .. } = &callee.kind else {
                panic!("expected `String.<name>` as the callee, got {callee:?}");
            };
            assert!(
                expression.span == whole,
                "a call covers the literal, got {at}"
            );
            let arguments: Vec<String> = arguments
                .iter()
                .map(|argument| shape(argument, text, whole))
                .collect();
            return format!("{name}({})", arguments.join(", "));
        }
        ExpressionKind::Literal(Literal::String(value)) => {
            assert!(
                expression.span == whole,
                "a text covers the literal, got {at}"
            );
            return format!("{value:?}");
        }
        ExpressionKind::Unary {
            operator: UnaryOperator::BorrowShared,
            operand,
        } => format!("&{}", shape(operand, text, whole)),
        ExpressionKind::Field { value, name } => format!("{}.{name}", shape(value, text, whole)),
        ExpressionKind::Name(name) => name.clone(),
        other => panic!("unexpected node {other:?}"),
    };
    format!("{inner}@{at}")
}

/// The chain a binding's literal parses to, checked against `want`.
fn assert_chain(text: &str, want: &str) {
    let output = parse_code(text);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    let start = text.find('"').expect("a literal") as u32;
    let end = text.rfind('"').expect("a literal") as u32 + 1;
    let got = shape(&binding.value, text, Span { start, end });
    assert!(got == want, "got {got}");
}

// A literal with parts is the chain of `String.new`, `String.with` and
// `String.withText` calls (06 §15.09). A call has the range
// of the whole literal, a borrow the part with its braces, and the names
// and fields the text inside them.
#[test]
fn accepts_an_interpolated_string_as_a_chain_of_calls() {
    assert_chain(
        r#"let s = "{abc} is {row.name}!";"#,
        r#"withText(with(withText(with(new(), &abc@abc@{abc}), " is "), &row@row.name@row.name@{row.name}), "!")"#,
    );
}

// Empty text pieces add no `withText`.
#[test]
fn accepts_adjacent_parts_without_text_between() {
    assert_chain(
        r#"let s = "{a}{b}";"#,
        "with(with(new(), &a@a@{a}), &b@b@{b})",
    );
}

// A test's name, an `extern` ABI, an attribute's argument, a match pattern
// and a literal variant take only a plain string literal (06 "Explicit
// conversions"): a literal with parts there is P0026 at the literal.
#[test]
fn rejects_parts_where_only_a_plain_literal_is_allowed() {
    for (text, literal) in [
        ("test \"a{x}\" {\n}", "\"a{x}\""),
        ("extern \"C{x}\" { import let f(): i32; }", "\"C{x}\""),
        ("@link_name(\"{x}\")\nlet f(): unit {\n}", "\"{x}\""),
        (
            "let f(s: str): i32 { return match (s) { \"{x}\" => { 1 } \"b\" => { 0 } }; }",
            "\"{x}\"",
        ),
    ] {
        let output = parse_code(text);
        let codes: Vec<&str> = output
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert!(codes == ["P0026"], "one P0026 for {text:?}, got {codes:?}");
        let range = &output.diagnostics[0].primary;
        let start = text.find(literal).expect("the literal");
        assert!(
            range.start_byte as usize == start && range.end_byte as usize == start + literal.len(),
            "the range is the literal in {text:?}, got {range:?}"
        );
    }
    let output = parse_schema("type Word = | \"{x}\" | \"b\";");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert!(codes == ["P0026"], "a literal variant, got {codes:?}");
}

/// The value bound by the first declaration, a `let`.
fn bound_value(source: &str) -> Expression {
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    binding.value.clone()
}

// `|>` binds tighter than `? :` (06 §15.11).
#[test]
fn accepts_a_pipeline_in_the_else_branch_of_a_conditional() {
    let value = bound_value("let v = c ? a : b |> f;");
    let ExpressionKind::Conditional { else_value, .. } = &value.kind else {
        panic!("expected a conditional at the root: {value:?}");
    };
    assert!(
        matches!(
            else_value.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                ..
            }
        ),
        "the pipeline is the else branch: {value:?}"
    );
}

#[test]
fn accepts_a_pipeline_as_the_condition() {
    let value = bound_value("let v = x |> f ? a : b;");
    let ExpressionKind::Conditional { condition, .. } = &value.kind else {
        panic!("expected a conditional at the root: {value:?}");
    };
    assert!(
        matches!(
            condition.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                ..
            }
        ),
        "the pipeline is the condition: {value:?}"
    );
}

#[test]
fn accepts_a_pipeline_in_the_then_branch_of_a_conditional() {
    let value = bound_value("let v = c ? a |> f : b;");
    let ExpressionKind::Conditional { then_value, .. } = &value.kind else {
        panic!("expected a conditional at the root: {value:?}");
    };
    assert!(
        matches!(
            then_value.kind,
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                ..
            }
        ),
        "{value:?}"
    );
}

// The FP draft's case: the pipeline is the else branch, so each branch is
// a `Result`.
#[test]
fn accepts_a_conditional_with_a_piped_else_branch() {
    let diagnostics = crate::driver::test_helpers::check_source(
        "",
        "let over(a: i64, b: i64): Option<i64> { return b == 0 ? Option.None : Option.Some { value: a / b }; }\n\
         let divide(a: i64, b: i64): Result<i64, bool> {\n\
           return b < 0 ? Result.Err { error: true } : over(a, b) |> Option.okOr($, false);\n\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// `()` is the `unit` value, with or without white space inside (06 §15.16).
#[test]
fn accepts_a_unit_literal() {
    for (text, start, end) in [("let value = ();", 12, 14), ("let value = ( );", 12, 15)] {
        let output = parse_code(text);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
            panic!("expected a binding");
        };
        assert!(
            matches!(binding.value.kind, ExpressionKind::Literal(Literal::Unit)),
            "{:?}",
            binding.value.kind
        );
        assert_eq!(
            (binding.value.span.start, binding.value.span.end),
            (start, end)
        );
    }
}

#[test]
fn accepts_empty_argument_and_parameter_lists_as_before() {
    let output = parse_code("let f = () => { return g(); };");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    let ExpressionKind::Lambda { parameters, .. } = &binding.value.kind else {
        panic!("expected a lambda, got {:?}", binding.value.kind);
    };
    assert!(parameters.is_empty(), "{parameters:?}");
}

fn binding_value(output: &ParseOutput, index: usize) -> &Expression {
    let DeclarationKind::Binding(binding) = &output.module.declarations[index].kind else {
        panic!("expected a binding");
    };
    &binding.value
}

// 06 §15.16 `array_literal`: `[` where an expression starts builds an
// array; after an expression it stays indexing.
#[test]
fn accepts_array_literals_and_indexing_after_them() {
    let output = parse_code(
        "let a = [3, 1, 4];\nlet b = [[1, 2], [3, 4,]];\nlet c = [];\nlet d = [7, 8][0];",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let ExpressionKind::ArrayLiteral(elements) = &binding_value(&output, 0).kind else {
        panic!("expected an array literal {:?}", binding_value(&output, 0));
    };
    assert_eq!(elements.len(), 3, "{elements:?}");
    let ExpressionKind::ArrayLiteral(rows) = &binding_value(&output, 1).kind else {
        panic!("expected nested array literals");
    };
    assert!(
        rows.len() == 2
            && rows.iter().all(
                |row| matches!(&row.kind, ExpressionKind::ArrayLiteral(row) if row.len() == 2)
            ),
        "a trailing `,` is allowed {rows:?}"
    );
    assert!(
        matches!(&binding_value(&output, 2).kind, ExpressionKind::ArrayLiteral(e) if e.is_empty()),
        "an empty literal"
    );
    let ExpressionKind::Index { value, .. } = &binding_value(&output, 3).kind else {
        panic!("expected indexing into a literal");
    };
    assert!(
        matches!(value.kind, ExpressionKind::ArrayLiteral(_)),
        "{value:?}"
    );
}

#[test]
fn accepts_indexing_after_a_name_as_indexing() {
    let output = parse_code("let d = a[0];\nlet e = f()[1];");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    for index in 0..2 {
        assert!(
            matches!(
                binding_value(&output, index).kind,
                ExpressionKind::Index { .. }
            ),
            "{:?}",
            binding_value(&output, index)
        );
    }
}

/// The binding's value with every binary operator in parentheses, and
/// names and literals as written: `((a | b) == c)`.
fn nesting_of(source: &str) -> String {
    fn show(expression: &Expression, source: &str) -> String {
        match &expression.kind {
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => format!(
                "({} {operator:?} {})",
                show(left, source),
                show(right, source)
            ),
            _ => source[expression.span.start as usize..expression.span.end as usize].to_owned(),
        }
    }
    let output = parse_code(source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Binding(binding) = &output.module.declarations[0].kind else {
        panic!("expected a binding");
    };
    show(&binding.value, source)
}

#[test]
fn accepts_bit_operators_between_arithmetic_and_comparisons() {
    let nesting = nesting_of("let v = a | b ^ c & d << e + f;");
    assert_eq!(
        nesting, "(a BitOr (b BitXor (c BitAnd (d ShiftLeft (e Add f)))))",
        "decision order {nesting}"
    );
    let nesting = nesting_of("let v = x & 1 == 0;");
    assert_eq!(nesting, "((x BitAnd 1) Equal 0)", "{nesting}");
    let nesting = nesting_of("let v = a >> 2 >> 1 < b;");
    assert_eq!(
        nesting, "(((a ShiftRight 2) ShiftRight 1) Less b)",
        "{nesting}"
    );
}

#[test]
fn accepts_nested_generic_arguments_beside_shifts() {
    let output = parse_code(
        "let run() {\
            let v: Vec<Vec<i32>> = Vec.new();\
            let w: Vec<Vec<i32>>= Vec.new();\
            let x = id::<Vec<Vec<i32>>>(v) ;\
            x <<= 2;\
            x >>= 1;\
            x ^= 3;\
            x &= 4;\
            x |= 5;\
         }",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let operators: Vec<BinaryOperator> = function.body.as_ref().unwrap().statements[3..]
        .iter()
        .filter_map(|statement| match statement {
            Statement::CompoundAssignment { op, .. } => Some(*op),
            _ => None,
        })
        .collect();
    assert_eq!(
        operators,
        [
            BinaryOperator::ShiftLeft,
            BinaryOperator::ShiftRight,
            BinaryOperator::BitXor,
            BinaryOperator::BitAnd,
            BinaryOperator::BitOr
        ],
        "{operators:?}"
    );
}

#[test]
fn rejects_a_shift_written_with_a_space() {
    let output = parse_code("let v = a > > b;");
    assert!(!output.diagnostics.is_empty(), "a `> >` is no shift");
}
