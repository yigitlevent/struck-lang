use super::*;

pub(crate) fn scan(text: &str) -> LexOutput {
    let source = SourceFile::new("test.sr", text).unwrap();
    lex(&source)
}

pub(crate) fn codes(output: &LexOutput) -> Vec<&str> {
    output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

/// The text `compiler stage lex` prints for `output`: a line per token,
/// comment, diagnostic, repair and edit, every range in bytes.
pub(crate) fn stage_text(output: &LexOutput) -> String {
    use crate::diagnostic::RepairCertainty;
    use std::fmt::Write;
    let mut text = String::new();
    for token in &output.tokens {
        let kind = match &token.kind {
            TokenKind::Identifier => "Identifier".to_owned(),
            TokenKind::Keyword(Keyword::Self_) => "Keyword SelfType".to_owned(),
            TokenKind::Keyword(keyword) => format!("Keyword {keyword:?}"),
            TokenKind::IntegerLiteral { suffix, text } => {
                format!("Integer {} {}", optional(suffix), optional(text))
            }
            TokenKind::FloatLiteral { suffix } => format!("Float {}", optional(suffix)),
            TokenKind::StringLiteral(value) => format!("String {}", quoted(value)),
            TokenKind::InterpolatedString(pieces) => {
                let mut kind = "Interpolated".to_owned();
                for piece in pieces {
                    match piece {
                        StringPiece::Text(written) => {
                            write!(kind, " text {}", quoted(written)).unwrap();
                        }
                        StringPiece::Part(span) => {
                            write!(kind, " part {} {}", span.start, span.end).unwrap();
                        }
                    }
                }
                kind
            }
            TokenKind::CharacterLiteral(value) => format!("Character {}", quoted(value)),
            TokenKind::BooleanLiteral(value) => format!("Boolean {value}"),
            TokenKind::Symbol(symbol) => format!("Symbol {symbol:?}"),
            TokenKind::Eof => "Eof".to_owned(),
        };
        writeln!(text, "token {} {} {kind}", token.span.start, token.span.end).unwrap();
    }
    for comment in &output.comments {
        let form = if comment.block { "block" } else { "line" };
        writeln!(
            text,
            "comment {} {} {form}",
            comment.span.start, comment.span.end
        )
        .unwrap();
    }
    for diagnostic in &output.diagnostics {
        let place = &diagnostic.primary;
        writeln!(
            text,
            "diagnostic {} {} {} {}",
            diagnostic.code,
            place.start_byte,
            place.end_byte,
            quoted(&diagnostic.message)
        )
        .unwrap();
        for repair in &diagnostic.repairs {
            let certainty = match repair.certainty {
                RepairCertainty::Proven => "proven",
                RepairCertainty::Suggested => "suggested",
            };
            writeln!(text, "repair {certainty} {}", quoted(&repair.label)).unwrap();
            for edit in &repair.edits {
                writeln!(
                    text,
                    "edit {} {} {}",
                    edit.range.start_byte,
                    edit.range.end_byte,
                    quoted(&edit.replacement)
                )
                .unwrap();
            }
        }
    }
    text
}

fn optional(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("-")
}

/// `value` in quotes: a `\` or `"` after a `\`, and a control character as
/// `\u` with its decimal code and a `;`.
fn quoted(value: &str) -> String {
    let mut text = "\"".to_owned();
    for c in value.chars() {
        let code = u32::from(c);
        if c == '\\' || c == '"' {
            text.push('\\');
            text.push(c);
        } else if code < 32 || code == 127 {
            text.push_str(&format!("\\u{code};"));
        } else {
            text.push(c);
        }
    }
    text.push('"');
    text
}
