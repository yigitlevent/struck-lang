use super::*;

/// The tree's debug text without its byte offsets (spans and
/// `attribute_start`): deleting a `;` moves what follows it, and nothing
/// else may differ.
pub(super) fn without_spans(output: &ParseOutput) -> String {
    let text = format!("{:?}", output.module);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    loop {
        let span = rest.find("Span { start: ");
        let attribute = rest.find("attribute_start: ");
        let at = match (span, attribute) {
            (Some(s), Some(a)) => s.min(a),
            (Some(s), None) => s,
            (None, Some(a)) => a,
            (None, None) => break,
        };
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let end = if span == Some(at) {
            after.find('}').expect("a span's closing brace") + 1
        } else {
            let digits = &after["attribute_start: ".len()..];
            "attribute_start: ".len()
                + digits
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(digits.len())
        };
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Parses `with`, where each `;` after a `}` is one 06 §15.03
/// forbids: each gets one P0024 on the `;`, its repair deletes
/// it, and the repaired text parses cleanly to the tree `with` parsed to.
fn rejects_each_semicolon(schema: bool, with: &str, count: usize) {
    let parse_one = |text: &str| {
        if schema {
            parse_schema(text)
        } else {
            parse_code(text)
        }
    };
    let rejected = parse_one(with);
    let codes: Vec<_> = rejected
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert!(
        codes.len() == count && codes.iter().all(|code| *code == "P0024"),
        "one P0024 for each `;` {:?}",
        rejected.diagnostics
    );
    let mut repaired = with.to_owned();
    for diagnostic in rejected.diagnostics.iter().rev() {
        let range = &diagnostic.primary;
        let (start, end) = (range.start_byte as usize, range.end_byte as usize);
        assert!(&with[start..end] == ";", "the range is the `;` {range:?}");
        let edits = &diagnostic.repairs[0].edits;
        assert!(
            edits.len() == 1 && edits[0].range == *range && edits[0].replacement.is_empty(),
            "the repair deletes the `;` {edits:?}"
        );
        repaired.replace_range(start..end, "");
    }
    let clean = parse_one(&repaired);
    assert!(
        clean.diagnostics.is_empty(),
        "the repaired text parses {:?}",
        clean.diagnostics
    );
    assert!(
        without_spans(&rejected) == without_spans(&clean),
        "parsing goes on as if the `;` were not there {repaired:?}"
    );
}

#[test]
fn rejects_a_semicolon_after_a_function_block() {
    rejects_each_semicolon(
        false,
        "let one(): i32 { return 1; };\nlet two(): i32 { return 2; };",
        2,
    );
}

#[test]
fn rejects_a_semicolon_after_a_nested_function_block() {
    rejects_each_semicolon(
        false,
        "let main(): i32 {\n    let one(): i32 { return 1; };\n    return one();\n}",
        1,
    );
}

#[test]
fn rejects_a_semicolon_after_a_record_type() {
    rejects_each_semicolon(
        true,
        "type Point = { x: f64; y: f64; };\ntype Size = { w: f64; };",
        2,
    );
}

#[test]
fn rejects_a_semicolon_after_a_table() {
    rejects_each_semicolon(
        true,
        "@handles\ntable Body { name: String; mass: f64; };\ntype Point = { x: f64; }",
        1,
    );
}

#[test]
fn rejects_a_semicolon_after_a_union_ending_in_a_record_variant() {
    rejects_each_semicolon(
        true,
        "type Event =\n    | Idle\n    | Arrived { tick: u32; name: String; };\ntype Point = { x: f64; }",
        1,
    );
}

#[test]
fn rejects_a_semicolon_after_an_impl() {
    rejects_each_semicolon(
        false,
        "impl Point = {\n    let norm(this): f64 { return 1.0; };\n};\nlet main(): i32 { return 0; }",
        2,
    );
}

#[test]
fn rejects_a_semicolon_after_a_trait() {
    rejects_each_semicolon(
        true,
        "trait Shape = {\n    let area(this): f64;\n};\ntype Point = { x: f64; }",
        1,
    );
}

#[test]
fn rejects_a_semicolon_after_an_extern_block() {
    rejects_each_semicolon(
        false,
        "extern \"C\" {\n    export let mut g: i32;\n};\nlet main(): i32 { return 0; }",
        1,
    );
}

#[test]
fn rejects_a_semicolon_after_a_match_arm() {
    // The `;` after the match ends the `return` statement, and stays.
    rejects_each_semicolon(
        false,
        "let f(x: bool): i32 {\n    return match (x) {\n        true => { 1 };\n        false => { 2 };\n    };\n}",
        2,
    );
}

#[test]
fn accepts_a_semicolon_after_a_record_literal_statement() {
    let output = parse_code(
        "let main(): i32 {\n    let p = Point { x: 1; };\n    let f = () => { return 1; };\n    return f();\n}",
    );
    assert!(
        output.diagnostics.is_empty(),
        "a statement ends at its `;` {:?}",
        output.diagnostics
    );
}

#[test]
fn accepts_a_union_ending_in_a_unit_variant_with_its_semicolon() {
    let output = parse_schema("type Event =\n    | Arrived { tick: u32; }\n    | Idle;");
    assert!(
        output.diagnostics.is_empty(),
        "a union that ends at a name keeps its `;` {:?}",
        output.diagnostics
    );
}

#[test]
fn rejects_a_let_statement_without_its_semicolon() {
    let output =
        parse_code("let main(): i32 {\n    let p = Point { x: 1 } let q = 2;\n    return q;\n}");
    assert!(
        output.diagnostics.iter().any(|d| d.code == "P0001"),
        "a statement still needs its `;` {:?}",
        output.diagnostics
    );
}
