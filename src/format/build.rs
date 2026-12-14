//! The builder: it walks the tree and the tokens together, in source order,
//! and makes the document (06 §15.15).

use super::doc::{render, Doc, INDENT};
use super::roles::{Role, Roles};
use crate::lexer::{Comment, Keyword, Symbol, Token, TokenKind};
use crate::source::Span;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Last {
    /// At the start of a line, or after a break the document decides.
    Start,
    Token(usize),
    /// After a `/* … */` on the code's line.
    Comment,
}

pub(super) struct Builder<'a> {
    pub(super) text: &'a str,
    pub(super) tokens: &'a [Token],
    comments: &'a [Comment],
    pub(super) roles: Roles,
    next_comment: usize,
    pub(super) cursor: usize,
    pub(super) last: Last,
    /// Where the last token or comment printed ends in the source.
    last_end: u32,
    /// How many indents deep the document being built is.
    pub(super) depth: usize,
    /// The condition or `for` header part being printed, whose operator
    /// chains stay on their line (06 §15.15.01 "Width").
    pub(super) condition: Option<Span>,
}

/// One line-level item of a block or a body: its comments, and its text
/// printed at the block's indent.
pub(super) struct Piece {
    pub(super) lead: Vec<Doc>,
    /// The author left a blank line before it.
    pub(super) blank_before: bool,
    pub(super) body: String,
    pub(super) trail: Vec<Doc>,
    /// The sort key of an import.
    pub(super) import: Option<Vec<String>>,
}

impl Piece {
    pub(super) fn multi(&self) -> bool {
        self.body.contains('\n')
    }
}

/// How a list of pieces keeps the blank lines the author wrote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Blanks {
    /// One blank line the author wrote between one-line items is kept.
    Kept,
    /// One-line items have none between them.
    None,
    /// Fields and members: a blank line goes only around one with a body
    /// over several lines; attributes and `where` clauses don't count.
    Members,
}

impl<'a> Builder<'a> {
    pub(super) fn new(
        text: &'a str,
        tokens: &'a [Token],
        comments: &'a [Comment],
        roles: Roles,
    ) -> Self {
        Self {
            text,
            tokens,
            comments,
            roles,
            next_comment: 0,
            cursor: 0,
            last: Last::Start,
            last_end: 0,
            depth: 0,
            condition: None,
        }
    }

    pub(super) fn token_text(&self, at: usize) -> &'a str {
        let span = self.tokens[at].span;
        &self.text[span.start as usize..span.end as usize]
    }

    pub(super) fn symbol(&self, at: usize) -> Option<Symbol> {
        match self.tokens.get(at)?.kind {
            TokenKind::Symbol(symbol) => Some(symbol),
            _ => None,
        }
    }

    pub(super) fn is(&self, at: usize, symbol: Symbol) -> bool {
        self.symbol(at) == Some(symbol)
    }

    pub(super) fn is_keyword(&self, at: usize, keyword: Keyword) -> bool {
        self.tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Keyword(keyword))
    }

    /// The first token that starts at or after `position`.
    pub(super) fn first(&self, position: u32) -> usize {
        self.tokens
            .partition_point(|token| token.span.start < position)
    }

    /// The tokens inside `span`, as a half-open range.
    pub(super) fn range(&self, span: Span) -> (usize, usize) {
        (self.first(span.start), self.first(span.end))
    }

    fn start_of(&self, at: usize) -> u32 {
        self.tokens
            .get(at)
            .map_or(self.text.len() as u32, |token| token.span.start)
    }

    fn newlines(&self, from: u32, to: u32) -> usize {
        if from >= to {
            return 0;
        }
        self.text[from as usize..to as usize]
            .bytes()
            .filter(|&byte| byte == b'\n')
            .count()
    }

    fn comment_text(&self, comment: Comment) -> String {
        self.text[comment.span.start as usize..comment.span.end as usize]
            .trim_end()
            .to_owned()
    }

    /// The bracket that closes the one at `open`, counting `(`, `[`, `{`
    /// and the `<` of type arguments.
    pub(super) fn matching(&self, open: usize) -> usize {
        let mut depth = 0usize;
        for at in open..self.tokens.len() {
            match self.symbol(at) {
                Some(Symbol::LeftParen | Symbol::LeftBracket | Symbol::LeftBrace) => depth += 1,
                Some(Symbol::Less) if self.generic(at, Symbol::Less) => depth += 1,
                Some(Symbol::RightParen | Symbol::RightBracket | Symbol::RightBrace) => depth -= 1,
                Some(Symbol::Greater) if self.generic(at, Symbol::Greater) => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return at;
            }
        }
        self.tokens.len()
    }

    /// Prints the token at `at`, after the comments before it.
    pub(super) fn emit(&mut self, at: usize, out: &mut Vec<Doc>) {
        let token = &self.tokens[at];
        self.comments_before(token.span.start, out);
        let space = match self.last {
            Last::Start => false,
            Last::Token(previous) => self.space(previous, at),
            Last::Comment => !matches!(
                self.symbol(at),
                Some(Symbol::RightParen | Symbol::RightBracket | Symbol::Comma | Symbol::Semicolon)
            ),
        };
        if space {
            out.push(Doc::Text(" ".to_owned()));
        }
        out.push(Doc::Text(self.token_text(at).to_owned()));
        self.last = Last::Token(at);
        self.last_end = token.span.end;
        self.cursor = at + 1;
    }

    /// Prints every token before `end` not yet printed, flat.
    pub(super) fn to(&mut self, end: usize, out: &mut Vec<Doc>) {
        while self.cursor < end && self.cursor < self.tokens.len() {
            if self.roles.skip[self.cursor] {
                self.last_end = self.tokens[self.cursor].span.end;
                self.cursor += 1;
                continue;
            }
            self.emit(self.cursor, out);
        }
    }

    /// Leaves out the token at `at` without printing it.
    pub(super) fn drop_token(&mut self, at: usize) {
        self.last_end = self.tokens[at].span.end;
        self.cursor = at + 1;
    }

    /// A break the document decides: no space follows it. A comment after
    /// the code on the line before it stays on that line.
    pub(super) fn line(&mut self, doc: Doc, out: &mut Vec<Doc>) {
        if self.last != Last::Start {
            let trail = self.trail();
            let ends_line = matches!(trail.last(), Some(Doc::Trail(_)));
            out.extend(trail);
            if ends_line {
                out.push(Doc::Hard);
            }
        }
        out.push(doc);
        self.last = Last::Start;
    }

    pub(super) fn indented(&mut self, build: impl FnOnce(&mut Self, &mut Vec<Doc>)) -> Doc {
        self.depth += 1;
        let mut docs = Vec::new();
        build(self, &mut docs);
        self.depth -= 1;
        Doc::indent(docs)
    }

    /// The comments before `position` that are inside a line of code.
    fn comments_before(&mut self, position: u32, out: &mut Vec<Doc>) {
        // A comment inside a line of code breaks it: the rest continues
        // indented once (06 §15.15 "Comments").
        let continuation = self.last != Last::Start;
        let hard = || {
            if continuation {
                Doc::indent(vec![Doc::Hard])
            } else {
                Doc::Hard
            }
        };
        while let Some(&comment) = self.comments.get(self.next_comment) {
            if comment.span.start >= position {
                break;
            }
            self.next_comment += 1;
            let text = self.comment_text(comment);
            let on_code_line =
                self.last != Last::Start && self.newlines(self.last_end, comment.span.start) == 0;
            let code_follows = self.newlines(comment.span.end, position) == 0;
            if on_code_line {
                if comment.block {
                    out.push(Doc::Text(format!(" {text}")));
                    self.last = Last::Comment;
                } else {
                    out.push(Doc::Trail(format!(" {text}")));
                    out.push(hard());
                    self.last = Last::Start;
                }
            } else {
                if self.last != Last::Start {
                    out.push(hard());
                }
                out.push(Doc::Text(text));
                if comment.block && code_follows {
                    self.last = Last::Comment;
                } else {
                    out.push(hard());
                    self.last = Last::Start;
                }
            }
            self.last_end = comment.span.end;
        }
    }

    /// Whether any comment starts inside `span`.
    pub(super) fn has_comment_in(&self, span: Span) -> bool {
        self.comments[self.next_comment..]
            .iter()
            .any(|comment| comment.span.start >= span.start && comment.span.start < span.end)
    }

    /// The comments on their own lines before the token at `before`: each
    /// with its line break, and a blank line after it if the author left one.
    pub(super) fn lead(&mut self, before: usize) -> (Vec<Doc>, bool) {
        let limit = self.start_of(before);
        self.lead_until(limit)
    }

    fn lead_until(&mut self, limit: u32) -> (Vec<Doc>, bool) {
        let mut docs = Vec::new();
        let mut blank_before = false;
        let mut first = true;
        while let Some(&comment) = self.comments.get(self.next_comment) {
            if comment.span.start >= limit {
                break;
            }
            if first {
                blank_before = self.newlines(self.last_end, comment.span.start) >= 2;
                first = false;
            }
            self.next_comment += 1;
            docs.push(Doc::Text(self.comment_text(comment)));
            docs.push(Doc::Hard);
            let next = self
                .comments
                .get(self.next_comment)
                .map_or(limit, |next| next.span.start.min(limit));
            if self.newlines(comment.span.end, next) >= 2 {
                docs.push(Doc::Blank);
            }
            self.last_end = comment.span.end;
        }
        if first {
            blank_before = self.newlines(self.last_end, limit) >= 2;
        }
        (docs, blank_before)
    }

    /// The comments at the top of the file that a blank line separates
    /// from its first declaration: they stay first when imports are sorted.
    pub(super) fn head(&mut self) -> Vec<Doc> {
        let limit = self.start_of(self.cursor);
        let before: Vec<Comment> = self.comments[self.next_comment..]
            .iter()
            .take_while(|comment| comment.span.start < limit)
            .copied()
            .collect();
        let mut taken = 0;
        for (index, comment) in before.iter().enumerate() {
            let next = before.get(index + 1).map_or(limit, |next| next.span.start);
            if self.newlines(comment.span.end, next) >= 2 {
                taken = index + 1;
            }
        }
        if taken == 0 {
            return Vec::new();
        }
        let end = before[taken - 1].span.start + 1;
        let (mut docs, _) = self.lead_until(end);
        docs.push(Doc::Blank);
        docs
    }

    /// The comments after the code on its last line.
    pub(super) fn trail(&mut self) -> Vec<Doc> {
        let limit = self.start_of(self.cursor);
        let mut docs = Vec::new();
        while let Some(&comment) = self.comments.get(self.next_comment) {
            if comment.span.start >= limit || self.newlines(self.last_end, comment.span.start) > 0 {
                break;
            }
            self.next_comment += 1;
            let text = self.comment_text(comment);
            self.last_end = comment.span.end;
            if comment.block {
                docs.push(Doc::Text(format!(" {text}")));
            } else {
                docs.push(Doc::Trail(format!(" {text}")));
                break;
            }
        }
        docs
    }

    /// The comments left before the token at `before`, each on its own
    /// line: those at the end of a block.
    pub(super) fn end_comments(&mut self, before: usize, out: &mut Vec<Doc>) {
        let (lead, blank_before) = self.lead(before);
        if lead.is_empty() {
            return;
        }
        out.push(Doc::Hard);
        if blank_before {
            out.push(Doc::Blank);
        }
        let mut lead = lead;
        while matches!(lead.last(), Some(Doc::Hard | Doc::Blank)) {
            lead.pop();
        }
        out.extend(lead);
        self.last = Last::Start;
    }

    /// Builds one piece: its comments, then `build`, then every token
    /// before `end`, printed at this depth.
    pub(super) fn piece(
        &mut self,
        end: usize,
        build: impl FnOnce(&mut Self, &mut Vec<Doc>),
    ) -> Piece {
        let (lead, blank_before) = self.lead(self.cursor);
        self.last = Last::Start;
        let mut docs = Vec::new();
        build(self, &mut docs);
        self.to(end, &mut docs);
        let indent = self.depth * INDENT;
        let rendered = render(&docs, indent);
        let body = rendered
            .strip_prefix(&" ".repeat(indent))
            .unwrap_or(&rendered)
            .to_owned();
        let trail = self.trail();
        Piece {
            lead,
            blank_before,
            body,
            trail,
            import: None,
        }
    }

    /// Where each item's tokens end, given the items' spans: a `;` after
    /// an item is its own; any other token between two items starts the
    /// next (an `export`, an attribute, `parallel`).
    pub(super) fn ends(&self, spans: &[Span], region_end: usize) -> Vec<usize> {
        let mut ends = Vec::with_capacity(spans.len());
        for (index, span) in spans.iter().enumerate() {
            let Some(next) = spans.get(index + 1) else {
                ends.push(region_end);
                break;
            };
            let next_start = self.first(next.start);
            let mut end = self.first(span.end).min(next_start);
            while end < next_start && self.is(end, Symbol::Semicolon) {
                end += 1;
            }
            ends.push(end);
        }
        ends
    }

    /// The pieces, one per line, with the blank lines 06 §15.15 asks
    /// for between them.
    pub(super) fn join(pieces: Vec<Piece>, blanks: Blanks) -> Vec<Doc> {
        let mut out = Vec::new();
        let multi = |piece: &Piece| match blanks {
            Blanks::Members => piece.multi() && piece.body.ends_with('}'),
            Blanks::Kept | Blanks::None => piece.multi(),
        };
        let mut previous_multi = false;
        for (index, piece) in pieces.into_iter().enumerate() {
            if index > 0 {
                out.push(Doc::Hard);
                let author = blanks == Blanks::Kept && piece.blank_before;
                if previous_multi || multi(&piece) || author {
                    out.push(Doc::Blank);
                }
            }
            previous_multi = multi(&piece);
            out.extend(piece.lead);
            out.push(Doc::Text(piece.body));
            out.extend(piece.trail);
        }
        out
    }

    /// Whether a space goes between the tokens at `previous` and `next`.
    pub(super) fn space(&self, previous: usize, next: usize) -> bool {
        let wanted = self.wanted_space(previous, next);
        wanted || self.would_join(previous, next)
    }

    fn generic(&self, at: usize, symbol: Symbol) -> bool {
        self.is(at, symbol) && !matches!(self.roles.role[at], Role::Binary | Role::Joined)
    }

    fn unary(&self, at: usize) -> bool {
        let role = self.roles.role[at];
        match self.symbol(at) {
            Some(Symbol::Plus) => role == Role::UnaryPlus,
            Some(
                Symbol::Minus | Symbol::Star | Symbol::Ampersand | Symbol::AndAnd | Symbol::Bang,
            ) => role != Role::Binary,
            _ => false,
        }
    }

    /// An identifier, a literal, `this`, `Self`, `$` or `_`: what a call's
    /// `(` follows directly.
    fn word(&self, at: usize) -> bool {
        matches!(
            &self.tokens[at].kind,
            TokenKind::Identifier
                | TokenKind::IntegerLiteral { .. }
                | TokenKind::FloatLiteral { .. }
                | TokenKind::StringLiteral(_)
                | TokenKind::InterpolatedString(_)
                | TokenKind::CharacterLiteral(_)
                | TokenKind::BooleanLiteral(_)
                | TokenKind::Keyword(Keyword::This | Keyword::Self_)
                | TokenKind::Symbol(Symbol::Dollar | Symbol::Underscore)
        )
    }

    fn wanted_space(&self, previous: usize, next: usize) -> bool {
        use Symbol::*;
        let next_symbol = self.symbol(next);
        let previous_symbol = self.symbol(previous);
        if self.roles.role[next] == Role::Joined {
            return false;
        }
        if matches!(
            next_symbol,
            Some(RightParen | RightBracket | Comma | Semicolon | DotDot)
        ) {
            return false;
        }
        // A `.` after a value reads a member; any other begins a variant
        // or a field shorthand, `.None` or `.mass` (01 §05.03 "Cheap
        // variants"), and is spaced as a word.
        if next_symbol == Some(Dot)
            && (self.word(previous)
                || matches!(previous_symbol, Some(RightParen | RightBracket))
                || self.generic(previous, Greater))
        {
            return false;
        }
        if matches!(
            previous_symbol,
            Some(LeftParen | LeftBracket | Dot | DotDot | Ellipsis | At)
        ) {
            return false;
        }
        if self.unary(previous) {
            return false;
        }
        if self.generic(previous, Less) || self.generic(next, Less) || self.generic(next, Greater) {
            return false;
        }
        if next_symbol == Some(Colon) {
            return self.roles.role[next] == Role::Ternary;
        }
        if previous_symbol == Some(Colon) {
            return self.roles.role[previous] != Role::PathColon && next_symbol != Some(Colon);
        }
        if matches!(next_symbol, Some(LeftParen | LeftBracket)) {
            let member = previous > 0 && self.symbol(previous - 1) == Some(Dot);
            // `let from(`: the keyword `from` named as a function.
            let declared = self.is_keyword(previous, Keyword::From)
                && previous > 0
                && (self.is_keyword(previous - 1, Keyword::Let)
                    || self.is_keyword(previous - 1, Keyword::Rec));
            let tight = self.word(previous)
                || declared
                || member
                || matches!(previous_symbol, Some(RightParen | RightBracket))
                || self.generic(previous, Greater);
            return !tight;
        }
        if previous_symbol == Some(LeftBrace) {
            return next_symbol != Some(RightBrace);
        }
        true
    }

    /// Whether the two tokens, written together, would read as other tokens.
    fn would_join(&self, previous: usize, next: usize) -> bool {
        let before = self.token_text(previous);
        let after = self.token_text(next);
        let (Some(last), Some(first)) = (before.chars().last(), after.chars().next()) else {
            return false;
        };
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if word(last) && word(first) {
            return true;
        }
        const JOINED: [&str; 21] = [
            "..", "|>", "=>", "->", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=",
            "%=", "^=", "&=", "|=", "//", "/*", "*/",
        ];
        let pair: String = [last, first].iter().collect();
        JOINED.contains(&pair.as_str())
    }
}
