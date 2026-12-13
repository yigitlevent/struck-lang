use super::helpers::{digit_value, keyword};
use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
pub(super) struct Scanner<'a> {
    source: &'a SourceFile,
    pos: usize,
    /// Where the text to scan ends: the file's end, or a part's `}`.
    end: usize,
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    diagnostics: Vec<Diagnostic>,
}

impl<'a> Scanner<'a> {
    pub(super) fn new(source: &'a SourceFile) -> Self {
        Self {
            source,
            pos: 0,
            end: source.text().len(),
            tokens: Vec::new(),
            comments: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    pub(super) fn run(mut self) -> LexOutput {
        while self.pos < self.text().len() {
            let Some(ch) = self.current_char() else {
                break;
            };
            if ch.is_whitespace() {
                self.bump_char();
                continue;
            }
            if self.starts_with("//") {
                self.skip_line_comment();
                continue;
            }
            if self.starts_with("/*") {
                self.skip_block_comment();
                continue;
            }

            let start = self.pos;
            if ch == '.'
                && self
                    .source
                    .text()
                    .as_bytes()
                    .get(self.pos + 1)
                    .is_some_and(u8::is_ascii_digit)
            {
                self.pos += 1;
                self.error(
                    "L0012",
                    "a floating-point literal must have digits before the decimal point",
                    start,
                    self.pos,
                );
                continue;
            }
            match ch {
                'b' if self.text().as_bytes().get(self.pos + 1) == Some(&b'\'') => {
                    self.scan_byte(start)
                }
                'a'..='z' | 'A'..='Z' | '_' => self.scan_identifier(start),
                '0'..='9' => self.scan_number(start),
                '"' => self.scan_quoted(start, '"'),
                '\'' => self.scan_quoted(start, '\''),
                _ => {
                    if !self.scan_symbol(start) {
                        self.bump_char();
                        self.error("L0001", "unexpected character", start, self.pos);
                    }
                }
            }
        }

        let end = self.pos;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: self.span(end, end),
        });
        LexOutput {
            tokens: self.tokens,
            comments: self.comments,
            diagnostics: self.diagnostics,
        }
    }

    /// Scans only `span` of the source: the text inside a part's braces.
    pub(super) fn within(mut self, span: Span) -> Self {
        self.pos = span.start as usize;
        self.end = span.end as usize;
        self
    }

    /// The text to scan, up to `end`.
    fn text(&self) -> &'a str {
        &self.source.text()[..self.end]
    }

    pub(super) fn current_char(&self) -> Option<char> {
        self.text().get(self.pos..)?.chars().next()
    }

    pub(super) fn bump_char(&mut self) -> Option<char> {
        let ch = self.current_char()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    pub(super) fn starts_with(&self, text: &str) -> bool {
        self.text()[self.pos..].starts_with(text)
    }

    pub(super) fn span(&self, start: usize, end: usize) -> Span {
        Span {
            start: start as u32,
            end: end as u32,
        }
    }

    pub(super) fn emit(&mut self, kind: TokenKind, start: usize) {
        self.tokens.push(Token {
            kind,
            span: self.span(start, self.pos),
        });
    }

    pub(super) fn error(&mut self, code: &str, message: &str, start: usize, end: usize) {
        self.diagnostics.push(Diagnostic::error(
            code,
            message,
            self.source.range(self.span(start, end)),
        ));
    }

    pub(super) fn skip_line_comment(&mut self) {
        let start = self.pos;
        self.pos += 2;
        while let Some(ch) = self.current_char() {
            if ch == '\n' || ch == '\r' {
                break;
            }
            self.bump_char();
        }
        self.comments.push(Comment {
            span: self.span(start, self.pos),
            block: false,
        });
    }

    pub(super) fn skip_block_comment(&mut self) {
        let start = self.pos;
        self.pos += 2;
        let mut depth = 1u32;

        while self.pos < self.text().len() {
            if self.starts_with("/*") {
                depth += 1;
                self.pos += 2;
            } else if self.starts_with("*/") {
                depth -= 1;
                self.pos += 2;
                if depth == 0 {
                    self.comments.push(Comment {
                        span: self.span(start, self.pos),
                        block: true,
                    });
                    return;
                }
            } else {
                self.bump_char();
            }
        }

        self.error("L0002", "unterminated block comment", start, self.pos);
    }

    pub(super) fn scan_identifier(&mut self, start: usize) {
        self.pos += 1;
        while self.pos < self.text().len() {
            let byte = self.text().as_bytes()[self.pos];
            if byte.is_ascii_alphanumeric() || byte == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }

        let text = &self.text()[start..self.pos];
        if text.len() > 1 && text.starts_with('_') {
            self.reject_underscore_identifier(text, start);
        }
        let kind = if text == "_" {
            TokenKind::Symbol(Symbol::Underscore)
        } else if text == "true" {
            TokenKind::BooleanLiteral(true)
        } else if text == "false" {
            TokenKind::BooleanLiteral(false)
        } else if let Some(keyword) = keyword(text) {
            TokenKind::Keyword(keyword)
        } else {
            TokenKind::Identifier
        };
        self.emit(kind, start);
    }

    /// `_name` is not an identifier (06 §15.03 "`_` ignores"): `_` alone ignores a
    /// value, and an unused binding is removed or replaced with `_`.
    fn reject_underscore_identifier(&mut self, text: &str, start: usize) {
        self.error(
            "L0013",
            &format!("identifiers can't start with `_`: `{text}`"),
            start,
            self.pos,
        );
        let name = text.trim_start_matches('_');
        if name.starts_with(|c: char| c.is_ascii_alphabetic()) && keyword(name).is_none() {
            let range = self.source.range(self.span(start, self.pos));
            if let Some(diagnostic) = self.diagnostics.last_mut() {
                diagnostic.repairs.push(Repair {
                    label: format!("rename to `{name}`, or replace an unused binding with `_`"),
                    certainty: RepairCertainty::Suggested,
                    edits: vec![TextEdit {
                        range,
                        replacement: name.to_owned(),
                    }],
                });
            }
        }
    }

    pub(super) fn scan_number(&mut self, start: usize) {
        let bytes = self.text().as_bytes();
        let mut radix = 10;
        if bytes.get(self.pos) == Some(&b'0') {
            match bytes.get(self.pos + 1).copied() {
                Some(b'b' | b'B') => radix = 2,
                Some(b'o' | b'O') => radix = 8,
                Some(b'x' | b'X') => radix = 16,
                _ => {}
            }
        }

        let mut is_float = false;
        let mut digits_found = true;
        if radix != 10 {
            self.pos += 2;
            digits_found = self.scan_digit_sequence(radix);
            if !digits_found {
                self.error(
                    "L0003",
                    "expected digits after integer base prefix",
                    start,
                    self.pos,
                );
            }
        } else {
            self.scan_digit_sequence(10);
            // `0..n`: the integer ends before a range.
            let bytes = self.text().as_bytes();
            if bytes.get(self.pos) == Some(&b'.') && bytes.get(self.pos + 1) != Some(&b'.') {
                let dot_start = self.pos;
                self.pos += 1;
                if self
                    .source
                    .text()
                    .as_bytes()
                    .get(self.pos)
                    .is_some_and(u8::is_ascii_digit)
                {
                    is_float = true;
                    self.scan_digit_sequence(10);
                } else {
                    self.error(
                        "L0012",
                        "a floating-point literal must have digits after the decimal point",
                        dot_start,
                        self.pos,
                    );
                }
            }
            if matches!(self.text().as_bytes().get(self.pos), Some(b'e' | b'E')) {
                is_float = true;
                let exponent_start = self.pos;
                self.pos += 1;
                if matches!(self.text().as_bytes().get(self.pos), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
                if !self.scan_digit_sequence(10) {
                    self.error(
                        "L0004",
                        "expected digits in floating-point exponent",
                        exponent_start,
                        self.pos,
                    );
                }
            }
        }

        let suffix_start = self.pos;
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_alphanumeric() {
            self.pos += 1;
        }
        let suffix =
            (suffix_start < self.pos).then(|| self.text()[suffix_start..self.pos].to_owned());

        if let Some(suffix_text) = suffix.as_deref() {
            if !is_float && radix == 10 && matches!(suffix_text, "f32" | "f64") {
                is_float = true;
            }
            let valid = if is_float {
                matches!(suffix_text, "f32" | "f64")
            } else {
                matches!(
                    suffix_text,
                    "i8" | "i16"
                        | "i32"
                        | "i64"
                        | "i128"
                        | "u8"
                        | "u16"
                        | "u32"
                        | "u64"
                        | "u128"
                        | "isize"
                        | "usize"
                )
            };
            // An `f16` has no literal (06 §15.09.06).
            if suffix_text == "f16" {
                self.error(
                    "L0005",
                    "an `f16` has no literal: write `f16.fromLossy(1.5)`",
                    suffix_start,
                    self.pos,
                );
            } else if !valid {
                self.error(
                    "L0005",
                    "invalid numeric literal suffix",
                    suffix_start,
                    self.pos,
                );
            }
        }

        if !digits_found {
            return;
        }

        let kind = if is_float {
            TokenKind::FloatLiteral { suffix }
        } else {
            TokenKind::IntegerLiteral { suffix, text: None }
        };
        self.emit(kind, start);
    }

    pub(super) fn scan_digit_sequence(&mut self, radix: u32) -> bool {
        let bytes = self.text().as_bytes();
        let mut found = false;
        let mut previous_was_digit = false;

        while let Some(&byte) = bytes.get(self.pos) {
            if digit_value(byte).is_some_and(|value| value < radix) {
                found = true;
                previous_was_digit = true;
                self.pos += 1;
            } else if byte == b'_' {
                let separator_start = self.pos;
                while bytes.get(self.pos) == Some(&b'_') {
                    self.pos += 1;
                }
                let next_is_digit = bytes
                    .get(self.pos)
                    .and_then(|next| digit_value(*next))
                    .is_some_and(|value| value < radix);
                if !previous_was_digit || !next_is_digit || self.pos - separator_start != 1 {
                    self.error(
                        "L0006",
                        "numeric separators must occur between digits",
                        separator_start,
                        self.pos,
                    );
                }
                previous_was_digit = false;
            } else {
                break;
            }
        }

        found
    }

    /// After a literal left open at a line break: a `quote` that is the
    /// first thing on the next line, before `;`, `,`, `)` or the line's
    /// end, closes it late. It joins the literal's token with no second
    /// error, so the tokens after it are read as code.
    fn skip_late_close(&mut self, quote: char) {
        let text = &self.text()[self.pos..];
        let after_break = if text.starts_with("\r\n") { 2 } else { 1 };
        let rest = &text[after_break..];
        let indent = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let rest = &rest[indent..];
        let Some(next) = rest.strip_prefix(quote) else {
            return;
        };
        if next.is_empty() || next.starts_with([';', ',', ')', '\n', '\r']) {
            self.pos += after_break + indent + quote.len_utf8();
        }
    }

    pub(super) fn scan_quoted(&mut self, start: usize, quote: char) {
        self.pos += 1;
        let mut decoded = String::new();
        let mut pieces = Vec::new();
        let mut closed = false;
        // A line-break or escape error already explains a malformed literal.
        let mut already_reported = false;

        while let Some(ch) = self.current_char() {
            if ch == quote {
                self.pos += 1;
                closed = true;
                break;
            }
            if ch == '\n' || ch == '\r' {
                // The literal ends at the line break; reporting it as
                // unterminated too would say the same thing twice.
                self.error("L0007", "unescaped line break in literal", start, self.pos);
                closed = true;
                already_reported = true;
                self.skip_late_close(quote);
                break;
            }
            if ch == '\\' {
                match self.scan_escape() {
                    Some(decoded_char) => decoded.push(decoded_char),
                    None => already_reported = true,
                }
                continue;
            }
            if ch == '{' && quote == '"' {
                if let Some(part) = self.scan_part() {
                    if !decoded.is_empty() {
                        pieces.push(StringPiece::Text(std::mem::take(&mut decoded)));
                    }
                    pieces.push(StringPiece::Part(part));
                }
                continue;
            }
            decoded.push(ch);
            self.bump_char();
        }

        if !closed {
            self.error("L0008", "unterminated literal", start, self.pos);
            return;
        }

        if quote == '\'' && !already_reported && decoded.chars().count() != 1 {
            self.error(
                "L0009",
                "character literal must contain exactly one Unicode scalar",
                start,
                self.pos,
            );
        }

        let kind = if quote == '"' && !pieces.is_empty() {
            if !decoded.is_empty() {
                pieces.push(StringPiece::Text(decoded));
            }
            TokenKind::InterpolatedString(pieces)
        } else if quote == '"' {
            TokenKind::StringLiteral(decoded)
        } else {
            TokenKind::CharacterLiteral(decoded)
        };
        self.emit(kind, start);
    }

    /// A byte literal at the `b` of `b'x'` (06 §15.16 "Byte literals"): the `u8`
    /// code of one ASCII character, read as the integer literal `<code>u8`.
    fn scan_byte(&mut self, start: usize) {
        self.pos += 1;
        let errors = self.diagnostics.len();
        let tokens = self.tokens.len();
        self.scan_quoted(start, '\'');
        if self.tokens.len() == tokens {
            return;
        }
        let Some(TokenKind::CharacterLiteral(value)) = self.tokens.last().map(|token| &token.kind)
        else {
            return;
        };
        let code = value.chars().next().map_or(0, u32::from);
        let code = if code > 127 {
            if self.diagnostics.len() == errors {
                self.error(
                    "L0016",
                    "a byte literal holds one ASCII character: write a `u8` code for any other byte",
                    start,
                    self.pos,
                );
            }
            0
        } else {
            code
        };
        let token = self.tokens.last_mut().expect("the literal was just pushed");
        token.kind = TokenKind::IntegerLiteral {
            suffix: Some("u8".to_owned()),
            text: Some(format!("{code}u8")),
        };
    }

    /// A part of a string literal at the `{` under the cursor (06 "String
    /// literals"): the span of the expression inside the braces, with the
    /// cursor after the `}` that matches the `{`. `None` after an error: a
    /// `{` with no `}` before the literal ends is kept as text.
    fn scan_part(&mut self) -> Option<Span> {
        let open = self.pos;
        let text = self.text();
        let end = part_end(text, open + 1);
        if text.as_bytes().get(end) != Some(&b'}') {
            let mut diagnostic = Diagnostic::error(
                "L0014",
                "this `{` starts a part of the string, but no `}` closes it before the literal ends; write `\\{` for a brace",
                self.source.range(self.span(open, end)),
            );
            diagnostic.repairs.push(Repair {
                label: "write the brace as `\\{`".to_owned(),
                certainty: RepairCertainty::Suggested,
                edits: vec![TextEdit {
                    range: self.source.range(self.span(open, open + 1)),
                    replacement: "\\{".to_owned(),
                }],
            });
            self.diagnostics.push(diagnostic);
            self.pos = open + 1;
            return None;
        }
        self.pos = end + 1;
        Some(self.span(open + 1, end))
    }

    pub(super) fn scan_escape(&mut self) -> Option<char> {
        let escape_start = self.pos;
        self.pos += 1;
        let escape_kind = self.bump_char();
        let decoded = match escape_kind {
            Some('\\') => Some('\\'),
            Some('"') => Some('"'),
            Some('\'') => Some('\''),
            Some('n') => Some('\n'),
            Some('r') => Some('\r'),
            Some('t') => Some('\t'),
            Some('0') => Some('\0'),
            Some('{') => Some('{'),
            Some('u') => return self.scan_unicode_escape(escape_start),
            _ => None,
        };

        decoded.or_else(|| {
            self.error("L0010", "invalid escape sequence", escape_start, self.pos);
            None
        })
    }

    pub(super) fn scan_unicode_escape(&mut self, escape_start: usize) -> Option<char> {
        if self.current_char() != Some('{') {
            self.error(
                "L0011",
                "expected `{` after Unicode escape marker",
                escape_start,
                self.pos,
            );
            return None;
        }
        self.pos += 1;
        let digits_start = self.pos;
        let mut value = 0u32;
        let mut digit_count = 0usize;

        while let Some(byte) = self.text().as_bytes().get(self.pos).copied() {
            if let Some(digit) = digit_value(byte).filter(|digit| *digit < 16) {
                let Some(next_value) = value
                    .checked_mul(16)
                    .and_then(|value| value.checked_add(digit))
                else {
                    self.pos += 1;
                    self.error(
                        "L0011",
                        "Unicode escape is outside the supported scalar range",
                        escape_start,
                        self.pos,
                    );
                    return None;
                };
                value = next_value;
                digit_count += 1;
                self.pos += 1;
            } else {
                break;
            }
        }

        if digit_count == 0 || self.current_char() != Some('}') {
            if self.current_char() == Some('}') {
                self.pos += 1;
            }
            self.error(
                "L0011",
                "Unicode escape must contain hexadecimal digits and a closing brace",
                escape_start,
                self.pos.max(digits_start),
            );
            return None;
        }
        self.pos += 1;
        match char::from_u32(value) {
            Some(ch) => Some(ch),
            None => {
                self.error(
                    "L0011",
                    "Unicode escape does not denote a Unicode scalar",
                    escape_start,
                    self.pos,
                );
                None
            }
        }
    }

    pub(super) fn scan_symbol(&mut self, start: usize) -> bool {
        const SYMBOLS: &[(&str, Symbol)] = &[
            ("...", Symbol::Ellipsis),
            ("..", Symbol::DotDot),
            ("|>", Symbol::Pipeline),
            ("=>", Symbol::FatArrow),
            ("->", Symbol::Arrow),
            ("==", Symbol::Equal),
            ("!=", Symbol::NotEqual),
            ("<=", Symbol::LessEqual),
            (">=", Symbol::GreaterEqual),
            ("+=", Symbol::PlusEqual),
            ("-=", Symbol::MinusEqual),
            ("*=", Symbol::StarEqual),
            ("/=", Symbol::SlashEqual),
            ("%=", Symbol::PercentEqual),
            ("^=", Symbol::CaretEqual),
            ("&=", Symbol::AmpersandEqual),
            ("|=", Symbol::PipeEqual),
            ("&&", Symbol::AndAnd),
            ("||", Symbol::OrOr),
            ("@", Symbol::At),
            ("$", Symbol::Dollar),
            (":", Symbol::Colon),
            (";", Symbol::Semicolon),
            (",", Symbol::Comma),
            ("(", Symbol::LeftParen),
            (")", Symbol::RightParen),
            ("{", Symbol::LeftBrace),
            ("}", Symbol::RightBrace),
            ("[", Symbol::LeftBracket),
            ("]", Symbol::RightBracket),
            (".", Symbol::Dot),
            ("?", Symbol::Question),
            ("|", Symbol::Pipe),
            ("=", Symbol::Assign),
            ("<", Symbol::Less),
            (">", Symbol::Greater),
            ("+", Symbol::Plus),
            ("-", Symbol::Minus),
            ("*", Symbol::Star),
            ("/", Symbol::Slash),
            ("%", Symbol::Percent),
            ("!", Symbol::Bang),
            ("&", Symbol::Ampersand),
            ("^", Symbol::Caret),
        ];

        for (text, symbol) in SYMBOLS {
            if self.starts_with(text) {
                self.pos += text.len();
                self.emit(TokenKind::Symbol(*symbol), start);
                return true;
            }
        }
        false
    }
}

/// Where the part whose text starts at `start` ends: the `}` that matches
/// its `{`, or the `"` or line break that ends the literal first. A
/// character literal's brace (`'}'`) counts for nothing.
fn part_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'"' | b'\n' | b'\r' => return at,
            b'{' => depth += 1,
            b'}' if depth == 0 => return at,
            b'}' => depth -= 1,
            b'\'' => {
                let close = bytes[at + 1..]
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(index, &byte)| byte == b'\'' && bytes[at + index] != b'\\')
                    .map(|(index, _)| index);
                match close {
                    Some(index) if index <= 11 => at += index + 1,
                    _ => {}
                }
            }
            _ => {}
        }
        at += 1;
    }
    text.len()
}
