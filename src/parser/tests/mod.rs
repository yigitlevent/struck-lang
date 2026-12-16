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

mod sweep {
    /// Every test of the parser and of `effect` has a counterpart in
    /// `compiler/tests/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_parser_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
        let mut rust: Vec<String> = std::fs::read_dir(root.join("src/parser/tests"))
            .unwrap()
            .map(|entry| read(entry.unwrap().path()))
            .collect();
        rust.push(read(root.join("src/effect/tests.rs")));
        let struck: Vec<String> = [
            "tests/parser.tests.sr",
            "tests/parser/methods.tests.sr",
            "tests/parser/expressions.tests.sr",
            "tests/parser/nesting.tests.sr",
            "tests/parser/records.tests.sr",
            "tests/effect.tests.sr",
        ]
        .iter()
        .map(|path| read(root.join("compiler").join(path)))
        .collect();
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = crate::driver::stage_compare::missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::stage_text;
    use crate::driver::stage_compare::{compare_stage, stage_inputs, struck_compiler};

    /// The Struck parser of `compiler/` (04 §11.01.01), built natively,
    /// gives the syntax tree and the diagnostics of this one on every
    /// fixture, library and docs file and on fuzz mutants.
    #[test]
    fn accepts_the_struck_parser_equal_to_this_one() {
        let Some(compiler) = struck_compiler("-O0") else {
            return;
        };
        let inputs = stage_inputs();
        let failures = compare_stage(&compiler.path, "parse", &inputs, |source| {
            stage_text("parse", source).unwrap()
        });
        assert!(
            failures.is_empty(),
            "the Struck parser differs on {} of {} inputs:\n{}",
            failures.len(),
            inputs.len(),
            failures.join("\n")
        );
    }

    /// Run by `scripts/test-all.sh --slow`, on release builds.
    #[test]
    #[ignore = "a measurement on release builds"]
    fn accepts_the_struck_parser_within_time() {
        crate::driver::stage_compare::assert_stage_within_time("parse");
    }
}
