use crate::ast::*;
use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::lexer::{lex, Keyword, LexOutput, StringPiece, Symbol, Token, TokenKind};
use crate::source::{SourceFile, Span};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParseOutput {
    pub module: Module,
    pub diagnostics: Vec<Diagnostic>,
}

#[cfg(test)]
thread_local! {
    /// How many files this thread has parsed, so tests can see reuse.
    pub(crate) static PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn parse(source: &SourceFile) -> ParseOutput {
    #[cfg(test)]
    PARSE_COUNT.with(|count| count.set(count.get() + 1));
    let lexical = lex(source);
    Parser::new(source, lexical).parse_module()
}

/// Parses `text` as exactly one type expression, as a request names a type
/// (`layout.inspect`'s `"Pair<i32, f64>"`); `None` if it is not one.
pub fn parse_type_text(text: &str) -> Option<TypeExpression> {
    let source = SourceFile::new("<type>", text).ok()?;
    let lexical = lex(&source);
    if !lexical.diagnostics.is_empty() {
        return None;
    }
    let mut parser = Parser::new(&source, lexical);
    parser.unsized_head = true;
    let ty = parser.parse_type_expression()?;
    (parser.at_eof() && parser.diagnostics.is_empty()).then_some(ty)
}

struct Parser<'a> {
    source: &'a SourceFile,
    tokens: Vec<Token>,
    position: usize,
    diagnostics: Vec<Diagnostic>,
    /// The next unused node id.
    next_id: u32,
    /// How many levels deep the construct being parsed is; see
    /// [`MAX_NESTING`].
    depth: usize,
    /// Whether this file already has its `P0010`.
    reported_too_deep: bool,
    /// How many `test` declarations came before, for the next one's name.
    tests: u32,
    /// Whether the next type parsed keeps a bare `str` or `Slice<T>`
    /// unsized: a parameter's type, an impl's target, a bound or an
    /// associated type. Elsewhere they are views (02 §06.01.07).
    unsized_head: bool,
    /// The type being read is a `where` predicate's subject, which names a
    /// type parameter, so `T: Copy` is never read as a package's type.
    bound_head: bool,
    /// Whether the next type parsed is a parameter's, whose `&` the
    /// parameter reports once (02 §06.01.06).
    parameter_head: bool,
    /// Whether the type arguments being parsed are a `View`'s or a
    /// `ViewMut`'s, whose argument is the viewed type itself.
    viewed_argument: bool,
    /// The impls of the `when` sections of the block being parsed, added
    /// after it (01 §05.04).
    sections: Vec<Declaration>,
    /// The field shorthand argument being parsed, if any (06 §15.08
    /// "Field shorthand").
    shorthand: Option<Shorthand>,
    /// The `$` of each `match ($)` that no pipeline stage has taken yet;
    /// those left when the module ends are `P0032` (06 §15.08 "Pipelines").
    match_stages: Vec<Span>,
    /// Set before a function body whose result is a value: its block
    /// takes it, so a value left bare before its `}` is P0033 (06 §15.03
    /// rule 6).
    body_returns: bool,
    /// Whether the statement being parsed is directly in such a body.
    statement_returns: bool,
}

/// A call argument that starts with `.field`: a lambda of one parameter,
/// which each `.field` in it reads (06 §15.08 "Field shorthand").
struct Shorthand {
    /// Where each `.field` that reads the parameter starts.
    dots: Vec<u32>,
}

/// The parameter of a field shorthand's lambda: a name no source can write.
pub const SHORTHAND_PARAMETER: &str = "$";

/// How deeply code may nest. Every pass walks the syntax tree recursively,
/// so the limit keeps any source from exhausting the stack. Each expression,
/// block, pattern, prefix operator and each operator or postfix in a chain
/// counts one level, as does each `&` in a type.
pub const MAX_NESTING: usize = 256;

enum ParsedStatement {
    Statement(Statement),
    Tail(Expression),
    /// `let <pattern> = <value> else <block>;`, which takes the rest of
    /// its block (06 §15.10 "Let-else").
    LetElse(LetElse),
}

/// A let-else statement before the rest of its block joins it.
struct LetElse {
    pattern: Pattern,
    value: Expression,
    otherwise: Block,
    /// Where the `else` keyword is: the `_` arm's pattern.
    else_span: Span,
    span: Span,
}

mod block;
mod expressions;
mod lexer_util;
mod methods;
mod nesting;
pub use nesting::nesting_diagnostics;
mod records;

#[cfg(test)]
mod tests;
