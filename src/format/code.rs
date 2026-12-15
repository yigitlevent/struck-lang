//! Blocks, statements and expressions (06 §15.15).

use super::build::{Blanks, Builder};
use super::doc::{render, Arm, Doc, Fit};
use crate::ast::*;
use crate::lexer::{Keyword, Symbol, TokenKind};
use crate::source::Span;

/// What a one-line block holds.
enum Content<'t> {
    Statement(&'t Statement),
    Tail(&'t Expression),
}

fn statement_span(statement: &Statement) -> Span {
    match statement {
        Statement::Binding(binding) => binding.span,
        Statement::Function(function) => function.span,
        Statement::ForC(statement) => statement.span,
        Statement::Return { span, .. }
        | Statement::Assignment { span, .. }
        | Statement::CompoundAssignment { span, .. }
        | Statement::Expression { span, .. }
        | Statement::Unsafe { span, .. }
        | Statement::If { span, .. }
        | Statement::ForEach { span, .. }
        | Statement::Destructure { span, .. }
        | Statement::While { span, .. } => *span,
    }
}

/// The `if` an `else` block holds and nothing else (06 §15.10).
enum ElseIf<'a> {
    Statement(&'a Statement),
    Value(&'a Expression),
}

fn else_if(block: &Block) -> Option<ElseIf<'_>> {
    match (block.statements.as_slice(), &block.tail) {
        ([inner @ Statement::If { .. }], None) => Some(ElseIf::Statement(inner)),
        ([], Some(tail))
            if matches!(tail.kind, ExpressionKind::If { .. }) && tail.span == block.span =>
        {
            Some(ElseIf::Value(tail))
        }
        _ => None,
    }
}

/// The one statement or value of a block that may print on one line.
fn single(block: &Block) -> Option<Content<'_>> {
    match (block.statements.as_slice(), &block.tail) {
        ([Statement::Expression { expression, .. }], None) if let_else(expression).is_some() => {
            None
        }
        ([statement], None) => Some(Content::Statement(statement)),
        ([], Some(tail)) if let_else(tail).is_some() => None,
        ([], Some(tail)) => Some(Content::Tail(tail)),
        _ => None,
    }
}

/// A `match` the parser made from `let <pattern> = <value> else <block>;`
/// (06 §15.10 "Let-else"): its value and arms.
fn let_else(expression: &Expression) -> Option<(&Expression, &[MatchArm])> {
    match &expression.kind {
        ExpressionKind::Match { scrutinee, arms }
            if arms.len() == 2 && arms.iter().all(|arm| arm.from_let_else) =>
        {
            Some((scrutinee, arms))
        }
        _ => None,
    }
}

/// What a block prints, one line each, in order.
enum Item<'t> {
    Statement(&'t Statement),
    /// A let-else statement as written; the statements after it follow.
    LetElse(&'t Expression),
    Tail(&'t Expression),
}

impl Item<'_> {
    fn span(&self) -> Span {
        match self {
            Item::Statement(statement) => statement_span(statement),
            Item::LetElse(expression) | Item::Tail(expression) => expression.span,
        }
    }
}

/// A block's statements and value as written: a let-else's `match`
/// becomes its statement, then the rest of the block it took.
fn items<'t>(block: &'t Block, out: &mut Vec<Item<'t>>) {
    for statement in &block.statements {
        match statement {
            Statement::Expression { expression, .. } => match let_else(expression) {
                Some((_, arms)) => {
                    out.push(Item::LetElse(expression));
                    items(&arms[0].block, out);
                }
                None => out.push(Item::Statement(statement)),
            },
            _ => out.push(Item::Statement(statement)),
        }
    }
    if let Some(tail) = &block.tail {
        match let_else(tail) {
            Some((_, arms)) => {
                out.push(Item::LetElse(tail));
                items(&arms[0].block, out);
            }
            None => out.push(Item::Tail(tail)),
        }
    }
}

impl Builder<'_> {
    /// A function's body: on the signature's line when it is a single
    /// `return` and fits, otherwise one statement per line.
    pub(super) fn function_body(&mut self, body: &Block, out: &mut Vec<Doc>) {
        let returns = matches!(
            single(body),
            Some(Content::Statement(Statement::Return { .. }))
        );
        if returns && !self.has_comment_in(body.span) {
            let docs = self.short_block(body);
            out.push(Doc::group(docs, Fit::Width));
        } else {
            self.block(body, out);
        }
    }

    /// `{ content }`, which the enclosing group or `match` prints on one
    /// line or breaks.
    fn short_block(&mut self, block: &Block) -> Vec<Doc> {
        let (open, end) = self.range(block.span);
        let close = end - 1;
        let mut docs = Vec::new();
        self.to(open, &mut docs);
        self.emit(open, &mut docs);
        let content = single(block);
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Line, docs);
            match content {
                Some(Content::Statement(statement)) => builder.statement(statement, docs),
                Some(Content::Tail(tail)) => builder.expression(tail, docs),
                None => {}
            }
            builder.to(close, docs);
        });
        docs.push(inner);
        self.line(Doc::Line, &mut docs);
        self.emit(close, &mut docs);
        docs
    }

    /// A block, always one statement per line; `{}` when empty.
    pub(super) fn block(&mut self, block: &Block, out: &mut Vec<Doc>) {
        let (open, end) = self.range(block.span);
        let close = end - 1;
        self.to(open, out);
        self.emit(open, out);
        // A `for` over a pattern starts its body with a statement the parser
        // made from the header: it is not written inside the braces.
        let inside_start = self.tokens[open].span.end;
        let mut written = Vec::new();
        items(block, &mut written);
        written.retain(|item| item.span().start >= inside_start);
        let empty = written.is_empty();
        let inside = Span {
            start: self.tokens[open].span.end,
            end: self.tokens[close].span.start,
        };
        if empty && !self.has_comment_in(inside) {
            self.to(close, out);
            self.emit(close, out);
            return;
        }
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Hard, docs);
            let spans: Vec<Span> = written.iter().map(Item::span).collect();
            let ends = builder.ends(&spans, close);
            let pieces = ends
                .into_iter()
                .zip(&written)
                .map(|(end, item)| {
                    builder.piece(end, |builder, docs| match item {
                        Item::Statement(statement) => builder.statement(statement, docs),
                        Item::LetElse(expression) => builder.let_else(expression, docs),
                        Item::Tail(tail) => builder.child(tail, docs),
                    })
                })
                .collect();
            docs.extend(Builder::join(pieces, Blanks::Kept));
            builder.end_comments(close, docs);
        });
        out.push(inner);
        self.line(Doc::Hard, out);
        self.emit(close, out);
    }

    /// `let <pattern> = <value> else { … };` as written: a one-statement
    /// `else` block stays on the line when it fits (06 §15.10 "Let-else").
    fn let_else(&mut self, expression: &Expression, out: &mut Vec<Doc>) {
        let Some((value, arms)) = let_else(expression) else {
            return;
        };
        self.child(value, out);
        let otherwise = &arms[1].block;
        if single(otherwise).is_some() && !self.has_comment_in(otherwise.span) {
            let docs = self.short_block(otherwise);
            out.push(Doc::group(docs, Fit::Width));
        } else {
            self.block(otherwise, out);
        }
    }

    pub(super) fn statement(&mut self, statement: &Statement, out: &mut Vec<Doc>) {
        match statement {
            Statement::Binding(binding) => self.child(&binding.value, out),
            Statement::Function(function) => self.function(function, None, out),
            Statement::Return { value, .. } => {
                if let Some(value) = value {
                    self.child(value, out);
                }
            }
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
                self.child(target, out);
                self.child(value, out);
            }
            Statement::Expression { expression, .. } => self.child(expression, out),
            Statement::Unsafe { block, .. } => self.block(block, out),
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => self.if_else(condition, then_block, else_block.as_deref(), out),
            Statement::ForEach { iterable, body, .. } => {
                self.condition(iterable, out);
                self.block(body, out);
            }
            Statement::ForC(statement) => {
                self.condition(&statement.binding.value, out);
                self.condition(&statement.condition, out);
                self.condition(&statement.update_target, out);
                self.condition(&statement.update_value, out);
                self.block(&statement.body, out);
            }
            Statement::Destructure { value, .. } => self.child(value, out),
            Statement::While {
                condition, body, ..
            } => {
                self.condition(condition, out);
                self.block(body, out);
            }
        }
    }

    /// `if`, and `else` on its own line after the `}`.
    fn if_else(
        &mut self,
        condition: &Expression,
        then_block: &Block,
        else_block: Option<&Block>,
        out: &mut Vec<Doc>,
    ) {
        self.condition(condition, out);
        self.block(then_block, out);
        let Some(else_block) = else_block else {
            return;
        };
        self.line(Doc::Hard, out);
        match else_if(else_block) {
            Some(ElseIf::Statement(inner)) => self.else_if_statement(else_block, inner, out),
            Some(ElseIf::Value(inner)) => self.child(inner, out),
            None => self.block(else_block, out),
        }
    }

    /// An `else` block that holds only an `if` statement, printed as
    /// `else if` without its braces when it has no comment of its own (06
    /// §15.15.03).
    fn else_if_statement(&mut self, else_block: &Block, inner: &Statement, out: &mut Vec<Doc>) {
        let (open, end) = self.range(else_block.span);
        let inner_span = statement_span(inner);
        if self.symbol(open) != Some(Symbol::LeftBrace) {
            // Written `else if`: the block is the inner `if`.
            self.to(self.first(inner_span.start), out);
            self.statement(inner, out);
            return;
        }
        let close = end - 1;
        let around = |start: u32, end: u32| Span { start, end };
        let own_comment = self.has_comment_in(around(self.tokens[open].span.end, inner_span.start))
            || self.has_comment_in(around(inner_span.end, self.tokens[close].span.start));
        if own_comment || self.first(inner_span.end) != close {
            self.block(else_block, out);
            return;
        }
        self.to(open, out);
        self.drop_token(open);
        self.statement(inner, out);
        self.to(close, out);
        self.drop_token(close);
    }

    /// The condition of an `if` or a `while`, or a part of a `for`'s
    /// header: its operator chains stay on their line (06 §15.15.01
    /// "Width").
    fn condition(&mut self, condition: &Expression, out: &mut Vec<Doc>) {
        let outer = self.condition.replace(condition.span);
        self.child(condition, out);
        self.condition = outer;
    }

    /// Whether `span` lies inside a string literal's token: the
    /// expression of a part, printed with its literal as written (06
    /// "String literals").
    fn inside_string(&self, span: Span) -> bool {
        let at = self
            .tokens
            .partition_point(|token| token.span.start < span.start);
        at.checked_sub(1).is_some_and(|before| {
            let token = &self.tokens[before];
            matches!(token.kind, TokenKind::InterpolatedString(_)) && token.span.end >= span.end
        })
    }

    /// The tokens before `expression`, then the expression.
    pub(super) fn child(&mut self, expression: &Expression, out: &mut Vec<Doc>) {
        let start = self.first(expression.span.start);
        self.to(start, out);
        self.expression(expression, out);
    }

    pub(super) fn expression(&mut self, expression: &Expression, out: &mut Vec<Doc>) {
        if self.inside_string(expression.span) {
            return;
        }
        match &expression.kind {
            ExpressionKind::Record { fields, .. } => self.record(expression, fields, out),
            ExpressionKind::ArrayLiteral(elements) => self.array(expression, elements, out),
            ExpressionKind::Lambda { body, .. } if body.expression_body().is_some() => {
                if let Some(value) = body.expression_body() {
                    self.child(value, out);
                }
            }
            ExpressionKind::Lambda { body, .. } => {
                let returns = matches!(
                    single(body),
                    Some(Content::Statement(Statement::Return { .. }))
                );
                if returns && !self.has_comment_in(body.span) {
                    let docs = self.short_block(body);
                    out.push(Doc::group(docs, Fit::Width));
                } else {
                    self.block(body, out);
                }
            }
            ExpressionKind::Match { .. } if self.is_match_stage(expression) => {
                self.pipeline(expression, out)
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.match_expression(expression, scrutinee, arms, out)
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => self.if_else(condition, then_block, Some(else_block), out),
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                ..
            } => self.pipeline(expression, out),
            ExpressionKind::Unary { operand, .. } => self.child(operand, out),
            ExpressionKind::Binary { .. } => self.binary_chain(expression, out),
            ExpressionKind::Call { callee, arguments } => {
                self.child(callee, out);
                for argument in arguments {
                    self.child(argument, out);
                }
            }
            ExpressionKind::Field { value, .. } | ExpressionKind::Turbofish { value, .. } => {
                self.child(value, out)
            }
            ExpressionKind::Index { value, index } => {
                self.child(value, out);
                self.child(index, out);
            }
            ExpressionKind::Range { start, end } => {
                self.child(start, out);
                self.child(end, out);
            }
            ExpressionKind::Tuple(elements) => {
                for element in elements {
                    self.child(element, out);
                }
            }
            ExpressionKind::Variant {
                payload: VariantArguments::Record(fields),
                ..
            } => self.record(expression, fields, out),
            ExpressionKind::Variant {
                payload: VariantArguments::Positional(arguments),
                ..
            } => {
                for argument in arguments {
                    self.child(argument, out);
                }
            }
            ExpressionKind::Is { value, .. } => self.child(value, out),
            ExpressionKind::Literal(_)
            | ExpressionKind::Name(_)
            | ExpressionKind::Placeholder
            | ExpressionKind::Variant { .. } => {}
        }
        let (_, end) = self.range(expression.span);
        self.to(end, out);
    }

    /// A record literal: on one line without the last field's `;` when it
    /// fits, otherwise one field per line, each ending in `;`.
    fn record(
        &mut self,
        expression: &Expression,
        fields: &[RecordInitializer],
        out: &mut Vec<Doc>,
    ) {
        let (_, end) = self.range(expression.span);
        let Some(open) = self.find(Symbol::LeftBrace, end) else {
            return;
        };
        let close = self.matching(open);
        self.to(open, out);
        if fields.is_empty() {
            self.emit(open, out);
            self.to(close + 1, out);
            return;
        }
        let mut group = Vec::new();
        self.emit(open, &mut group);
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Line, docs);
            for (index, field) in fields.iter().enumerate() {
                let value = match field {
                    RecordInitializer::Field { value, .. } | RecordInitializer::Update(value) => {
                        value
                    }
                };
                builder.child(value, docs);
                let last = index + 1 == fields.len();
                let separator = builder.first(value.span.end);
                let has_separator = separator < close && builder.is(separator, Symbol::Semicolon);
                if last {
                    builder.to(separator, docs);
                    if has_separator {
                        builder.drop_token(separator);
                    }
                    if matches!(field, RecordInitializer::Field { .. }) {
                        docs.push(Doc::IfBreak(
                            Box::new(Doc::Text(";".to_owned())),
                            Box::new(Doc::Text(String::new())),
                        ));
                    }
                } else {
                    if has_separator {
                        builder.to(separator + 1, docs);
                    }
                    builder.line(Doc::Line, docs);
                }
            }
            builder.to(close, docs);
        });
        group.push(inner);
        self.line(Doc::Line, &mut group);
        self.emit(close, &mut group);
        out.push(Doc::group(group, Fit::Width));
    }

    /// An array literal (06 §15.15.03): on one line without a `,`
    /// after the last element when it fits, otherwise one element per
    /// line, each ending in `,`.
    fn array(&mut self, expression: &Expression, elements: &[Expression], out: &mut Vec<Doc>) {
        let (start, _) = self.range(expression.span);
        let open = start;
        let close = self.matching(open);
        self.to(open, out);
        if elements.is_empty() {
            self.emit(open, out);
            self.to(close + 1, out);
            return;
        }
        let mut group = Vec::new();
        self.emit(open, &mut group);
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Soft, docs);
            for (index, element) in elements.iter().enumerate() {
                builder.child(element, docs);
                let separator = builder.first(element.span.end);
                let has_separator = separator < close && builder.is(separator, Symbol::Comma);
                if index + 1 == elements.len() {
                    builder.to(separator, docs);
                    if has_separator {
                        builder.drop_token(separator);
                    }
                    docs.push(Doc::IfBreak(
                        Box::new(Doc::Text(",".to_owned())),
                        Box::new(Doc::Text(String::new())),
                    ));
                } else {
                    if has_separator {
                        builder.to(separator + 1, docs);
                    }
                    builder.line(Doc::Line, docs);
                }
            }
            builder.to(close, docs);
        });
        group.push(inner);
        self.line(Doc::Soft, &mut group);
        self.emit(close, &mut group);
        out.push(Doc::group(group, Fit::Width));
    }

    fn match_expression(
        &mut self,
        expression: &Expression,
        scrutinee: &Expression,
        arms: &[MatchArm],
        out: &mut Vec<Doc>,
    ) {
        self.child(scrutinee, out);
        self.match_body(expression, arms, out);
    }

    /// Whether `expression` is a `match` stage, `x |> match ($) { … }`,
    /// whose range starts at the piped value (06 §15.08 "Pipelines").
    fn is_match_stage(&self, expression: &Expression) -> bool {
        matches!(expression.kind, ExpressionKind::Match { .. })
            && !self.is_keyword(self.first(expression.span.start), Keyword::Match)
    }

    /// A `match` from the tokens after its subject: `match (…) {`, the
    /// arms, `}`.
    fn match_body(&mut self, expression: &Expression, arms: &[MatchArm], out: &mut Vec<Doc>) {
        let (_, end) = self.range(expression.span);
        let Some(open) = self.find(Symbol::LeftBrace, end) else {
            return;
        };
        let close = self.matching(open);
        self.to(open, out);
        self.emit(open, out);
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Hard, docs);
            let spans: Vec<Span> = arms.iter().map(|arm| arm.span).collect();
            let ends = builder.ends(&spans, close);
            let mut built = Vec::new();
            for (arm, end) in arms.iter().zip(ends) {
                let (lead, _) = builder.lead(builder.cursor);
                // Every arm starts with `| ` (06 §15.15 "`match`").
                if builder.is(builder.cursor, Symbol::Pipe) {
                    builder.drop_token(builder.cursor);
                }
                builder.last = super::build::Last::Start;
                let mut pattern = vec![Doc::Text("| ".to_owned())];
                // A guard aligns with the patterns (06 §15.05 "Guards").
                let pattern_end = match &arm.guard {
                    Some(guard) => builder.first(guard.span.end) + 1,
                    None => builder.range(arm.pattern.span).1,
                };
                // An or-pattern starts a line before each `|` (06 §15.15
                // "`match`").
                if let PatternKind::Or(alternatives) = &arm.pattern.kind {
                    for alternative in &alternatives[1..] {
                        let bar = builder.first(alternative.span.start) - 1;
                        builder.to(bar, &mut pattern);
                        builder.line(Doc::Hard, &mut pattern);
                    }
                }
                builder.to(pattern_end, &mut pattern);
                let rendered = render(&pattern, 0);
                let mut lines = rendered.lines().map(|line| line.chars().count());
                let widest_line = lines.clone().max().unwrap_or(0);
                let last = lines.next_back().unwrap_or(0);
                let mut body = Vec::new();
                let (block_open, _) = builder.range(arm.block.span);
                builder.to(block_open, &mut body);
                if single(&arm.block).is_some() && !builder.has_comment_in(arm.block.span) {
                    let short = builder.short_block(&arm.block);
                    body.extend(short);
                } else {
                    builder.block(&arm.block, &mut body);
                }
                builder.to(end, &mut body);
                let trail = builder.trail();
                built.push((lead, pattern, widest_line, last, body, trail));
            }
            // `=>` aligns after the widest line of any pattern.
            let widest = built
                .iter()
                .map(|(_, _, widest_line, ..)| *widest_line)
                .max()
                .unwrap_or(0);
            let arms = built
                .into_iter()
                .map(|(lead, pattern, _, last, body, trail)| {
                    let mut padded = vec![Doc::IfBreak(
                        Box::new(Doc::Text(String::new())),
                        Box::new(Doc::Text(" ".repeat(widest - last))),
                    )];
                    padded.extend(body);
                    Arm {
                        lead,
                        pattern,
                        last,
                        body: padded,
                        trail,
                    }
                })
                .collect();
            docs.push(Doc::arms(arms));
            builder.end_comments(close, docs);
        });
        out.push(inner);
        self.line(Doc::Hard, out);
        self.emit(close, out);
    }

    /// Whether `expression` is the whole value after `=` or `return`:
    /// broken, its first operand starts a line too (06 §15.15 "Pipelines"). An operand that starts where the value does is not.
    fn leads(&self, expression: &Expression) -> bool {
        let (head, end) = self.range(expression.span);
        head > 0
            && (self.is_keyword(head - 1, Keyword::Return) || self.is(head - 1, Symbol::Assign))
            && self.is(end, Symbol::Semicolon)
    }

    /// `a |> f |> g`: when it doesn't fit, each `|>` starts a line, and
    /// after `=` or `return` the head too (06 §15.15 "Pipelines").
    fn pipeline(&mut self, expression: &Expression, out: &mut Vec<Doc>) {
        let mut stages = Vec::new();
        let mut current = expression;
        loop {
            match &current.kind {
                ExpressionKind::Binary {
                    operator: BinaryOperator::Pipeline,
                    left,
                    right,
                } => {
                    stages.push(Stage::Call(right.as_ref()));
                    current = left;
                }
                ExpressionKind::Match { scrutinee, arms } if self.is_match_stage(current) => {
                    stages.push(Stage::Match(current, scrutinee, arms));
                    current = scrutinee;
                }
                _ => break,
            }
            let nested = self.is_match_stage(current)
                || matches!(
                    current.kind,
                    ExpressionKind::Binary {
                        operator: BinaryOperator::Pipeline,
                        ..
                    }
                );
            if nested && self.is(self.first(current.span.start), Symbol::LeftParen) {
                break;
            }
        }
        stages.push(Stage::Call(current));
        stages.reverse();
        let lead = self.leads(expression);
        let mut group = Vec::new();
        if !lead {
            self.stage(&stages[0], &mut group);
        }
        let inner = self.indented(|builder, docs| {
            if lead {
                builder.line(Doc::Line, docs);
                builder.stage(&stages[0], docs);
            }
            for stage in &stages[1..] {
                builder.line(Doc::Line, docs);
                builder.stage(stage, docs);
            }
        });
        group.push(inner);
        out.push(Doc::group(group, Fit::Width));
    }

    /// `a + b - c`: when it doesn't fit, each operator of the loosest
    /// level starts a line, and after `=` or `return` the first operand too
    /// (06 §15.15.03 "Pipelines"). In a condition it stays on its
    /// line.
    fn binary_chain(&mut self, expression: &Expression, out: &mut Vec<Doc>) {
        let ExpressionKind::Binary { operator, .. } = &expression.kind else {
            return;
        };
        let level = operator.precedence();
        let mut operands = Vec::new();
        let mut current = expression;
        while let ExpressionKind::Binary {
            operator,
            left,
            right,
        } = &current.kind
        {
            let nested = !std::ptr::eq(current, expression);
            if operator.precedence() != level || (nested && self.parenthesized(current)) {
                break;
            }
            operands.push(right.as_ref());
            current = left;
        }
        operands.push(current);
        operands.reverse();
        let inside_condition = self.condition.is_some_and(|span| {
            span.start <= expression.span.start && expression.span.end <= span.end
        });
        if inside_condition {
            for operand in operands {
                self.child(operand, out);
            }
            return;
        }
        let lead = self.leads(expression);
        let mut group = Vec::new();
        if !lead {
            self.child(operands[0], &mut group);
        }
        let inner = self.indented(|builder, docs| {
            if lead {
                builder.line(Doc::Line, docs);
                builder.child(operands[0], docs);
            }
            for operand in &operands[1..] {
                // A `)` closing the operand before stays on its line; the
                // break goes before the operator.
                while builder.is(builder.cursor, Symbol::RightParen) {
                    builder.emit(builder.cursor, docs);
                }
                builder.line(Doc::Line, docs);
                builder.child(operand, docs);
            }
        });
        group.push(inner);
        out.push(Doc::group(group, Fit::Width));
    }

    /// Whether `expression` is written in parentheses: its first token is
    /// a `(` that closes at its last.
    fn parenthesized(&self, expression: &Expression) -> bool {
        let (start, end) = self.range(expression.span);
        self.is(start, Symbol::LeftParen) && end > start && self.matching(start) == end - 1
    }

    /// The tokens before `stage`, then the stage; a `match` stage from its
    /// `|>`, as its subject is the stages before it.
    fn stage(&mut self, stage: &Stage, out: &mut Vec<Doc>) {
        match stage {
            Stage::Call(expression) => self.child(expression, out),
            Stage::Match(expression, subject, arms) => {
                let (_, end) = self.range(expression.span);
                let (_, start) = self.range(subject.span);
                let keyword = (start..end)
                    .find(|&at| self.is_keyword(at, Keyword::Match))
                    .unwrap_or(start);
                self.to(keyword, out);
                self.match_body(expression, arms, out);
                self.to(end, out);
            }
        }
    }
}

/// One stage of a pipeline the formatter lays out.
enum Stage<'a> {
    Call(&'a Expression),
    /// The `match`, its subject (the stages before it) and its arms.
    Match(&'a Expression, &'a Expression, &'a [MatchArm]),
}
