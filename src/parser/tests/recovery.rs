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

// 06 §15.03 rule 6: a function gives its result only with `return`, so a
// value left bare before the body's `}` is P0033 at the value, with a
// proven repair that writes the `return`.
#[test]
fn rejects_a_bare_result_value_with_a_return_repair() {
    let text = "let area(w: i32, h: i32): i32 { w * h }";
    let source = SourceFile::new("test.sr", text).unwrap();
    let output = parse(&source);
    let found: Vec<_> = output
        .diagnostics
        .iter()
        .map(|d| {
            (
                d.code.as_str(),
                &text[d.primary.start_byte as usize..d.primary.end_byte as usize],
            )
        })
        .collect();
    assert_eq!(found, [("P0033", "w * h")], "{:?}", output.diagnostics);
    let repair = &output.diagnostics[0].repairs[0];
    assert!(
        repair.certainty == crate::diagnostic::RepairCertainty::Proven
            && repair.edits.len() == 1
            && repair.edits[0].replacement == "return w * h;",
        "{repair:?}"
    );
    let edit = &repair.edits[0];
    let fixed = format!(
        "{}{}{}",
        &text[..edit.range.start_byte as usize],
        edit.replacement,
        &text[edit.range.end_byte as usize..]
    );
    let fixed = SourceFile::new("test.sr", fixed).unwrap();
    assert!(parse(&fixed).diagnostics.is_empty(), "the repair parses");
    // A body with no result has nothing to return: the `;` is missing.
    let unit = SourceFile::new("test.sr", "let f() { g() } let g() { }").unwrap();
    let codes: Vec<_> = parse(&unit)
        .diagnostics
        .iter()
        .map(|d| d.code.clone())
        .collect();
    assert_eq!(codes, ["P0001"], "{codes:?}");
}
