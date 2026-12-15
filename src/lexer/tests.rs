use super::test_helpers::*;
use super::*;

#[test]
fn accepts_keywords_identifiers_and_symbols_with_byte_spans() {
    let output = scan("let item = true; // note\n");
    assert!(output.diagnostics.is_empty());
    assert!(matches!(
        output.tokens[0].kind,
        TokenKind::Keyword(Keyword::Let)
    ));
    assert_eq!(output.tokens[1].kind, TokenKind::Identifier);
    assert_eq!(output.tokens[2].kind, TokenKind::Symbol(Symbol::Assign));
    assert_eq!(output.tokens[3].kind, TokenKind::BooleanLiteral(true));
    assert_eq!(output.tokens[4].kind, TokenKind::Symbol(Symbol::Semicolon));
    assert_eq!(output.tokens[5].kind, TokenKind::Eof);
}

#[test]
fn accepts_integer_bases_separators_and_suffixes() {
    let output = scan("12 1_000 0b1010u8 0o77 0xCA_FEusize");
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    assert!(matches!(
        &output.tokens[2].kind,
        TokenKind::IntegerLiteral { suffix: Some(suffix), .. } if suffix == "u8"
    ));
    assert!(matches!(
        &output.tokens[4].kind,
        TokenKind::IntegerLiteral { suffix: Some(suffix), .. } if suffix == "usize"
    ));
}

#[test]
fn accepts_decimal_floats_and_rejects_bad_suffixes_and_exponents() {
    let output = scan("1.25 2e-3f64 1f32 1__2 1e+ 4i7");
    assert!(matches!(
        output.tokens[0].kind,
        TokenKind::FloatLiteral { suffix: None }
    ));
    assert!(matches!(
        &output.tokens[1].kind,
        TokenKind::FloatLiteral { suffix: Some(suffix) } if suffix == "f64"
    ));
    assert!(matches!(
        &output.tokens[2].kind,
        TokenKind::FloatLiteral { suffix: Some(suffix) } if suffix == "f32"
    ));
    assert_eq!(codes(&output), vec!["L0006", "L0004", "L0005"]);
}

#[test]
fn accepts_numeric_boundaries_with_the_same_tokens_each_time() {
    let valid = [
        "0",
        "0b0",
        "0o77",
        "0xCA_FEusize",
        "1_000u32",
        "1.25",
        "2e-3f64",
    ];
    for text in valid {
        let first = scan(text);
        assert!(
            first.diagnostics.is_empty(),
            "{text:?}: {:?}",
            first.diagnostics
        );
        assert_eq!(first, scan(text));
    }

    let invalid = [
        ("0b", "L0003"),
        ("0o8", "L0003"),
        ("1_", "L0006"),
        ("1e+", "L0004"),
        ("1f16", "L0005"),
        ("1.", "L0012"),
        (".5", "L0012"),
    ];
    for (text, expected) in invalid {
        let output = scan(text);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == expected),
            "{text:?}: {:?}",
            output.diagnostics
        );
    }
}

#[test]
fn accepts_string_and_character_escapes() {
    let output = scan(r#""a\n\u{1F642}" '\u{41}'"#);
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    assert_eq!(
        output.tokens[0].kind,
        TokenKind::StringLiteral("a\n🙂".to_owned())
    );
    assert_eq!(
        output.tokens[1].kind,
        TokenKind::CharacterLiteral("A".to_owned())
    );
}

#[test]
fn rejects_invalid_unicode_escapes_and_character_cardinality() {
    let output = scan(r#""\u{D800}" 'ab' '\q'"#);
    assert!(codes(&output).contains(&"L0010"));
    assert!(codes(&output).contains(&"L0009"));
}

#[test]
fn accepts_nested_comments_and_rejects_unterminated_comments() {
    let valid = scan("a /* outer /* nested */ done */ b");
    assert!(valid.diagnostics.is_empty());
    assert_eq!(valid.tokens.len(), 3);

    let invalid = scan("a /* never closed");
    assert_eq!(codes(&invalid), vec!["L0002"]);
}

#[test]
fn rejects_non_ascii_identifiers_with_source_ranges_in_bytes() {
    let output = scan("é");
    assert_eq!(codes(&output), vec!["L0001"]);
    assert_eq!(output.diagnostics[0].primary.start_byte, 0);
    assert_eq!(output.diagnostics[0].primary.end_byte, 2);
}

#[test]
fn rejects_each_lexical_error_with_a_precise_nonempty_range() {
    let cases = [
        ("é", "L0001"),
        ("/*", "L0002"),
        ("0x", "L0003"),
        ("1e+", "L0004"),
        ("1i7", "L0005"),
        ("1__2", "L0006"),
        ("\"a\nb\"", "L0007"),
        ("\"unterminated", "L0008"),
        ("''", "L0009"),
        (r"'\q'", "L0010"),
        (r"'\u{D800}'", "L0011"),
        ("1.", "L0012"),
        ("_name", "L0013"),
    ];
    for (text, expected_code) in cases {
        let output = scan(text);
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == expected_code)
            .unwrap_or_else(|| {
                panic!(
                    "expected {expected_code} for {text:?}: {:?}",
                    output.diagnostics
                )
            });
        assert_eq!(diagnostic.primary.path, "test.sr");
        assert!(diagnostic.primary.start_byte < diagnostic.primary.end_byte);
        assert!(diagnostic.primary.end_byte <= text.len() as u32);
    }
}

#[test]
fn accepts_all_simple_string_escapes() {
    let output = scan(r#""\0\t\r\\\"\'""#);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(
        output.tokens[0].kind,
        TokenKind::StringLiteral("\0\t\r\\\"'".to_owned())
    );
}

// `_name` is not an identifier; `_` alone is the ignore token.
#[test]
fn rejects_identifiers_that_start_with_an_underscore() {
    let output = scan("_count");
    assert_eq!(codes(&output), vec!["L0013"]);
    let repair = &output.diagnostics[0].repairs[0];
    assert_eq!(repair.edits[0].replacement, "count");
    assert!(scan("_ snake_case x_1").diagnostics.is_empty());
}

#[test]
fn rejects_a_line_break_in_a_literal_with_one_diagnostic() {
    let output = scan("let s = \"open\nlet t = 1;");
    assert_eq!(codes(&output), vec!["L0007"]);
    // The literal still becomes a token, ending at the line break.
    assert!(output
        .tokens
        .iter()
        .any(|token| token.kind == TokenKind::StringLiteral("open".to_owned())));
}

#[test]
fn rejects_an_invalid_escape_in_a_character_literal_with_one_diagnostic() {
    assert_eq!(codes(&scan(r"'\q'")), vec!["L0010"]);
    assert_eq!(codes(&scan(r"'\u{D800}'")), vec!["L0011"]);
    // A character literal that is too long is still reported.
    assert_eq!(codes(&scan(r"'\nx'")), vec!["L0009"]);
}

// The lexer reserves exactly the spec's keywords.
#[test]
fn accepts_a_keyword_list_that_equals_the_spec() {
    let syntax = include_str!("../../docs/design/06-syntax/15.16-formal-grammar.md");
    let sentence = syntax
        .split("Keywords are ")
        .nth(1)
        .and_then(|rest| rest.split('.').next())
        .expect("06 §15.16 lists the keywords in a `Keywords are ....` sentence");
    let mut spec: Vec<&str> = sentence.split('`').skip(1).step_by(2).collect();
    spec.sort_unstable();
    let mut lexer: Vec<&str> = KEYWORDS.iter().map(|(text, _)| *text).collect();
    lexer.sort_unstable();
    assert_eq!(lexer, spec);
}

#[test]
fn accepts_trait_try_where_and_the_words_after_them_as_keywords() {
    for word in [
        "trait", "try", "where", "from", "const", "table", "parallel",
    ] {
        let output = scan(word);
        assert!(
            matches!(output.tokens[0].kind, TokenKind::Keyword(_)),
            "`{word}` should be a keyword: {:?}",
            output.tokens
        );
        assert!(is_reserved_word(word));
    }
}

/// The VS Code grammar must highlight every keyword the lexer knows, so a new
/// keyword in `helpers.rs` can't silently go unhighlighted.
#[test]
fn accepts_every_keyword_in_vscode_grammar() {
    let text = include_str!("../../editors/vscode/syntaxes/struck.tmLanguage.json");
    let grammar: serde_json::Value = serde_json::from_str(text).expect("grammar is valid JSON");
    let patterns = grammar["repository"]["keywords"]["patterns"]
        .as_array()
        .expect("grammar has repository.keywords.patterns");
    let mut words = Vec::new();
    for pattern in patterns {
        let regex = pattern["match"].as_str().unwrap_or_default();
        let inner = regex.trim_start_matches("\\b(").trim_end_matches(")\\b");
        words.extend(inner.split('|').map(str::to_owned));
    }
    for (spelling, _) in helpers::KEYWORDS {
        assert!(
            words.iter().any(|word| word == spelling),
            "keyword `{spelling}` missing from editors/vscode grammar; got {words:?}"
        );
    }
    for word in &words {
        assert!(
            is_reserved_word(word),
            "grammar highlights `{word}` as a keyword but the lexer doesn't reserve it"
        );
    }
}

// `..` is a half-open range (06 §15.10); an integer
// before it stays an integer.
#[test]
fn accepts_ranges_between_integers() {
    let output = scan("0..n 1..2 1.5 a...b");
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    let kinds: Vec<&TokenKind> = output.tokens.iter().map(|token| &token.kind).collect();
    assert!(
        matches!(kinds[0], TokenKind::IntegerLiteral { .. }),
        "{kinds:?}"
    );
    assert_eq!(kinds[1], &TokenKind::Symbol(Symbol::DotDot), "{kinds:?}");
    assert_eq!(kinds[2], &TokenKind::Identifier, "{kinds:?}");
    assert!(
        matches!(kinds[3], TokenKind::IntegerLiteral { .. }),
        "{kinds:?}"
    );
    assert_eq!(kinds[4], &TokenKind::Symbol(Symbol::DotDot), "{kinds:?}");
    assert!(
        matches!(kinds[5], TokenKind::IntegerLiteral { .. }),
        "{kinds:?}"
    );
    assert!(
        matches!(kinds[6], TokenKind::FloatLiteral { .. }),
        "{kinds:?}"
    );
    assert_eq!(kinds[8], &TokenKind::Symbol(Symbol::Ellipsis), "{kinds:?}");
}

#[test]
fn accepts_line_and_block_comments_with_their_spans() {
    let text = "let a = 1; // one\n/* two */ let b = 2;";
    let output = scan(text);
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    let found: Vec<(&str, bool)> = output
        .comments
        .iter()
        .map(|comment| {
            let span = comment.span;
            (&text[span.start as usize..span.end as usize], comment.block)
        })
        .collect();
    assert!(
        found == [("// one", false), ("/* two */", true)],
        "both comments, in order {found:?}"
    );
    assert!(
        output.tokens.len() == 11,
        "comments add no tokens {:?}",
        output.tokens
    );
}

#[test]
fn accepts_a_nested_block_comment_as_one_comment() {
    let text = "/* a /* b */ c */ let x = 1;";
    let output = scan(text);
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    assert!(
        output.comments.len() == 1 && output.comments[0].span.end == 17,
        "one comment to the outer `*/` {:?}",
        output.comments
    );
}

// A string literal with parts (06 §15.16): its pieces in order,
// each part with the span of the text inside its braces.
#[test]
fn accepts_a_string_with_parts() {
    let part = |start: u32, end: u32| StringPiece::Part(Span::new(start, end).unwrap());
    let text = |t: &str| StringPiece::Text(t.to_owned());
    for (source, pieces) in [
        ("\"{a}\"", vec![part(2, 3)]),
        (
            "\"x{a}y{b.c}\"",
            vec![text("x"), part(3, 4), text("y"), part(7, 10)],
        ),
        ("\"{a}{b}\"", vec![part(2, 3), part(5, 6)]),
        ("\"{this.position.x}!\"", vec![part(2, 17), text("!")]),
    ] {
        let output = scan(source);
        assert!(
            output.diagnostics.is_empty(),
            "{source}: {:?}",
            output.diagnostics
        );
        assert_eq!(
            output.tokens[0].kind,
            TokenKind::InterpolatedString(pieces),
            "{source}"
        );
    }
}

#[test]
fn accepts_an_escaped_brace() {
    let output = scan(r#""\{a}" '\{'"#);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(
        output.tokens[0].kind,
        TokenKind::StringLiteral("{a}".to_owned())
    );
    assert_eq!(
        output.tokens[1].kind,
        TokenKind::CharacterLiteral("{".to_owned())
    );
}

#[test]
fn accepts_a_closing_brace_alone() {
    let output = scan(r#""a}b" '}'"#);
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert_eq!(
        output.tokens[0].kind,
        TokenKind::StringLiteral("a}b".to_owned())
    );
}

#[test]
fn rejects_an_unclosed_part() {
    let output = scan("\"abc {name\"");
    assert_eq!(codes(&output), vec!["L0014"]);
    let diagnostic = &output.diagnostics[0];
    assert_eq!(
        (diagnostic.primary.start_byte, diagnostic.primary.end_byte),
        (5, 10),
        "{diagnostic:?}"
    );
    assert_eq!(diagnostic.repairs[0].edits[0].replacement, "\\{");
}

// A part holds any expression (06 "String literals"): it ends at the `}`
// that matches its `{`.
#[test]
fn accepts_a_part_that_is_any_expression() {
    for (source, inner) in [
        ("\"{a + b}\"", "a + b"),
        ("\"{f()}\"", "f()"),
        ("\"{ a }\"", " a "),
        ("\"{}\"", ""),
        ("\"{v[0]}!\"", "v[0]"),
    ] {
        let output = scan(source);
        assert!(
            output.diagnostics.is_empty(),
            "{source}: {:?}",
            output.diagnostics
        );
        let TokenKind::InterpolatedString(pieces) = &output.tokens[0].kind else {
            panic!("{source}: {:?}", output.tokens[0].kind);
        };
        let StringPiece::Part(span) = &pieces[0] else {
            panic!("{source}: {pieces:?}");
        };
        assert_eq!(
            &source[span.start as usize..span.end as usize],
            inner,
            "{source}"
        );
    }
}

#[test]
fn accepts_a_part_with_braces_inside() {
    for (source, inner) in [
        ("\"{Point { x: 1, y: 2 }.x} end\"", "Point { x: 1, y: 2 }.x"),
        ("\"{f(() => { return 1; })}\"", "f(() => { return 1; })"),
        ("\"{c == '}'}\"", "c == '}'"),
    ] {
        let output = scan(source);
        assert!(
            output.diagnostics.is_empty(),
            "{source}: {:?}",
            output.diagnostics
        );
        let TokenKind::InterpolatedString(pieces) = &output.tokens[0].kind else {
            panic!("{source}: {:?}", output.tokens[0].kind);
        };
        let StringPiece::Part(span) = &pieces[0] else {
            panic!("{source}: {pieces:?}");
        };
        assert_eq!(
            &source[span.start as usize..span.end as usize],
            inner,
            "{source}"
        );
    }
}

// A `"` before the matching `}` ends the literal, so a part holds no
// string literal (06 "String literals").
#[test]
fn rejects_a_string_literal_inside_a_part() {
    let output = scan("\"{f(\"x\")}\"");
    assert!(
        codes(&output).contains(&"L0014"),
        "{:?}",
        output.diagnostics
    );
}

// The VS Code grammar knows a string literal's parts (06 "String
// literals"): `\{` is an escape, and a part is code that ends at the `}`
// matching its `{`, or before a `"`, which ends the literal.
#[test]
fn accepts_string_parts_in_vscode_grammar() {
    let text = include_str!("../../editors/vscode/syntaxes/struck.tmLanguage.json");
    let grammar: serde_json::Value = serde_json::from_str(text).expect("grammar is valid JSON");
    let escapes = grammar["repository"]["escapes"]["patterns"].to_string();
    assert!(
        escapes.contains(r#"[\\\\\"'nrt0{]"#),
        "`\\{{` is an escape: {escapes}"
    );
    let strings = grammar["repository"]["strings"]["patterns"]
        .as_array()
        .expect("grammar has repository.strings.patterns");
    let part = strings
        .iter()
        .find(|pattern| pattern["name"] == "meta.template.expression.struck")
        .expect("a pattern for a part");
    assert_eq!(part["begin"], r"\{", "{part}");
    assert_eq!(part["end"], r#"\}|(?=")"#, "{part}");
    // The scopes TypeScript gives `${…}`, which themes color: the braces
    // as punctuation of the part, the code inside as code, not text.
    assert_eq!(part["contentName"], "meta.embedded.line.struck", "{part}");
    for (captures, side) in [("beginCaptures", "begin"), ("endCaptures", "end")] {
        let scope = part[captures]["0"]["name"].as_str().unwrap_or_default();
        assert!(
            scope.contains(&format!(
                "punctuation.definition.template-expression.{side}"
            )) && scope.contains(&format!("punctuation.section.embedded.{side}")),
            "the part's {side} brace: {scope}"
        );
    }
    let inner = part["patterns"].to_string();
    assert!(
        inner.contains("#part-braces") && inner.contains("$self"),
        "a part holds code, braces matched: {part}"
    );
    let braces = &grammar["repository"]["part-braces"];
    assert_eq!(braces["end"], r#"\}|(?=")"#, "{braces}");
}

// A literal left open at the end of a line is one L0007, and a
// lone quote that starts the next line, before `;`, `,`, `)` or the line's
// end, is its late close, not a second literal.
#[test]
fn rejects_a_literal_split_over_two_lines_with_one_error() {
    let source = "let name = \"ada;\n  \";\nlet n = 0;";
    let output = scan(source);
    assert_eq!(codes(&output), vec!["L0007"], "{:?}", output.diagnostics);
    let range = &output.diagnostics[0];
    assert_eq!(
        (range.primary.start_byte, range.primary.end_byte),
        (11, 16),
        "the error stays on the line that lacks the quote"
    );
    let kinds: Vec<&TokenKind> = output.tokens.iter().map(|token| &token.kind).collect();
    assert!(
        matches!(kinds[3], TokenKind::StringLiteral(text) if text == "ada;"),
        "{kinds:?}"
    );
    assert_eq!(kinds[4], &TokenKind::Symbol(Symbol::Semicolon), "{kinds:?}");
    assert_eq!(kinds[5], &TokenKind::Keyword(Keyword::Let), "{kinds:?}");
}

#[test]
fn rejects_an_open_literal_and_reports_a_real_literal_on_the_next_line() {
    let output = scan("let a = \"ada\nlet b = \"x\";");
    assert_eq!(codes(&output), vec!["L0007"], "{:?}", output.diagnostics);
    assert!(
        output
            .tokens
            .iter()
            .any(|token| matches!(&token.kind, TokenKind::StringLiteral(text) if text == "x")),
        "{:?}",
        output.tokens
    );
}

// 06 §15.16 "Byte literals": `b'x'` is the `u8` code of an ASCII character, an
// integer literal whose text is the code.
#[test]
fn accepts_byte_literals_as_u8_integers() {
    let output = scan(r"b'0' b'\n' b'\'' b'\\' b 'x'");
    assert!(output.diagnostics.is_empty(), "{:?}", codes(&output));
    let integers: Vec<(Option<&str>, u32, u32)> = output
        .tokens
        .iter()
        .filter_map(|token| match &token.kind {
            TokenKind::IntegerLiteral { suffix, text } => {
                assert_eq!(suffix.as_deref(), Some("u8"), "{token:?}");
                Some((text.as_deref(), token.span.start, token.span.end))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        integers,
        [
            (Some("48u8"), 0, 4),
            (Some("10u8"), 5, 10),
            (Some("39u8"), 11, 16),
            (Some("92u8"), 17, 22),
        ],
        "{:?}",
        output.tokens
    );
    // A `b` before white space stays a name.
    assert_eq!(output.tokens[4].kind, TokenKind::Identifier);
    assert!(matches!(&output.tokens[5].kind, TokenKind::CharacterLiteral(c) if c == "x"));
}

#[test]
fn rejects_a_byte_literal_above_ascii() {
    let output = scan("b'é'");
    assert_eq!(codes(&output), vec!["L0016"], "{:?}", output.diagnostics);
    let primary = &output.diagnostics[0].primary;
    assert_eq!(
        (primary.start_byte, primary.end_byte),
        (0, 5),
        "the range is the literal"
    );
}

/// The format of the one part of the literal `text` (06 §15.09.05).
fn format_of(text: &str) -> Option<(String, String, Option<FormatSpec>)> {
    let source = crate::source::SourceFile::new("test.sr", text).unwrap();
    let output = lex(&source);
    let TokenKind::InterpolatedString(pieces) = &output.tokens[0].kind else {
        panic!("no literal with parts in {text:?}");
    };
    let part = pieces
        .iter()
        .find_map(|piece| match piece {
            StringPiece::Part(span) => Some(*span),
            StringPiece::Text(_) => None,
        })
        .unwrap();
    part_format(&source, part).map(|split| {
        (
            source.slice(split.expression).unwrap().to_owned(),
            source.slice(split.format).unwrap().to_owned(),
            split.spec,
        )
    })
}

fn spec(left: bool, width: Option<&str>, decimals: Option<&str>) -> Option<FormatSpec> {
    Some(FormatSpec {
        left,
        width: width.map(str::to_owned),
        decimals: decimals.map(str::to_owned),
    })
}

#[test]
fn accepts_a_part_format_after_the_last_colon_outside_brackets() {
    let cases = [
        (
            "\"{x:>9.2}\"",
            "x",
            ">9.2",
            spec(false, Some("9"), Some("2")),
        ),
        ("\"{x:<10}\"", "x", "<10", spec(true, Some("10"), None)),
        ("\"{x:5}\"", "x", "5", spec(false, Some("5"), None)),
        ("\"{x:.3}\"", "x", ".3", spec(false, None, Some("3"))),
        (
            "\"{f((y: i32) => y):4}\"",
            "f((y: i32) => y)",
            "4",
            spec(false, Some("4"), None),
        ),
        (
            "\"{(if (a) { b } else { c }):4}\"",
            "(if (a) { b } else { c })",
            "4",
            spec(false, Some("4"), None),
        ),
        (
            "\"{Math.e::<f64>():.3}\"",
            "Math.e::<f64>()",
            ".3",
            spec(false, None, Some("3")),
        ),
    ];
    for (text, expression, format, expected) in cases {
        let got = format_of(text);
        assert!(
            got == Some((expression.to_owned(), format.to_owned(), expected.clone())),
            "why {text}: {got:?}"
        );
    }
}

#[test]
fn rejects_a_part_format_that_is_not_one() {
    for text in [
        "\"{x:}\"",
        "\"{x:>}\"",
        "\"{x:x8}\"",
        "\"{x:9.}\"",
        "\"{x:>.2}\"",
        "\"{x: 5}\"",
    ] {
        let got = format_of(text);
        assert!(matches!(&got, Some((_, _, None))), "why {text}: {got:?}");
    }
}

#[test]
fn accepts_a_part_with_no_colon_of_its_own_as_having_no_format() {
    for text in ["\"{x}\"", "\"{p { x: 1 }.x}\"", "\"{Math.e::<f64>()}\""] {
        let got = format_of(text);
        assert!(got.is_none(), "why {text}: {got:?}");
    }
}

mod sweep {
    use super::super::test_helpers::stage_text;
    use super::lex;
    use crate::source::SourceFile;
    use crate::test_support::{for_each_fixture, Rng, TempProject};
    use std::path::{Path, PathBuf};

    /// Fuzz mutants compared, unless `STRUCK_FUZZ_CASES` says otherwise.
    const MUTANTS: usize = 400;
    /// Inputs per run of the Struck program.
    const BATCH: usize = 64;

    /// Every `.sr` and `.srd` file under `directory`, in path order.
    fn sources(directory: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                sources(&path, out);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("sr" | "srd")
            ) {
                out.push(path);
            }
        }
    }

    /// The Struck lexer of `compiler/` (04 §11.01.01), built natively,
    /// gives the tokens, comments and diagnostics of this one on every
    /// fixture file and on fuzz mutants of them.
    #[test]
    fn accepts_the_struck_lexer_equal_to_this_one() {
        if !crate::native::clang_available() {
            return;
        }
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let scratch = TempProject::new("lexer-compare");
        let exe = scratch.path().join("compiler");
        let loaded = crate::project::load_project(manifest.join("compiler")).unwrap();
        let built = crate::driver::on_large_stack({
            let exe = exe.clone();
            move || {
                let checked = crate::driver::check_project(loaded);
                crate::native::build_for(
                    &checked,
                    Some("main"),
                    &crate::native::BuildOptions {
                        standalone: true,
                        ..crate::native::BuildOptions::default()
                    },
                    &exe,
                )
            }
        });
        assert!(built.is_ok(), "compiler/ builds natively: {built:?}");

        let mut inputs: Vec<(String, String)> = Vec::new();
        let mut files = Vec::new();
        sources(&manifest.join("tests/fixtures"), &mut files);
        for file in &files {
            let text = std::fs::read_to_string(file).unwrap();
            let name = file.strip_prefix(manifest).unwrap().display().to_string();
            inputs.push((name, text));
        }
        let corpus = crate::sai::fuzz_tests::corpus();
        let mutants = std::env::var("STRUCK_FUZZ_CASES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(MUTANTS);
        let mut rng = Rng::from_env(0x5eed_1e8e);
        for case in 0..mutants {
            let original = &corpus[rng.below(corpus.len())];
            let donor = &corpus[rng.below(corpus.len())].code;
            let text = crate::sai::fuzz_tests::mutate(&mut rng, &original.code, donor);
            inputs.push((format!("mutant {case}"), text));
        }
        for (index, (_, text)) in inputs.iter().enumerate() {
            scratch.write(&format!("inputs/{index}.sr"), text);
        }

        let batches: Vec<Vec<usize>> = (0..inputs.len())
            .collect::<Vec<_>>()
            .chunks(BATCH)
            .map(<[usize]>::to_vec)
            .collect();
        let failures: Vec<String> = for_each_fixture(
            &batches,
            |batch| format!("inputs {} to {}", batch[0], batch[batch.len() - 1]),
            |batch| {
                let paths: Vec<PathBuf> = batch
                    .iter()
                    .map(|index| scratch.path().join(format!("inputs/{index}.sr")))
                    .collect();
                let run = std::process::Command::new(&exe)
                    .args(["stage", "lex"])
                    .args(&paths)
                    .output()
                    .unwrap();
                let printed = String::from_utf8_lossy(&run.stdout).into_owned();
                if !run.status.success() {
                    return vec![format!(
                        "{}: the Struck lexer ended with {:?}: {}",
                        inputs[batch[0]].0,
                        run.status,
                        String::from_utf8_lossy(&run.stderr)
                    )];
                }
                // Each input's text runs from its `== <path>` line to the
                // next input's.
                let headers: Vec<String> = paths
                    .iter()
                    .map(|path| format!("== {}\n", path.display()))
                    .collect();
                let mut differences = Vec::new();
                for (at, index) in batch.iter().enumerate() {
                    let (name, text) = &inputs[*index];
                    let path = &paths[at];
                    let start = printed
                        .find(&headers[at])
                        .map(|start| start + headers[at].len());
                    let end = headers
                        .get(at + 1)
                        .and_then(|next| printed.find(next.as_str()))
                        .unwrap_or(printed.len());
                    let struck = start.map_or("", |start| &printed[start..end.max(start)]);
                    let source = SourceFile::new(path.display().to_string(), text.clone());
                    let rust = stage_text(&lex(&source.unwrap()));
                    // `print` ends the text with one more line break.
                    let struck = struck.strip_suffix('\n').unwrap_or(struck);
                    if struck != rust {
                        let line = struck
                            .lines()
                            .zip(rust.lines())
                            .position(|(a, b)| a != b)
                            .unwrap_or_else(|| struck.lines().count().min(rust.lines().count()));
                        differences.push(format!(
                            "{name}: line {}: Struck {:?}, Rust {:?}",
                            line + 1,
                            struck.lines().nth(line),
                            rust.lines().nth(line)
                        ));
                    }
                }
                differences
            },
        )
        .into_iter()
        .flatten()
        .collect();
        assert!(
            failures.is_empty(),
            "the Struck lexer differs on {} inputs:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}
