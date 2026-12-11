use super::*;

#[test]
fn accepts_ref_binding_in_main() {
    // Exact ownership source
    let output = parse_code(
        "let main() {\
             let mut value: i32 = 1;\
             let first: View<i32> = value;\
             let second: View<i32> = value;\
             let copied = first;\
             value = 2;\
             let unused = copied;\
             let alsoUnused = second;\
         }",
    );
    eprintln!("Diagnostics: {:?}", output.diagnostics);
    assert!(
        output.diagnostics.is_empty(),
        "exact: {:?}",
        output.diagnostics
    );
}
#[test]
fn accepts_parsing_attributes_and_aliased_imports() {
    let output = parse_code(
        r#"@inline
export let increment(value: i32): i32 { return value + 1; }
import utils:math(add as sum);"#,
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(output.module.declarations.len(), 2);
    assert_eq!(output.module.declarations[0].attributes[0].name, "inline");
    assert!(output.module.declarations[0].exported);
    let DeclarationKind::Import(import) = &output.module.declarations[1].kind else {
        panic!("expected an import declaration");
    };
    assert_eq!(import.module, vec!["utils", "math"]);
    assert_eq!(import.items[0].alias.as_deref(), Some("sum"));
}

// `move` is a flag on the lambda, and the parser never
// fills in captures.
#[test]
fn accepts_parsing_move_before_a_lambda_as_a_flag() {
    let source = SourceFile::new(
        "test.sr",
        "let f(): i32 { let g = move () => { 1 }; let h = () => { 2 }; return 0; }",
    )
    .unwrap();
    let output = parse(&source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    let flags: Vec<bool> = function
        .body
        .as_ref()
        .unwrap()
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Binding(binding) => match &binding.value.kind {
                ExpressionKind::Lambda { is_move, .. } => Some(*is_move),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(flags, [true, false]);
}

// Lambdas with parameters parse.
#[test]
fn accepts_parsing_a_lambda_with_parameters() {
    let output = parse_code("let f(): i32 { let g = (x: i32, y) => { x }; return 0; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

// `schema` is reserved as a parameter name.
#[test]
fn rejects_schema_as_a_parameter_name() {
    let output = parse_code("let f(schema: i32): i32 { return 0; };");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.rule == "syntax.reserved_word"),
        "{:?}",
        output.diagnostics
    );
}

// Prefix `try` is a unary operator, binding like `!`.
#[test]
fn accepts_prefix_try() {
    let output = parse_code("let main() { let x = try g() + 1; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(main) = &output.module.declarations[0].kind else {
        panic!("expected main function");
    };
    let Statement::Binding(binding) = &main.body.as_ref().unwrap().statements[0] else {
        panic!("expected a binding");
    };
    let ExpressionKind::Binary { left, .. } = &binding.value.kind else {
        panic!("expected `(try g()) + 1`: {:?}", binding.value);
    };
    assert!(
        matches!(
            left.kind,
            ExpressionKind::Unary {
                operator: UnaryOperator::Try,
                ..
            }
        ),
        "{left:?}"
    );
}

// `from` names a method after `let` in a trait or impl
// and after `.`, as in `trait From<T>` and `i32.from(x)`; a `from` clause
// still parses.
#[test]
fn accepts_from_as_a_method_name() {
    let schema = parse_schema(
        "trait From<T> = { let from(move value: T): Self; }\
         impl Meters = { when From<i32> { let from(value: i32): Self; } }",
    );
    assert!(schema.diagnostics.is_empty(), "{:?}", schema.diagnostics);
    let DeclarationKind::Trait(declaration) = &schema.module.declarations[0].kind else {
        panic!("expected a trait: {:?}", schema.module.declarations[0]);
    };
    assert_eq!(declaration.methods[0].name, "from");

    let code = parse_code("let main() { let n = i64.from(x); }");
    assert!(code.diagnostics.is_empty(), "{:?}", code.diagnostics);
    let DeclarationKind::Function(main) = &code.module.declarations[0].kind else {
        panic!("expected main function");
    };
    let Statement::Binding(binding) = &main.body.as_ref().unwrap().statements[0] else {
        panic!("expected a binding");
    };
    let ExpressionKind::Call { callee, .. } = &binding.value.kind else {
        panic!("expected a call: {:?}", binding.value);
    };
    assert!(
        matches!(&callee.kind, ExpressionKind::Field { name, .. } if name == "from"),
        "{callee:?}"
    );
}

// `let _ = expr;` is a discarded expression statement.
#[test]
fn accepts_let_underscore_as_a_discard() {
    let output = parse_code("let main() { let _ = g(); g(); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Function(main) = &output.module.declarations[0].kind else {
        panic!("expected main function");
    };
    let discarded: Vec<bool> = main
        .body
        .as_ref()
        .unwrap()
        .statements
        .iter()
        .map(|statement| match statement {
            Statement::Expression { discarded, .. } => *discarded,
            other => panic!("expected expression statements: {other:?}"),
        })
        .collect();
    assert_eq!(discarded, [true, false]);
}

#[test]
fn rejects_underscore_as_a_placeholder() {
    let output = parse_code("let main() { let later = run(_); }");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001"], "{:?}", output.diagnostics);
    assert!(
        output.diagnostics[0].message.contains('$'),
        "{:?}",
        output.diagnostics
    );
}

// `x |> f(a, $)` means `f(a, x)` (03 §09.04).
#[test]
fn accepts_a_placeholder_in_a_pipeline_stage() {
    let output = parse_code("let main() { let value = 1 |> combine(2, $, 3); }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn rejects_two_placeholders_in_one_pipeline_stage() {
    let output = parse_code("let main() { let value = 1 |> combine($, 2, $); }");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0011"], "{:?}", output.diagnostics);
}

// Generic impl blocks and generic methods.
#[test]
fn accepts_generic_impl_blocks_and_generic_methods() {
    let output = parse_schema(
        "impl<T: Show> Pair<T> = { when Show { let show(this): str; } }\
         impl<T> Pair<T> = { let pick<U>(this, other: U): U; }\
         impl<T> T = { when Loud; }\
         impl Pair<i32> = {}",
    );
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let impls: Vec<&ImplDeclaration> = output
        .module
        .declarations
        .iter()
        .filter_map(|declaration| match &declaration.kind {
            DeclarationKind::Impl(implementation) => Some(implementation),
            _ => None,
        })
        .collect();
    let counts: Vec<usize> = impls
        .iter()
        .map(|implementation| implementation.type_parameters.len())
        .collect();
    // Each `when` section follows its block with the block's parameters.
    assert_eq!(counts, [1, 1, 1, 1, 1, 0], "{impls:?}");
    assert_eq!(impls[0].type_parameters[0].bounds.len(), 1, "{impls:?}");
    assert_eq!(impls[2].methods[0].type_parameters.len(), 1, "{impls:?}");
}

#[test]
fn rejects_generic_arguments_later_steps_build() {
    for (source, code) in [
        // A turbofish names types, and associated-type arguments come last.
        ("let main() { let n = size::<Item = i32>(); }", "P0001"),
        ("let f<S: Seq<Item = f32, i32>>(s: S) { }", "P0001"),
        // A constant argument is a plain decimal literal.
        ("let take(x: Array<i32, 4u8>) { }", "P0001"),
        // A `where` clause needs a predicate.
        ("let f<T>(a: T): T where { return a; }", "P0001"),
        // A turbofish needs `<`.
        ("let main() { let n = size::(); }", "P0001"),
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, [code], "{source}: {:?}", output.diagnostics);
    }
}

// A trait method may be generic.
#[test]
fn accepts_a_generic_trait_method() {
    let output = parse_schema("trait Mapper = { let map<U>(this, move value: U): U; }");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn rejects_misplaced_table_syntax() {
    let output = parse_code("table Rows { a: i32; }");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "P0003" && d.message.contains("table")),
        "table in .sr: {:?}",
        output.diagnostics
    );
    for (source, message) in [
        ("type P = { @flatten a: Vec2; }", "`@flatten`"),
        ("type U = | A { @flatten a: Vec2 }", "`@flatten`"),
        ("table P { @packed a: i32; }", "`@packed`"),
        ("table P { @flatten(x) a: Vec2; }", "`@flatten`"),
        ("@handles type P = { a: i32; }", "`@handles`"),
        ("@handles(x) table P { a: i32; }", "`@handles`"),
        ("table P<T> { a: T; };", "expected `{`"),
        ("table P = { a: i32; };", "expected `{`"),
    ] {
        let output = parse_schema(source);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "P0001" && d.message.contains(message)),
            "{source}: {:?}",
            output.diagnostics
        );
    }
}

// `nominal` is reserved for the nominal types extension
// (08), so adding it after 1.0 breaks no program.
#[test]
fn rejects_nominal_as_an_identifier() {
    let reserved = |diagnostics: &[crate::diagnostic::Diagnostic]| {
        diagnostics.iter().any(|d| {
            d.code == "P0013" && d.rule == "syntax.reserved_word" && d.message.contains("`nominal`")
        })
    };
    let binding = parse_code("let main(): i32 { let nominal = 1; return nominal; }");
    assert!(reserved(&binding.diagnostics), "{:?}", binding.diagnostics);
    let declared = parse_schema("type nominal = { x: i32; };");
    assert!(
        reserved(&declared.diagnostics),
        "{:?}",
        declared.diagnostics
    );
}

#[test]
fn accepts_a_missing_semicolon_at_a_line_end_as_the_statement_end() {
    // `Result` lacks its `;`: the `let` on the next line still parses.
    let output = parse_code("let main(): i32 {\n    Result\n\n    let a = 1;\n    return a;\n}");
    assert!(
        output.diagnostics.len() == 1 && output.diagnostics[0].code == "P0001",
        "one missing `;` {:?}",
        output.diagnostics
    );
    assert!(
        body_statements(&output) == 3,
        "`Result`, the `let` and the `return` {:?}",
        output.module
    );
}
