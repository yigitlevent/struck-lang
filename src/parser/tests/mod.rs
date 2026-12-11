use super::*;

mod basics;
mod braces;
mod declarations;
mod effects;
mod expressions;
mod modes;
mod nesting;
mod parser_forms;
mod pattern;
mod recovery;
mod testing;
mod traits;
mod variants_and_patterns;

/// Parses a schema module and a code module, as one output.
fn parse_files(types: &str, code: &str) -> ParseOutput {
    let mut out = parse_schema(types);
    let mut result = parse_code(code);
    out.module
        .declarations
        .append(&mut result.module.declarations);
    out.diagnostics.append(&mut result.diagnostics);
    out
}

fn first_match(module: &Module) -> (&Expression, &Vec<MatchArm>) {
    let DeclarationKind::Function(function) = &module.declarations[0].kind else {
        panic!("expected a function");
    };
    for statement in &function.body.as_ref().unwrap().statements {
        if let Statement::Return {
            value: Some(value), ..
        } = statement
        {
            if let ExpressionKind::Match { scrutinee, arms } = &value.kind {
                return (scrutinee, arms);
            }
        }
    }
    panic!("no match expression");
}

fn parse_code(text: &str) -> ParseOutput {
    parse(&SourceFile::new("test.sr", text).unwrap())
}

fn arm_patterns(text: &str) -> (Vec<Pattern>, Vec<Diagnostic>) {
    let output = parse_code(text);
    let patterns = first_match(&output.module)
        .1
        .iter()
        .map(|arm| arm.pattern.clone())
        .collect();
    (patterns, output.diagnostics)
}

fn parse_schema(text: &str) -> ParseOutput {
    parse(&SourceFile::new("test.srd", text).unwrap())
}

/// The statements of the first function's body.
fn body_statements(output: &ParseOutput) -> usize {
    output
        .module
        .declarations
        .iter()
        .find_map(|declaration| match &declaration.kind {
            DeclarationKind::Function(function) => function.body.as_ref(),
            _ => None,
        })
        .map_or(0, |body| body.statements.len())
}
