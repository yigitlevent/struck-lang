use super::*;

impl<'a> Parser<'a> {
    pub(crate) fn parse_block(&mut self, allow_tail: bool) -> Option<Block> {
        self.nested(|parser| parser.parse_block_body(allow_tail))
    }

    fn parse_block_body(&mut self, allow_tail: bool) -> Option<Block> {
        let start = self.current().span.start;
        let returns = std::mem::take(&mut self.body_returns);
        self.expect_symbol(Symbol::LeftBrace, "expected `{` to begin block");
        let mut statements = Vec::new();
        // Each let-else with the number of statements before it.
        let mut let_elses: Vec<(usize, LetElse)> = Vec::new();
        let mut tail = None;
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            let before = self.position;
            self.statement_returns = returns;
            match self.parse_statement(allow_tail) {
                Some(ParsedStatement::Statement(statement)) => statements.push(statement),
                Some(ParsedStatement::LetElse(let_else)) => {
                    let_elses.push((statements.len(), let_else));
                }
                Some(ParsedStatement::Tail(expression)) => {
                    tail = Some(Box::new(expression));
                    break;
                }
                None => {
                    self.synchronize_statement();
                    if self.position == before && !self.at_symbol(Symbol::RightBrace) {
                        self.bump();
                    }
                }
            }
            if self.position == before && !self.at_symbol(Symbol::RightBrace) {
                self.bump();
            }
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` to close block");
        let end = self.previous().span.end;
        // The last let-else first: each takes the statements after it.
        while let Some((at, let_else)) = let_elses.pop() {
            let rest = Block {
                statements: statements.split_off(at),
                tail: tail.take(),
                span: Span {
                    start: let_else.span.end,
                    end,
                },
            };
            let gives_value = rest.tail.is_some();
            let span = let_else.span;
            let matched = self.let_else_match(let_else, rest);
            if gives_value {
                tail = Some(Box::new(matched));
            } else {
                statements.push(Statement::Expression {
                    expression: Box::new(matched),
                    discarded: false,
                    span,
                });
            }
        }
        Some(Block {
            statements,
            tail,
            span: Span { start, end },
        })
    }

    /// `match (value) { pattern => { rest } _ => otherwise }` for a
    /// let-else (06 §15.10 "Let-else"): the `match` has the written
    /// statement's range, the arms the pattern's and the `else` block's.
    fn let_else_match(&mut self, let_else: LetElse, rest: Block) -> Expression {
        let ignore = Pattern {
            id: self.node_id(),
            kind: PatternKind::Ignore,
            span: let_else.else_span,
        };
        let taken = MatchArm {
            span: let_else.pattern.span,
            pattern: let_else.pattern,
            guard: None,
            block: rest,
            from_let_else: true,
        };
        let left = MatchArm {
            span: let_else.otherwise.span,
            pattern: ignore,
            guard: None,
            block: let_else.otherwise,
            from_let_else: true,
        };
        Expression {
            id: self.node_id(),
            kind: ExpressionKind::Match {
                scrutinee: Box::new(let_else.value),
                arms: vec![taken, left],
            },
            span: let_else.span,
        }
    }

    /// `let <pattern> = <value> else <block>;` after its `let` (06 §15.10
    /// "Let-else"), at `start`. A tuple pattern with no `else` is a
    /// destructuring `let`.
    fn parse_let_pattern(&mut self, start: u32) -> Option<ParsedStatement> {
        let pattern = self.parse_pattern()?;
        let tuple = matches!(pattern.kind, PatternKind::Tuple(_));
        self.expect_symbol(Symbol::Assign, "expected `=` after a `let` pattern");
        let value = self.parse_expression()?;
        if tuple && !self.at_keyword(Keyword::Else) {
            self.check_let_pattern(&pattern, true);
            self.expect_symbol(
                Symbol::Semicolon,
                "expected `;` after a destructuring `let`",
            );
            return Some(ParsedStatement::Statement(Statement::Destructure {
                pattern,
                value: Box::new(value),
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            }));
        }
        let else_span = self.current().span;
        if !self.take_keyword(Keyword::Else) {
            self.unexpected(
                "expected `else` and a block that leaves: a variant pattern may not match, as in `let .Some(x) = o else { return 0; };`",
            );
            return None;
        }
        if !self.at_symbol(Symbol::LeftBrace) {
            self.unexpected("expected a block after `else`, as in `else { return 0; }`");
            return None;
        }
        let otherwise = self.parse_block(false)?;
        self.expect_symbol(
            Symbol::Semicolon,
            "expected `;` after the `else` block of a `let`",
        );
        Some(ParsedStatement::LetElse(LetElse {
            pattern,
            value,
            otherwise,
            else_span,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    /// A destructuring `let` binds every element by value, so its pattern
    /// can't fail: a tuple of names, `_` and nested tuples.
    fn check_let_pattern(&mut self, pattern: &Pattern, top: bool) {
        match &pattern.kind {
            PatternKind::Tuple(elements) => {
                for element in elements {
                    self.check_let_pattern(element, false);
                }
            }
            PatternKind::Binding { .. } | PatternKind::Ignore if !top => {}
            // `mut name`, not `ref mut name` (02 §06.01.06).
            PatternKind::Reference { mutable: true, .. }
                if !top
                    && self
                        .source
                        .slice(pattern.span)
                        .is_some_and(|text| text.starts_with("mut")) => {}
            _ => self.error(
                "P0015",
                "a `let` pattern is a tuple of names, `_` and nested tuples",
                self.source.range(pattern.span),
            ),
        }
    }

    pub(crate) fn parse_statement(&mut self, allow_tail: bool) -> Option<ParsedStatement> {
        match self.current().kind {
            // `let _ = expr;` discards the value (06 §15.03 "`_` ignores").
            TokenKind::Keyword(Keyword::Let)
                if matches!(self.peek_n(1).kind, TokenKind::Symbol(Symbol::Underscore)) =>
            {
                let start = self.bump().span.start;
                self.bump();
                self.expect_symbol(Symbol::Assign, "expected `=` after `let _`");
                let expression = self.parse_expression()?;
                self.expect_symbol(Symbol::Semicolon, "expected `;` after `let _ = …`");
                Some(ParsedStatement::Statement(Statement::Expression {
                    expression: Box::new(expression),
                    discarded: true,
                    span: Span {
                        start,
                        end: self.previous().span.end,
                    },
                }))
            }
            // `let (a, b) = value;` destructures a tuple; `let .Some(x) =
            // value else { … };` and `let Shape.Circle { r } = …` bind or
            // leave (06 §15.10 "Let-else").
            TokenKind::Keyword(Keyword::Let)
                if matches!(
                    self.peek_n(1).kind,
                    TokenKind::Symbol(Symbol::LeftParen | Symbol::Dot)
                ) || (matches!(self.peek_n(1).kind, TokenKind::Identifier)
                    && matches!(self.peek_n(2).kind, TokenKind::Symbol(Symbol::Dot))) =>
            {
                let start = self.bump().span.start;
                self.parse_let_pattern(start)
            }
            TokenKind::Keyword(Keyword::Let) => {
                let start = self.bump().span.start;
                let recursive = self.take_keyword(Keyword::Rec);
                let mutable = if recursive {
                    false
                } else {
                    self.take_keyword(Keyword::Mut)
                };
                let mode = if !recursive && !mutable && self.at_keyword(Keyword::Ref) {
                    self.removed_ref(false);
                    if self.take_keyword(Keyword::Mut) {
                        BindingMode::MutableBorrow
                    } else {
                        BindingMode::SharedBorrow
                    }
                } else {
                    BindingMode::Value
                };
                let (name, _) = self.expect_identifier("expected a binding or function name")?;

                if self.at_symbol(Symbol::LeftParen) || self.at_symbol(Symbol::Less) {
                    if mutable || mode != BindingMode::Value {
                        self.unexpected("function declarations cannot use binding modifiers");
                    }
                    let function = self.parse_function_after_name(start, recursive, name)?;
                    Some(ParsedStatement::Statement(Statement::Function(Box::new(
                        function,
                    ))))
                } else if recursive {
                    self.unexpected("`let rec` must declare a function");
                    None
                } else {
                    self.parse_binding_after_name(start, mutable, mode, name, true)
                        .map(|binding| {
                            ParsedStatement::Statement(Statement::Binding(Box::new(binding)))
                        })
                }
            }
            TokenKind::Keyword(Keyword::Unsafe) => {
                let start = self.bump().span.start;
                let block = self.parse_block(false)?;
                Some(ParsedStatement::Statement(Statement::Unsafe {
                    block: Box::new(block),
                    span: Span {
                        start,
                        end: self.previous().span.end,
                    },
                }))
            }
            TokenKind::Keyword(Keyword::Return) => {
                let start = self.bump().span.start;
                let value = if self.at_symbol(Symbol::Semicolon) {
                    None
                } else {
                    self.parse_expression()
                };
                self.expect_symbol(Symbol::Semicolon, "expected `;` after return");
                Some(ParsedStatement::Statement(Statement::Return {
                    value: value.map(Box::new),
                    span: Span {
                        start,
                        end: self.previous().span.end,
                    },
                }))
            }
            // A block's value may be an `if` chain (06 §15.10).
            TokenKind::Keyword(Keyword::If) if allow_tail && self.if_gives_value() => {
                self.parse_expression_statement(allow_tail)
            }
            TokenKind::Keyword(Keyword::If) => {
                self.parse_if_statement().map(ParsedStatement::Statement)
            }
            TokenKind::Keyword(Keyword::For) => {
                self.parse_for_statement().map(ParsedStatement::Statement)
            }
            TokenKind::Keyword(Keyword::While) => {
                self.parse_while_statement().map(ParsedStatement::Statement)
            }
            TokenKind::Keyword(Keyword::Parallel) => self.parse_parallel_for(allow_tail),
            _ => self.parse_expression_statement(allow_tail),
        }
    }

    /// A value left bare before the `}` of a function body that has a
    /// result: a function gives its result only with `return` (06 §15.03
    /// rule 6). The repair writes it, and the body reads as if it had.
    fn bare_result(&mut self, expression: Expression) -> ParsedStatement {
        let range = self.source.range(expression.span);
        let text = self.source.slice(expression.span).unwrap_or_default();
        let mut diagnostic = Diagnostic::error(
            "P0033",
            "a function gives its result only with `return`: write `return …;`",
            range.clone(),
        );
        diagnostic.repairs.push(crate::diagnostic::Repair {
            label: "write `return` and `;`".to_owned(),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit {
                range,
                replacement: format!("return {text};"),
            }],
        });
        self.diagnostics.push(diagnostic);
        ParsedStatement::Statement(Statement::Return {
            span: expression.span,
            value: Some(Box::new(expression)),
        })
    }

    pub(crate) fn parse_expression_statement(
        &mut self,
        allow_tail: bool,
    ) -> Option<ParsedStatement> {
        let returns = std::mem::take(&mut self.statement_returns);
        let expression = self.parse_expression()?;
        if let Some(op) = self.take_compound_operator() {
            let value = self.parse_expression()?;
            self.expect_symbol(Symbol::Semicolon, "expected `;` after compound assignment");
            return Some(ParsedStatement::Statement(Statement::CompoundAssignment {
                op,
                span: Span {
                    start: expression.span.start,
                    end: self.previous().span.end,
                },
                target: Box::new(expression),
                value: Box::new(value),
            }));
        }
        if self.take_symbol(Symbol::Assign).is_some() {
            let value = self.parse_expression()?;
            self.expect_symbol(Symbol::Semicolon, "expected `;` after assignment");
            return Some(ParsedStatement::Statement(Statement::Assignment {
                span: Span {
                    start: expression.span.start,
                    end: self.previous().span.end,
                },
                target: Box::new(expression),
                value: Box::new(value),
            }));
        }
        if self.take_symbol(Symbol::Semicolon).is_some() {
            return Some(ParsedStatement::Statement(Statement::Expression {
                span: Span {
                    start: expression.span.start,
                    end: self.previous().span.end,
                },
                expression: Box::new(expression),
                discarded: false,
            }));
        }
        if allow_tail && self.at_symbol(Symbol::RightBrace) {
            return Some(ParsedStatement::Tail(expression));
        }
        if returns && self.at_symbol(Symbol::RightBrace) {
            return Some(self.bare_result(expression));
        }
        self.unexpected("expected `;` after expression");
        // A statement on the next line: the `;` was forgotten at this
        // line's end, so the statement ends here and the next one parses.
        if self.newline_before_current() {
            return Some(ParsedStatement::Statement(Statement::Expression {
                span: expression.span,
                expression: Box::new(expression),
                discarded: false,
            }));
        }
        None
    }

    /// Whether the `if` chain here ends in `else` and a branch of it ends
    /// in a value with no `;`, read ahead without consuming: then it is the
    /// block's value, not a statement (06 §15.10).
    fn if_gives_value(&self) -> bool {
        let mut at = 0;
        let mut value = false;
        loop {
            // `if`, then its condition.
            at = self.after_group(at + 1);
            let Some(close) = self.block_close(at) else {
                return false;
            };
            value |= self.ends_in_value(close);
            at = close + 1;
            if !matches!(self.peek_n(at).kind, TokenKind::Keyword(Keyword::Else)) {
                return false;
            }
            at += 1;
            if matches!(self.peek_n(at).kind, TokenKind::Keyword(Keyword::If)) {
                continue;
            }
            let Some(close) = self.block_close(at) else {
                return false;
            };
            return value || self.ends_in_value(close);
        }
    }

    /// The offset after the bracketed group that starts at offset `at`.
    fn after_group(&self, at: usize) -> usize {
        let mut depth = 0usize;
        let mut offset = at;
        loop {
            match self.peek_n(offset).kind {
                TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket | Symbol::LeftBrace) => {
                    depth += 1
                }
                TokenKind::Symbol(
                    Symbol::RightParen | Symbol::RightBracket | Symbol::RightBrace,
                ) => depth = depth.saturating_sub(1),
                TokenKind::Eof => return offset,
                _ => {}
            }
            offset += 1;
            if depth == 0 {
                return offset;
            }
        }
    }

    /// The offset of the `}` that closes the block starting at offset `at`.
    fn block_close(&self, at: usize) -> Option<usize> {
        matches!(self.peek_n(at).kind, TokenKind::Symbol(Symbol::LeftBrace))
            .then(|| self.after_group(at) - 1)
            .filter(|&close| {
                matches!(
                    self.peek_n(close).kind,
                    TokenKind::Symbol(Symbol::RightBrace)
                )
            })
    }

    /// Whether the block that closes at offset `close` ends in a value: its
    /// last token is no `;`, `}` or its own `{`.
    fn ends_in_value(&self, close: usize) -> bool {
        !matches!(
            self.peek_n(close - 1).kind,
            TokenKind::Symbol(Symbol::Semicolon | Symbol::RightBrace | Symbol::LeftBrace)
        )
    }

    pub(crate) fn parse_if_statement(&mut self) -> Option<Statement> {
        let start = self.bump().span.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `if`");
        let condition = self.parse_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after condition");
        let then_block = self.parse_block(false)?;
        let else_block = if !self.take_keyword(Keyword::Else) {
            None
        } else if self.at_keyword(Keyword::If) {
            // `else if`: an `else` block that holds only the next `if`,
            // with its range (06 §15.10).
            let start = self.current().span.start;
            let inner = self.parse_if_statement()?;
            let span = Span {
                start,
                end: self.previous().span.end,
            };
            Some(Block {
                statements: vec![inner],
                tail: None,
                span,
            })
        } else {
            Some(self.parse_block(false)?)
        };
        Some(Statement::If {
            condition: Box::new(condition),
            then_block: Box::new(then_block),
            else_block: else_block.map(Box::new),
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// `for (let (i, x) in e) { … }`: the loop binds each
    /// element to a local named by the pattern's text, which the body
    /// destructures first, as `let (i, x) = element;` would. The pattern is
    /// a tuple of names, `_` and nested tuples, as in a `let`.
    fn parse_for_pattern(&mut self, start: u32, mutable: bool) -> Option<Statement> {
        let pattern = self.parse_pattern()?;
        self.check_let_pattern(&pattern, true);
        if mutable {
            self.error(
                "P0015",
                "a `for` pattern binds its names immutably: write `let (a, b)`, not `let mut (a, b)`",
                self.source.range(pattern.span),
            );
        }
        if !self.take_keyword(Keyword::In) {
            self.unexpected("expected `in` after a `for` pattern");
            return None;
        }
        let iterable = self.parse_range_or_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after iterable");
        let mut body = self.parse_block(false)?;
        let binding = self.source.slice(pattern.span).unwrap_or("_").to_owned();
        let element = Expression {
            id: self.node_id(),
            kind: ExpressionKind::Name(binding.clone()),
            span: pattern.span,
        };
        let binding_span = pattern.span;
        body.statements.insert(
            0,
            Statement::Destructure {
                pattern,
                value: Box::new(element),
                span: binding_span,
            },
        );
        Some(Statement::ForEach {
            binding_id: self.node_id(),
            binding,
            binding_span,
            mutable: false,
            iterable: Box::new(iterable),
            body: Box::new(body),
            parallel: false,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    pub(crate) fn parse_for_statement(&mut self) -> Option<Statement> {
        let start = self.bump().span.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `for`");
        if !self.take_keyword(Keyword::Let) {
            self.unexpected("expected `let` in for-loop header");
            return None;
        }
        let mutable = self.take_keyword(Keyword::Mut);
        if self.at_symbol(Symbol::LeftParen) {
            return self.parse_for_pattern(start, mutable);
        }
        let (binding_name, binding_span) = self.expect_identifier("expected loop binding name")?;

        if self.take_keyword(Keyword::In) {
            let iterable = self.parse_range_or_expression()?;
            self.expect_symbol(Symbol::RightParen, "expected `)` after iterable");
            let body = self.parse_block(false)?;
            return Some(Statement::ForEach {
                binding_id: self.node_id(),
                binding: binding_name,
                binding_span,
                mutable,
                iterable: Box::new(iterable),
                body: Box::new(body),
                parallel: false,
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            });
        }

        if !mutable {
            self.unexpected("C-style for-loop bindings must use `let mut`");
        }
        let annotation = if self.take_symbol(Symbol::Colon).is_some() {
            self.parse_type_expression()
        } else {
            None
        };
        self.expect_symbol(
            Symbol::Assign,
            "expected `=` in C-style for-loop initializer",
        );
        let initial_value = self.parse_expression()?;
        self.expect_symbol(Symbol::Semicolon, "expected `;` after for-loop initializer");
        let condition = self.parse_expression()?;
        self.expect_symbol(Symbol::Semicolon, "expected `;` after for-loop condition");
        let update_target = self.parse_expression()?;
        let update_operator = self.take_compound_operator();
        if update_operator.is_none() {
            self.expect_symbol(Symbol::Assign, "expected assignment in for-loop update");
        }
        let update_value = self.parse_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after for-loop update");
        let body = self.parse_block(false)?;
        let end = self.previous().span.end;
        Some(Statement::ForC(Box::new(ForCStatement {
            binding: Binding {
                id: self.node_id(),
                mutable,
                mode: BindingMode::Value,
                name: binding_name,
                annotation,
                value: initial_value,
                span: Span { start, end },
            },
            condition,
            update_target,
            update_operator,
            update_value,
            body,
            span: Span { start, end },
        })))
    }

    /// `parallel for (let i in source) { … }` (03 §10.02): a `for … in`
    /// loop whose span starts at `parallel`. Before anything else,
    /// `parallel` is P0023 and the statement after it parses as written.
    fn parse_parallel_for(&mut self, allow_tail: bool) -> Option<ParsedStatement> {
        let keyword = self.bump().span;
        if !matches!(self.current().kind, TokenKind::Keyword(Keyword::For)) {
            self.error(
                "P0023",
                "`parallel` stands only before a `for (let … in …)` loop",
                self.source.range(keyword),
            );
            return self.parse_statement(allow_tail);
        }
        let statement = match self.parse_for_statement()? {
            Statement::ForEach {
                binding_id,
                binding,
                binding_span,
                mutable,
                iterable,
                body,
                span,
                ..
            } => Statement::ForEach {
                binding_id,
                binding,
                binding_span,
                mutable,
                iterable,
                body,
                parallel: true,
                span: Span {
                    start: keyword.start,
                    end: span.end,
                },
            },
            other => {
                self.error(
                    "P0023",
                    "a `parallel for` is written `parallel for (let i in source)`: the three-part form runs its steps one after another",
                    self.source.range(keyword),
                );
                other
            }
        };
        Some(ParsedStatement::Statement(statement))
    }

    pub(crate) fn parse_while_statement(&mut self) -> Option<Statement> {
        let start = self.bump().span.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `while`");
        let condition = self.parse_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after condition");
        let body = self.parse_block(false)?;
        Some(Statement::While {
            condition: Box::new(condition),
            body: Box::new(body),
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }
}

impl Parser<'_> {
    /// Takes a compound-assignment operator and gives the operator it
    /// applies: `+=` is `Add`, and `<<=` (`<` then `<=`, adjacent) is
    /// `ShiftLeft`.
    fn take_compound_operator(&mut self) -> Option<BinaryOperator> {
        if let Some(operator) = self.at_shift_assignment() {
            self.bump();
            self.bump();
            return Some(operator);
        }
        let operator = match self.current_symbol()? {
            Symbol::PlusEqual => BinaryOperator::Add,
            Symbol::MinusEqual => BinaryOperator::Subtract,
            Symbol::StarEqual => BinaryOperator::Multiply,
            Symbol::SlashEqual => BinaryOperator::Divide,
            Symbol::PercentEqual => BinaryOperator::Remainder,
            Symbol::AmpersandEqual => BinaryOperator::BitAnd,
            Symbol::PipeEqual => BinaryOperator::BitOr,
            Symbol::CaretEqual => BinaryOperator::BitXor,
            _ => return None,
        };
        self.bump();
        Some(operator)
    }
}
