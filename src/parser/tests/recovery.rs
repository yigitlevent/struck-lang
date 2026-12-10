use super::*;

#[test]
fn accepts_recovering_to_later_declarations_after_invalid_expression() {
    let output = parse_code("let bad = ; let good = 2; let also_bad = ; let last = 3;");
    assert_eq!(output.diagnostics.len(), 2, "{:?}", output.diagnostics);
    assert_eq!(output.module.declarations.len(), 2);
    assert!(matches!(
        &output.module.declarations[0].kind,
        DeclarationKind::Binding(binding) if binding.name == "good"
    ));
    assert!(matches!(
        &output.module.declarations[1].kind,
        DeclarationKind::Binding(binding) if binding.name == "last"
    ));
}
#[test]
fn accepts_recovering_at_statement_boundaries_without_losing_later_statements() {
    let output = parse_code(
        "let run() {\
            let broken = ;\
            let good = 1;\
            let also_broken = ;\
            let last = 2;\
         }",
    );
    assert_eq!(output.diagnostics.len(), 2, "{:?}", output.diagnostics);
    let DeclarationKind::Function(function) = &output.module.declarations[0].kind else {
        panic!("expected a function");
    };
    assert_eq!(function.body.as_ref().unwrap().statements.len(), 2);
    assert!(matches!(
        &function.body.as_ref().unwrap().statements[0],
        Statement::Binding(binding) if binding.name == "good"
    ));
    assert!(matches!(
        &function.body.as_ref().unwrap().statements[1],
        Statement::Binding(binding) if binding.name == "last"
    ));
}
#[test]
fn rejects_unexpected_token_with_exact_source_span() {
    let source = SourceFile::new("test.sr", "let value = ;").unwrap();
    let output = parse(&source);
    let diagnostic = output
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "P0001")
        .unwrap();
    assert_eq!(diagnostic.primary.start_byte, 12);
    assert_eq!(diagnostic.primary.end_byte, 13);
}
#[test]
fn rejects_chained_relational_comparisons() {
    let output = parse_code("let check() { let value = a < b < c; }");
    assert!(output
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message == "relational comparisons cannot be chained"));
}
#[test]
fn accepts_parsing_pub_fields_in_srd_files() {
    let source = SourceFile::new("test.srd", "type Bin = { x: i32; pub value: i32; }").unwrap();
    let output = parse(&source);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let DeclarationKind::Type(declaration) = &output.module.declarations[0].kind else {
        panic!("expected a type declaration");
    };
    let TypeDefinition::Record(fields) = &declaration.definition else {
        panic!("expected a record");
    };
    let visibility: Vec<_> = fields.iter().map(|f| (f.name.as_str(), f.is_pub)).collect();
    assert_eq!(visibility, [("x", false), ("value", true)]);
}

#[test]
fn accepts_recovery_stopping_at_a_statement_on_the_next_line() {
    // The broken `let` ends at the line's end, not at the next `;`.
    let output =
        parse_code("let main(): i32 {\n    let x = (1 +\n    let a = 1;\n    return a;\n}");
    assert!(
        !output.diagnostics.is_empty(),
        "the broken `let` {:?}",
        output.diagnostics
    );
    assert!(
        body_statements(&output) == 2,
        "the `let a` and the `return` survive {:?}",
        output.module
    );
}
