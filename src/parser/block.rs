use super::*;

impl<'a> Parser<'a> {
    pub(crate) fn parse_block(&mut self, allow_tail: bool) -> Option<Block> {
        self.nested(|parser| parser.parse_block_body(allow_tail))
    }

    fn parse_block_body(&mut self, allow_tail: bool) -> Option<Block> {
        let start = self.current().span.start;
        self.expect_symbol(Symbol::LeftBrace, "expected `{` to begin block");
        let mut statements = Vec::new();
        let mut tail = None;
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            let before = self.position;
            match self.parse_statement(allow_tail) {
                Some(ParsedStatement::Statement(statement)) => statements.push(statement),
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
        Some(Block {
            statements,
            tail,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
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
            // `let (a, b) = value;` destructures a tuple.
            TokenKind::Keyword(Keyword::Let)
                if matches!(self.peek_n(1).kind, TokenKind::Symbol(Symbol::LeftParen)) =>
            {
                let start = self.bump().span.start;
                let pattern = self.parse_pattern()?;
                self.check_let_pattern(&pattern, true);
                self.expect_symbol(Symbol::Assign, "expected `=` in a destructuring `let`");
                let value = self.parse_expression()?;
                self.expect_symbol(
                    Symbol::Semicolon,
                    "expected `;` after a destructuring `let`",
                );
                Some(ParsedStatement::Statement(Statement::Destructure {
                    pattern,
                    value: Box::new(value),
                    span: Span {
                        start,
                        end: self.previous().span.end,
                    },
                }))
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

    pub(crate) fn parse_expression_statement(
        &mut self,
        allow_tail: bool,
    ) -> Option<ParsedStatement> {
        let expression = self.parse_expression()?;
        if let Some(op) = self.current_symbol().and_then(compound_operator) {
            self.bump();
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

    pub(crate) fn parse_if_statement(&mut self) -> Option<Statement> {
        let start = self.bump().span.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `if`");
        let condition = self.parse_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after condition");
        let then_block = self.parse_block(false)?;
        let else_block = if self.take_keyword(Keyword::Else) {
            Some(self.parse_block(false)?)
        } else {
            None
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
        let update_operator = self.current_symbol().and_then(compound_operator);
        if update_operator.is_some() {
            self.bump();
        } else {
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

/// The operator a compound-assignment symbol applies: `+=` is `Add`.
fn compound_operator(symbol: Symbol) -> Option<BinaryOperator> {
    Some(match symbol {
        Symbol::PlusEqual => BinaryOperator::Add,
        Symbol::MinusEqual => BinaryOperator::Subtract,
        Symbol::StarEqual => BinaryOperator::Multiply,
        Symbol::SlashEqual => BinaryOperator::Divide,
        Symbol::PercentEqual => BinaryOperator::Remainder,
        _ => return None,
    })
}
