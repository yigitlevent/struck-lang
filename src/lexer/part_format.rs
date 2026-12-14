//! A part's format, `{value:>9.2}` (06 §15.09.05): the text after the part's
//! last colon outside brackets, when no `?` outside brackets comes before
//! it, so a `?:` keeps its colon. A colon of a `::`, as in `Math.e::<f64>()`,
//! is no format's.

use super::{lex_span, Symbol, TokenKind};
use crate::source::{SourceFile, Span};

/// A part split at its format's colon.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PartFormat {
    /// The expression's text, before the colon.
    pub expression: Span,
    /// The format's text, after the colon.
    pub format: Span,
    /// What the format says, or `None` when it isn't one.
    pub spec: Option<FormatSpec>,
}

/// An alignment, a width and a number of decimals, each written as digits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormatSpec {
    /// `<`: the text first, then the spaces. Otherwise the spaces first.
    pub left: bool,
    pub width: Option<String>,
    pub decimals: Option<String>,
}

/// The format of the part whose inner text is `part`, or `None` when the
/// part has no colon of its own.
pub fn part_format(source: &SourceFile, part: Span) -> Option<PartFormat> {
    let lexed = lex_span(source, part);
    let mut depth = 0usize;
    let mut colon = None;
    for token in &lexed.tokens {
        let TokenKind::Symbol(symbol) = token.kind else {
            continue;
        };
        match symbol {
            Symbol::LeftParen | Symbol::LeftBracket | Symbol::LeftBrace => depth += 1,
            Symbol::RightParen | Symbol::RightBracket | Symbol::RightBrace => {
                depth = depth.saturating_sub(1);
            }
            Symbol::Question if depth == 0 => return None,
            Symbol::Colon if depth == 0 => colon = Some(token.span),
            _ => {}
        }
    }
    let colon = colon?;
    let pair = |at: u32| {
        lexed.tokens.iter().any(|token| {
            token.kind == TokenKind::Symbol(Symbol::Colon)
                && (token.span.end == at || token.span.start == at)
                && token.span != colon
        })
    };
    if pair(colon.start) || pair(colon.end) {
        return None;
    }
    let format = Span {
        start: colon.end,
        end: part.end,
    };
    Some(PartFormat {
        expression: Span {
            start: part.start,
            end: colon.start,
        },
        format,
        spec: source.slice(format).and_then(format_spec),
    })
}

/// `[<>]? digits? (. digits)?`, with a width or decimals, and a width after
/// an alignment.
fn format_spec(text: &str) -> Option<FormatSpec> {
    let (align, rest) = match text.as_bytes().first() {
        Some(b'<') => (Some(true), &text[1..]),
        Some(b'>') => (Some(false), &text[1..]),
        _ => (None, text),
    };
    let (width, decimals) = match rest.split_once('.') {
        Some((width, decimals)) => (width, Some(decimals)),
        None => (rest, None),
    };
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let width = (!width.is_empty()).then_some(width);
    if width.is_some_and(|width| !digits(width))
        || decimals.is_some_and(|decimals| !digits(decimals))
        || (width.is_none() && decimals.is_none())
        || (align.is_some() && width.is_none())
    {
        return None;
    }
    Some(FormatSpec {
        left: align == Some(true),
        width: width.map(str::to_owned),
        decimals: decimals.map(str::to_owned),
    })
}
