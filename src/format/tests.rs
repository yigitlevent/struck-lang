use super::{format, FormatError};
use crate::source::SourceFile;
use crate::test_support::Rng;
use std::path::{Path, PathBuf};

fn formatted(path: &str, text: &str) -> Result<String, FormatError> {
    let source = SourceFile::new(path, text).expect("a small file");
    format(&source)
}

fn sources(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, out);
        } else if matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("sr" | "srd")
        ) {
            out.push(path);
        }
    }
}

fn corpus() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for folder in ["tests/fixtures", "examples", "src"] {
        sources(&root.join(folder), &mut out);
    }
    out
}

/// 06 §15.15: the output parses to the same tree, keeps every
/// comment, and formatting it again changes nothing.
#[test]
fn accepts_every_file_that_parses_with_the_three_guarantees() {
    let mut failures = Vec::new();
    let mut formatted_files = 0;
    for path in corpus() {
        let text = std::fs::read_to_string(&path).expect("readable source");
        let name = path.display().to_string();
        match formatted(&name, &text) {
            Ok(first) => {
                formatted_files += 1;
                match formatted(&name, &first) {
                    Ok(second) if second == first => {}
                    Ok(second) => failures.push(format!(
                        "{name}: not idempotent\n--- first\n{first}\n--- second\n{second}"
                    )),
                    Err(error) => failures.push(format!("{name}: second pass {error:?}")),
                }
            }
            Err(FormatError::Syntax(_)) => {}
            Err(FormatError::Mismatch(message)) => failures.push(format!("{name}: {message}")),
        }
    }
    assert!(
        formatted_files > 100,
        "too few files formatted {formatted_files:?}"
    );
    assert!(
        failures.is_empty(),
        "{} of {formatted_files} files fail:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn expect_formatted(input: &str, want: &str) {
    let got = formatted("src/main.sr", input);
    assert!(got.as_deref() == Ok(want), "want\n{want}\ngot\n{got:#?}");
    let again = formatted("src/main.sr", want);
    assert!(again.as_deref() == Ok(want), "not idempotent {again:#?}");
}

#[test]
fn accepts_a_comment_after_code_on_its_line() {
    expect_formatted(
        "let main(): i32 {\n    let a = 1;   // one\n    return a; // two\n}\n",
        "let main(): i32 {\n  let a = 1; // one\n  return a; // two\n}\n",
    );
}

#[test]
fn accepts_a_comment_at_the_end_of_a_block() {
    expect_formatted(
        "let main(): i32 {\n    return 0;\n    // done\n}\n",
        "let main(): i32 {\n  return 0;\n  // done\n}\n",
    );
}

#[test]
fn accepts_a_comment_between_two_arguments() {
    let input = "let f(a: i32, b: i32): i32 { return a; }\n\nlet main(): i32 {\n    return f(1, // first\n        2);\n}\n";
    let got = formatted("src/main.sr", input).expect("formats");
    assert!(got.contains("// first\n"), "comment kept on its line {got}");
    let again = formatted("src/main.sr", &got);
    assert!(
        again.as_deref() == Ok(got.as_str()),
        "idempotent {again:#?}"
    );
}

#[test]
fn accepts_comments_in_a_match_and_a_record() {
    let input = "let main(): i32 {\n    let p = P { x: 1; // x\n        y: 2 };\n    return match (p.x == 1) {\n        // yes\n        true => { 0 } // zero\n        false => { 1 }\n    };\n}\n";
    let got = formatted("src/main.sr", input).expect("formats");
    let again = formatted("src/main.sr", &got);
    assert!(
        again.as_deref() == Ok(got.as_str()),
        "idempotent {got}\n{again:#?}"
    );
}

#[test]
fn accepts_written_parentheses_kept() {
    expect_formatted(
        "let main(): bool {\n    return (true || false) && (true);\n}\n",
        "let main(): bool { return (true || false) && (true); }\n",
    );
}

#[test]
fn accepts_a_union_with_one_variant_per_line() {
    let got = formatted(
        "types/main.srd",
        "type E = | A { x: i32; y: i32; } | B;\ntype R = { a: i32; }\n",
    );
    let want = "type E =\n  | A { x: i32; y: i32 }\n  | B;\n\ntype R = {\n  a: i32;\n}\n";
    assert!(got.as_deref() == Ok(want), "want\n{want}\ngot\n{got:#?}");
}

/// 06 §15.15.03: a method named `from` keeps its `(` tight, as any
/// other name does, though `from` is a keyword.
#[test]
fn accepts_a_method_named_from_with_a_tight_paren() {
    let got = formatted(
        "types/main.srd",
        "trait Make<T> = {\n  let from (value: T): Self;\n}\n",
    );
    let want = "trait Make<T> = {\n  let from(value: T): Self;\n}\n";
    assert!(got.as_deref() == Ok(want), "want\n{want}\ngot\n{got:#?}");
    expect_formatted(
        "let make(): i32 { return i32.from (1u8); }\n",
        "let make(): i32 { return i32.from(1u8); }\n",
    );
}

#[test]
fn accepts_else_on_its_own_line() {
    expect_formatted(
        "let main(): i32 {\n    if (true) { return 1; } else { return 2; }\n}\n",
        "let main(): i32 {\n  if (true) {\n    return 1;\n  }\n  else {\n    return 2;\n  }\n}\n",
    );
}

#[test]
fn rejects_a_file_with_a_parse_error() {
    let got = formatted("src/main.sr", "let main(): i32 { return 0 }\n");
    assert!(
        matches!(got, Err(FormatError::Syntax(_))),
        "skipped {got:?}"
    );
}

/// The file's tokens joined by `gap`, which is asked for each space between
/// two tokens; comments are dropped.
fn respaced(text: &str, mut gap: impl FnMut() -> String) -> String {
    let source = SourceFile::new("respace.sr", text).expect("a small file");
    let lexed = crate::lexer::lex(&source);
    let mut out = String::new();
    let mut previous: Option<&crate::lexer::Token> = None;
    for token in &lexed.tokens {
        if token.span.end == token.span.start {
            continue;
        }
        // A shift is two touching `<` or `>` (06 §15.11): a gap would
        // make it two comparisons.
        let angle = |token: &crate::lexer::Token| {
            matches!(
                &text[token.span.start as usize..token.span.end as usize],
                "<" | ">"
            )
        };
        let touching = previous.is_some_and(|previous| {
            previous.span.end == token.span.start
                && angle(previous)
                && matches!(
                    &text[token.span.start as usize..token.span.end as usize],
                    "<" | ">" | "<=" | ">="
                )
        });
        if !out.is_empty() && !touching {
            out.push_str(&gap());
        }
        previous = Some(token);
        out.push_str(&text[token.span.start as usize..token.span.end as usize]);
    }
    out.push('\n');
    out
}

fn parsing_corpus() -> Vec<(String, String)> {
    corpus()
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let name = path.display().to_string();
            formatted(&name, &text).ok()?;
            Some((name, text))
        })
        .collect()
}

/// 06 §15.15: the layout depends on the tokens alone, not on how the
/// author spaced them.
#[test]
fn accepts_any_spacing_of_a_file_with_one_layout() {
    let mut rng = Rng::from_env(0xf_04a7_5eed);
    let mut failures = Vec::new();
    for (name, text) in parsing_corpus() {
        let mut gap = || [" ", "\n", "   ", "\n        "][rng.below(4)].to_owned();
        let first = respaced(&text, &mut gap);
        let second = respaced(&text, &mut gap);
        match (formatted(&name, &first), formatted(&name, &second)) {
            (Ok(a), Ok(b)) if a == b => {}
            (a, b) => failures.push(format!("{name}:\n{a:?}\n{b:?}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} files differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// 06 §15.15 "Comments": a comment anywhere between two tokens is kept, and the
/// result formats to itself.
#[test]
fn accepts_comments_between_any_two_tokens() {
    let mut rng = Rng::from_env(0xc0_33e7_5eed);
    let mut failures = Vec::new();
    for (name, text) in parsing_corpus() {
        let mut gap = || match rng.below(12) {
            0 => " // note\n".to_owned(),
            1 => " /* note */ ".to_owned(),
            2 => "\n// note\n".to_owned(),
            3 => "\n\n".to_owned(),
            _ => " ".to_owned(),
        };
        let input = respaced(&text, &mut gap);
        match formatted(&name, &input) {
            Ok(first) => match formatted(&name, &first) {
                Ok(second) if second == first => {}
                other => failures.push(format!("{name}: not idempotent\n{first}\n{other:?}")),
            },
            Err(FormatError::Syntax(_)) => {}
            Err(error) => failures.push(format!("{name}: {error:?}\n{input}")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} files fail:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Each folder under `tests/fixtures/format` holds an `input` and the
/// `expected` text the formatter makes of it, for `.sr` and `.srd`.
#[test]
fn accepts_the_format_goldens() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format");
    let mut checked = 0;
    let mut folders: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("the goldens folder")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    for folder in folders {
        for extension in ["sr", "srd"] {
            let input = folder.join(format!("input.{extension}"));
            let Ok(text) = std::fs::read_to_string(&input) else {
                continue;
            };
            let want = std::fs::read_to_string(folder.join(format!("expected.{extension}")))
                .expect("an expected file beside the input");
            let name = format!("main.{extension}");
            let got = formatted(&name, &text);
            assert!(
                got.as_deref() == Ok(want.as_str()),
                "{input:?}\nwant\n{want}\ngot\n{}",
                got.as_deref().unwrap_or("error")
            );
            let again = formatted(&name, &want);
            assert!(
                again.as_deref() == Ok(want.as_str()),
                "{input:?} expected is not stable {again:#?}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 2, "too few goldens {checked:?}");
}

// 06 §15.15 "Width": two spaces of indent.
#[test]
fn accepts_two_spaces_of_indent() {
    expect_formatted(
        "let f(): i32 { let a = 1; if (a == 1) { return a; } return 0; }\n",
        "let f(): i32 {\n  let a = 1;\n\n  if (a == 1) {\n    return a;\n  }\n\n  return 0;\n}\n",
    );
}

// 06 §15.15 "Pipelines": a broken pipeline after `=` or `return`
// starts on its own line, its head level with each `|>`.
#[test]
fn accepts_a_broken_pipeline_with_its_head_level_with_the_pipes() {
    expect_formatted(
        "let f(history: Vec<i32>): usize { let agreeing = Vec.iter(history) |> Sequence.filter((r: i32) => { return r > 1000000; }) |> Sequence.count(); return agreeing; }\n",
        "let f(history: Vec<i32>): usize {\n  let agreeing =\n    Vec.iter(history)\n    |> Sequence.filter((r: i32) => { return r > 1000000; })\n    |> Sequence.count();\n\n  return agreeing;\n}\n",
    );
    expect_formatted(
        "let g(values: Vec<i32>): i32 { return values |> Vec.filter($, (v: i32) => { return v > 0; }) |> Vec.map($, (v: i32) => { return v * 2; }) |> Vec.sum; }\n",
        "let g(values: Vec<i32>): i32 {\n  return\n    values\n    |> Vec.filter($, (v: i32) => { return v > 0; })\n    |> Vec.map($, (v: i32) => { return v * 2; })\n    |> Vec.sum;\n}\n",
    );
}

#[test]
fn accepts_a_pipeline_that_fits_on_one_line() {
    expect_formatted(
        "let g(values: Vec<i32>): i32 { return values |> Vec.sum; }\n",
        "let g(values: Vec<i32>): i32 { return values |> Vec.sum; }\n",
    );
}

#[test]
fn accepts_removing_effects_from_a_function_with_a_body() {
    // 06 §15.15 rule 3: a body's effects are computed (03 §09.03.01).
    expect_formatted(
        "@effects(io)\nlet main(): unit { print(\"x\"); }\n",
        "let main(): unit {\n  print(\"x\");\n}\n",
    );
}

#[test]
fn accepts_removing_effects_and_keeping_the_comment_beside_it() {
    expect_formatted(
        "@effects(io) // says hello\nexport let main(): unit { print(\"x\"); }\n",
        "// says hello\nexport let main(): unit {\n  print(\"x\");\n}\n",
    );
}

#[test]
fn accepts_keeping_effects_where_there_is_no_body() {
    // A trait's method, an `extern` item, and any `.srd` signature.
    for (path, text) in [
        (
            "src/main.sr",
            "extern \"C\" {\n  @effects(io)\n  import let emit(x: i32): i32;\n}\n",
        ),
        (
            "types/main.srd",
            "trait Sink = {\n  @effects(io)\n  let write(this, text: str): unit;\n}\n",
        ),
        (
            "types/main.srd",
            "impl Counter = {\n  @effects(io)\n  let report(this): i32;\n}\n",
        ),
    ] {
        let got = formatted(path, text);
        assert!(got.as_deref() == Ok(text), "kept in {path}: {got:#?}");
    }
}

#[test]
fn accepts_keeping_effects_on_a_trait_default() {
    let text =
        "trait Sink = {\n  @effects(io)\n  let write(this): unit {\n    print(\"x\");\n  }\n}\n";
    let got = formatted("types/main.srd", text);
    assert!(
        got.as_deref() == Ok(text),
        "a trait's default keeps it: {got:#?}"
    );
}

mod sweep {
    /// Every test of the formatter has a counterpart in `compiler/tests/`
    /// (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_formatter_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rust = std::fs::read_to_string(root.join("src/format/tests.rs")).unwrap();
        let struck = std::fs::read_to_string(root.join("compiler/tests/format.tests.sr")).unwrap();
        let missing = crate::driver::stage_compare::missing_counterparts(
            &[rust.as_str()],
            &[struck.as_str()],
        );
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::stage_text;
    use crate::driver::stage_compare::{compare_stage, stage_inputs, struck_compiler};

    /// The Struck formatter of `compiler/` (04 §11.01.01), built natively,
    /// gives the text of this one on every fixture, library and docs file
    /// and on fuzz mutants.
    #[test]
    fn accepts_the_struck_formatter_equal_to_this_one() {
        let Some(compiler) = struck_compiler("-O0") else {
            return;
        };
        let inputs = stage_inputs();
        let failures = compare_stage(&compiler.path, "format", &inputs, |source| {
            stage_text("format", source).unwrap()
        });
        assert!(
            failures.is_empty(),
            "the Struck formatter differs on {} of {} inputs:\n{}",
            failures.len(),
            inputs.len(),
            failures.join("\n")
        );
    }
}
