use crate::diagnostic::Diagnostic;
use crate::source::{SourceFile, Span};

use scanner::Scanner;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Keyword {
    Type,
    Impl,
    Let,
    Mut,
    Ref,
    Rec,
    Return,
    Import,
    Export,
    As,
    If,
    Else,
    For,
    In,
    While,
    Match,
    Extern,
    Unsafe,
    Dyn,
    Schema,
    This,
    Self_,
    Pub,
    Move,
    Copy,
    Const,
    Table,
    Trait,
    Where,
    /// `when Trait` starts a trait's section in a type's `impl` block
    /// (01 §05.04).
    When,
    From,
    Try,
    /// `value is pattern` (01 §05.03 "`is` expressions").
    Is,
    Parallel,
    /// `test "name" { … }` declares a test (05 §13.08).
    Test,
    /// Reserved: no rule uses it yet.
    Nominal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Symbol {
    At,
    Colon,
    Semicolon,
    Comma,
    LeftParen,
    RightParen,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Dot,
    /// `..`, a half-open range.
    DotDot,
    Ellipsis,
    Question,
    Pipeline,
    Pipe,
    FatArrow,
    Arrow,
    Assign,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Ampersand,
    AndAnd,
    OrOr,
    Underscore,
    /// `$`, the partial-application placeholder.
    Dollar,
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    PercentEqual,
    Caret,
    CaretEqual,
    AmpersandEqual,
    PipeEqual,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenKind {
    Identifier,
    Keyword(Keyword),
    IntegerLiteral {
        suffix: Option<String>,
        /// The literal's integer text when the source spells it otherwise:
        /// `48u8` for the byte literal `b'0'` (06 §15.16 "Byte literals").
        text: Option<String>,
    },
    FloatLiteral {
        suffix: Option<String>,
    },
    StringLiteral(String),
    /// A string literal with at least one part, `"{name} is here"` (06
    /// §15.16): its pieces in written order.
    InterpolatedString(Vec<StringPiece>),
    CharacterLiteral(String),
    BooleanLiteral(bool),
    Symbol(Symbol),
    Eof,
}

/// One piece of an interpolated string literal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StringPiece {
    /// Text, its escapes decoded.
    Text(String),
    /// A part: an expression, the span of the text inside its braces.
    Part(Span),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

/// A `//` or `/* … */` comment. The parser and the checker ignore it; the
/// formatter keeps it (06 §15.15).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Comment {
    pub span: Span,
    /// `/* … */`, which may nest; otherwise `//` to the end of its line.
    pub block: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    /// The comments in source order, outside every token.
    pub comments: Vec<Comment>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Whether `text` lexes as a keyword or a boolean literal rather than as an
/// identifier.
pub fn is_reserved_word(text: &str) -> bool {
    matches!(text, "true" | "false") || helpers::keyword(text).is_some()
}

pub fn lex(source: &SourceFile) -> LexOutput {
    Scanner::new(source).run()
}

/// The tokens of `span` of `source` alone, at their offsets in the file:
/// the expression inside a string literal's part (06 "String literals").
pub fn lex_span(source: &SourceFile, span: Span) -> LexOutput {
    Scanner::new(source).within(span).run()
}

mod helpers;
mod part_format;
#[cfg(test)]
use helpers::KEYWORDS;
pub use part_format::{part_format, FormatSpec, PartFormat};
mod scanner;

#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod tests;
