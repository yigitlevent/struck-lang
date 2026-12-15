use super::*;

impl<'a> Parser<'a> {
    pub(crate) fn parse_expression(&mut self) -> Option<Expression> {
        let value = self.nested(Self::parse_pipeline)?;
        self.no_ternary();
        Some(value)
    }

    /// Struck has no `?:` (06 §15.11): a written one is P0034 at the `?`,
    /// and its branches are read and dropped.
    fn no_ternary(&mut self) {
        let Some(question) = self.take_symbol(Symbol::Question) else {
            return;
        };
        self.error(
            "P0034",
            "Struck has no `?:`; write `if (condition) { a } else { b }`",
            self.source.range(question.span),
        );
        // A chain `a ? b : c ? d : e` gives one diagnostic.
        loop {
            let branches = self.nested(Self::parse_pipeline).is_some()
                && self.take_symbol(Symbol::Colon).is_some()
                && self.nested(Self::parse_pipeline).is_some();
            if !branches || self.take_symbol(Symbol::Question).is_none() {
                return;
            }
        }
    }

    /// `|>` is the loosest operator, below `||` (06 §15.11).
    pub(crate) fn parse_pipeline(&mut self) -> Option<Expression> {
        let mut expression = self.parse_logical_or()?;
        let mut levels = 0;
        while self.take_symbol(Symbol::Pipeline).is_some() {
            levels += 1;
            if !self.enter() {
                self.leave(levels);
                return None;
            }
            // `x |> try` is the `try` of `x` (03 §09.05 "Propagation with
            // `try`").
            if self.take_keyword(Keyword::Try) {
                let span = Span {
                    start: expression.span.start,
                    end: self.previous().span.end,
                };
                expression = Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Unary {
                        operator: UnaryOperator::Try,
                        operand: Box::new(expression),
                    },
                    span,
                };
                continue;
            }
            let Some(mut right) = self.parse_logical_or() else {
                self.leave(levels);
                return None;
            };
            // `x |> match ($) { … }` is `match (x) { … }` (06 §15.08
            // "Pipelines").
            if let ExpressionKind::Match { scrutinee, arms } = &mut right.kind {
                if let Some(index) = self
                    .match_stages
                    .iter()
                    .position(|span| *span == scrutinee.span)
                {
                    self.match_stages.remove(index);
                    let span = Span {
                        start: expression.span.start,
                        end: right.span.end,
                    };
                    let stray: Vec<Span> = arms
                        .iter()
                        .flat_map(|arm| {
                            arm.guard
                                .iter()
                                .flat_map(stray_placeholders)
                                .chain(block_placeholders(&arm.block))
                        })
                        .collect();
                    for extra in self.unclaimed(stray) {
                        self.match_stage_error(
                            extra,
                            "the piped value fills the `match`'s subject; bind it in the arm's pattern",
                        );
                    }
                    **scrutinee = expression;
                    right.span = span;
                    expression = right;
                    continue;
                }
            }
            // `x |> f(mut $)` marks the piped value: it is `(mut x) |> f($)`,
            // so the call sees `f(mut x)` (03 §09.04.01). A `$` that comes
            // first, marked or not, is dropped, `(mut x) |> f()`, so the
            // stage stays a chain's step; a second `$` keeps it for P0011.
            if let ExpressionKind::Call { arguments, .. } = &mut right.kind {
                let placeholders = arguments
                    .iter()
                    .filter(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
                    .count();
                if placeholders == 1
                    && arguments
                        .first()
                        .is_some_and(|first| matches!(first.kind, ExpressionKind::Placeholder))
                {
                    arguments.remove(0);
                }
                if arguments.first().is_some_and(|first| {
                    matches!(&first.kind, ExpressionKind::Unary { operator: UnaryOperator::Mut | UnaryOperator::Move, operand } if matches!(operand.kind, ExpressionKind::Placeholder))
                }) {
                    let ExpressionKind::Unary { operator, .. } = arguments.remove(0).kind else {
                        unreachable!()
                    };
                    let span = expression.span;
                    expression = Expression {
                        id: self.node_id(),
                        kind: ExpressionKind::Unary {
                            operator,
                            operand: Box::new(expression),
                        },
                        span,
                    };
                }
                for argument in arguments.iter_mut() {
                    let ExpressionKind::Unary { operator, operand } = &mut argument.kind else {
                        continue;
                    };
                    if !matches!(operand.kind, ExpressionKind::Placeholder)
                        || !matches!(operator, UnaryOperator::Mut | UnaryOperator::Move)
                    {
                        continue;
                    }
                    let operator = *operator;
                    let placeholder = std::mem::replace(
                        operand.as_mut(),
                        Expression {
                            id: argument.id,
                            kind: ExpressionKind::Placeholder,
                            span: argument.span,
                        },
                    );
                    *argument = placeholder;
                    let span = expression.span;
                    expression = Expression {
                        id: self.node_id(),
                        kind: ExpressionKind::Unary {
                            operator,
                            operand: Box::new(expression),
                        },
                        span,
                    };
                    break;
                }
            }
            // `x |> f(a, $)` fills the one `$` with `x` (03 §09.04).
            if let ExpressionKind::Call { arguments, .. } = &right.kind {
                for extra in arguments
                    .iter()
                    .filter(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
                    .skip(1)
                {
                    self.error(
                        "P0011",
                        "a pipeline stage takes exactly one `$`; the piped value fills it",
                        self.source.range(extra.span),
                    );
                }
            }
            expression = self.binary(BinaryOperator::Pipeline, expression, right);
        }
        self.leave(levels);
        Some(expression)
    }

    pub(crate) fn parse_logical_or(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_logical_and,
            &[(Symbol::OrOr, BinaryOperator::Or)],
        )
    }

    pub(crate) fn parse_logical_and(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_equality,
            &[(Symbol::AndAnd, BinaryOperator::And)],
        )
    }

    pub(crate) fn parse_equality(&mut self) -> Option<Expression> {
        let mut expression = self.parse_relational()?;
        let operator = if self.take_symbol(Symbol::Equal).is_some() {
            Some(BinaryOperator::Equal)
        } else if self.take_symbol(Symbol::NotEqual).is_some() {
            Some(BinaryOperator::NotEqual)
        } else {
            None
        };
        if let Some(operator) = operator {
            let right = self.parse_relational()?;
            expression = self.binary(operator, expression, right);
            if self.at_symbol(Symbol::Equal) || self.at_symbol(Symbol::NotEqual) {
                self.unexpected("equality comparisons cannot be chained");
            }
        }
        Some(expression)
    }

    pub(crate) fn parse_relational(&mut self) -> Option<Expression> {
        let mut expression = self.parse_bit_or()?;
        // `value is pattern`, at the precedence of a comparison (06 §15.11).
        if self.take_keyword(Keyword::Is) {
            let pattern = self.parse_or_pattern()?;
            let span = Span {
                start: expression.span.start,
                end: pattern.span.end,
            };
            return Some(Expression {
                id: self.node_id(),
                kind: ExpressionKind::Is {
                    value: Box::new(expression),
                    pattern,
                },
                span,
            });
        }
        // `x <<= 1` and `x >>= 1` are compound assignments, not comparisons.
        let operator = if self.at_shift_assignment().is_some() {
            None
        } else if self.take_symbol(Symbol::Less).is_some() {
            Some(BinaryOperator::Less)
        } else if self.take_symbol(Symbol::LessEqual).is_some() {
            Some(BinaryOperator::LessEqual)
        } else if self.take_symbol(Symbol::Greater).is_some() {
            Some(BinaryOperator::Greater)
        } else if self.take_symbol(Symbol::GreaterEqual).is_some() {
            Some(BinaryOperator::GreaterEqual)
        } else {
            None
        };
        if let Some(operator) = operator {
            let right = self.parse_bit_or()?;
            expression = self.binary(operator, expression, right);
            if self.at_symbol(Symbol::Less)
                || self.at_symbol(Symbol::LessEqual)
                || self.at_symbol(Symbol::Greater)
                || self.at_symbol(Symbol::GreaterEqual)
            {
                self.unexpected("relational comparisons cannot be chained");
            }
        }
        Some(expression)
    }

    pub(crate) fn parse_bit_or(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_bit_xor,
            &[(Symbol::Pipe, BinaryOperator::BitOr)],
        )
    }

    pub(crate) fn parse_bit_xor(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_bit_and,
            &[(Symbol::Caret, BinaryOperator::BitXor)],
        )
    }

    pub(crate) fn parse_bit_and(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_shift,
            &[(Symbol::Ampersand, BinaryOperator::BitAnd)],
        )
    }

    /// `a << n` and `a >> n`: each operator is two `<` or `>` tokens with
    /// nothing between them, so `Vec<Vec<T>>` lexes as it always has
    /// (06 §15.11).
    pub(crate) fn parse_shift(&mut self) -> Option<Expression> {
        let mut expression = self.parse_additive()?;
        let mut levels = 0;
        while let Some(operator) = self.at_shift() {
            self.bump();
            self.bump();
            levels += 1;
            if !self.enter() {
                self.leave(levels);
                return None;
            }
            let Some(right) = self.parse_additive() else {
                self.leave(levels);
                return None;
            };
            expression = self.binary(operator, expression, right);
        }
        self.leave(levels);
        Some(expression)
    }

    /// The shift whose two tokens start here: `<` `<` or `>` `>`, adjacent.
    pub(crate) fn at_shift(&self) -> Option<BinaryOperator> {
        self.adjacent_pair(&[
            (Symbol::Less, Symbol::Less, BinaryOperator::ShiftLeft),
            (Symbol::Greater, Symbol::Greater, BinaryOperator::ShiftRight),
        ])
    }

    /// The shift of a compound assignment whose two tokens start here:
    /// `<` `<=` or `>` `>=`, adjacent.
    pub(crate) fn at_shift_assignment(&self) -> Option<BinaryOperator> {
        self.adjacent_pair(&[
            (Symbol::Less, Symbol::LessEqual, BinaryOperator::ShiftLeft),
            (
                Symbol::Greater,
                Symbol::GreaterEqual,
                BinaryOperator::ShiftRight,
            ),
        ])
    }

    fn adjacent_pair(&self, pairs: &[(Symbol, Symbol, BinaryOperator)]) -> Option<BinaryOperator> {
        let (first, second) = (self.current(), self.peek_n(1));
        if first.span.end != second.span.start {
            return None;
        }
        pairs.iter().find_map(|(a, b, operator)| {
            (first.kind == TokenKind::Symbol(*a) && second.kind == TokenKind::Symbol(*b))
                .then_some(*operator)
        })
    }

    pub(crate) fn parse_additive(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_multiplicative,
            &[
                (Symbol::Plus, BinaryOperator::Add),
                (Symbol::Minus, BinaryOperator::Subtract),
            ],
        )
    }

    pub(crate) fn parse_multiplicative(&mut self) -> Option<Expression> {
        self.parse_left_associative(
            Self::parse_unary,
            &[
                (Symbol::Star, BinaryOperator::Multiply),
                (Symbol::Slash, BinaryOperator::Divide),
                (Symbol::Percent, BinaryOperator::Remainder),
            ],
        )
    }

    pub(crate) fn parse_left_associative(
        &mut self,
        next: fn(&mut Self) -> Option<Expression>,
        operators: &[(Symbol, BinaryOperator)],
    ) -> Option<Expression> {
        let mut expression = next(self)?;
        // Each operator wraps the chain so far one level deeper.
        let mut levels = 0;
        while let Some((_, operator)) = operators
            .iter()
            .find(|(symbol, _)| self.at_symbol(*symbol))
            .copied()
        {
            self.bump();
            levels += 1;
            if !self.enter() {
                self.leave(levels);
                return None;
            }
            let Some(right) = next(self) else {
                self.leave(levels);
                return None;
            };
            expression = self.binary(operator, expression, right);
        }
        self.leave(levels);
        Some(expression)
    }

    pub(crate) fn parse_unary(&mut self) -> Option<Expression> {
        // `&x`, `&mut x` and `*x` are no expressions (02 §06.01.07): each
        // is a syntax error, and the operand is read as if unwritten.
        while let TokenKind::Symbol(symbol @ (Symbol::Ampersand | Symbol::Star)) =
            self.current().kind
        {
            let written = self.bump().span;
            let found = if symbol == Symbol::Star { "*" } else { "&" };
            self.old_form(written, "an expression", found);
            if symbol == Symbol::Ampersand {
                self.take_keyword(Keyword::Mut);
            }
        }
        let (operator, start) = match self.current().kind {
            TokenKind::Symbol(Symbol::Bang) => (Some(UnaryOperator::Not), self.bump().span.start),
            TokenKind::Symbol(Symbol::Plus) => {
                (Some(UnaryOperator::Positive), self.bump().span.start)
            }
            TokenKind::Symbol(Symbol::Minus) => {
                (Some(UnaryOperator::Negative), self.bump().span.start)
            }
            TokenKind::Keyword(Keyword::Try) => return self.parse_prefix_try(),
            _ => (None, self.current().span.start),
        };
        if let Some(operator) = operator {
            let operand = self.nested(Self::parse_unary)?;
            let span = Span {
                start,
                end: operand.span.end,
            };
            Some(Expression {
                id: self.node_id(),
                kind: ExpressionKind::Unary {
                    operator,
                    operand: Box::new(operand),
                },
                span,
            })
        } else {
            self.parse_postfix()
        }
    }

    /// `try expr`, the removed prefix form of `expr |> try` (03 §09.05
    /// "Propagation with `try`"): P0031, whose proven repair writes the
    /// stage. The tree is the stage's, so the rest of the file checks.
    fn parse_prefix_try(&mut self) -> Option<Expression> {
        let before = self
            .position
            .checked_sub(1)
            .map(|at| self.tokens[at].kind.clone());
        let word = self.bump().span;
        let operand = self.nested(Self::parse_unary)?;
        let span = Span {
            start: word.start,
            end: operand.span.end,
        };
        let text = self.source.text();
        let written = &text[operand.span.start as usize..operand.span.end as usize];
        // `try (a |> b)` is `a |> b |> try`: the pipe is left-associative.
        let value = match &operand.kind {
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                ..
            } if written.starts_with('(') && written.ends_with(')') => {
                written[1..written.len() - 1].trim()
            }
            _ => written,
        };
        // The stage binds looser than any operator next to it but `?`, `:`,
        // `|>` and the separators.
        let loose_before = match &before {
            None => true,
            Some(TokenKind::Symbol(symbol)) => matches!(
                symbol,
                Symbol::LeftParen
                    | Symbol::LeftBrace
                    | Symbol::LeftBracket
                    | Symbol::Comma
                    | Symbol::Semicolon
                    | Symbol::RightBrace
                    | Symbol::Assign
                    | Symbol::PlusEqual
                    | Symbol::MinusEqual
                    | Symbol::StarEqual
                    | Symbol::SlashEqual
                    | Symbol::PercentEqual
                    | Symbol::CaretEqual
                    | Symbol::AmpersandEqual
                    | Symbol::PipeEqual
                    | Symbol::FatArrow
                    | Symbol::Question
                    | Symbol::Colon
                    | Symbol::Pipeline
            ),
            Some(TokenKind::Keyword(keyword)) => matches!(keyword, Keyword::Return),
            Some(_) => false,
        };
        let loose_after = match &self.current().kind {
            TokenKind::Eof => true,
            TokenKind::Symbol(symbol) => matches!(
                symbol,
                Symbol::RightParen
                    | Symbol::RightBrace
                    | Symbol::RightBracket
                    | Symbol::Comma
                    | Symbol::Semicolon
                    | Symbol::Question
                    | Symbol::Colon
                    | Symbol::Pipeline
            ),
            _ => false,
        };
        let replacement = if loose_before && loose_after {
            format!("{value} |> try")
        } else {
            format!("({value} |> try)")
        };
        let mut diagnostic = Diagnostic::error(
            "P0031",
            format!("`try` is a pipeline stage: write `{replacement}`"),
            self.source.range(word),
        );
        diagnostic.repairs.push(Repair {
            label: format!("write `{replacement}`"),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range: self.source.range(span),
                replacement,
            }],
        });
        self.diagnostics.push(diagnostic);
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Unary {
                operator: UnaryOperator::Try,
                operand: Box::new(operand),
            },
            span,
        })
    }

    /// One call argument: `[mut | move] ($ | expression)` (06 §15.16
    /// `argument`). `move` followed by a lambda is a `move` lambda.
    fn parse_argument(&mut self) -> Option<Expression> {
        let mark = match self.current().kind {
            TokenKind::Keyword(Keyword::Mut) => Some(UnaryOperator::Mut),
            TokenKind::Keyword(Keyword::Move) if !self.move_starts_lambda() => {
                Some(UnaryOperator::Move)
            }
            _ => None,
        };
        let start = self.current().span.start;
        if mark.is_some() {
            self.bump();
        }
        let operand = if mark.is_none() && self.starts_field_shorthand() {
            self.parse_field_shorthand(true)?
        } else if self.at_symbol(Symbol::Dollar) {
            let span = self.bump().span;
            Expression {
                id: self.node_id(),
                kind: ExpressionKind::Placeholder,
                span,
            }
        } else {
            self.parse_expression()?
        };
        let Some(operator) = mark else {
            return Some(operand);
        };
        let span = Span {
            start,
            end: operand.span.end,
        };
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Unary {
                operator,
                operand: Box::new(operand),
            },
            span,
        })
    }

    /// Whether the cursor is at `.field`: a field is named in lower case,
    /// and `.Variant` is a variant (06 §15.08 "Field shorthand").
    /// `.Name`: a variant of the expected union (01 §05.03 "Cheap
    /// variants"). Names are enforced, so a capital tells it from a field.
    pub(crate) fn starts_dot_variant(&self) -> bool {
        self.at_symbol(Symbol::Dot)
            && self.peek_n(1).kind == TokenKind::Identifier
            && self
                .source
                .slice(self.peek_n(1).span)
                .and_then(|name| name.chars().next())
                .is_some_and(char::is_uppercase)
    }

    /// `.None`, `.Some(n)` or `.Overflow { at: at }`.
    fn parse_dot_variant(&mut self) -> Option<Expression> {
        let start = self.bump().span.start;
        let name = self.take_identifier()?;
        let payload = if self.take_symbol(Symbol::LeftParen).is_some() {
            let mut arguments = Vec::new();
            while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
                arguments.push(self.parse_expression()?);
                if self.take_symbol(Symbol::Comma).is_none() {
                    break;
                }
            }
            self.expect_symbol(
                Symbol::RightParen,
                "expected `,` or `)` after the variant's fields",
            );
            VariantArguments::Positional(arguments)
        } else if self.at_symbol(Symbol::LeftBrace) {
            let record = self.parse_record_expression(start, None)?;
            match record.kind {
                ExpressionKind::Record { fields, .. } => VariantArguments::Record(fields),
                _ => return None,
            }
        } else {
            VariantArguments::None
        };
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Variant { name, payload },
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    fn starts_field_shorthand(&self) -> bool {
        self.at_symbol(Symbol::Dot)
            && self.peek_n(1).kind == TokenKind::Identifier
            && self
                .source
                .slice(self.peek_n(1).span)
                .and_then(|name| name.chars().next())
                .is_some_and(|first| first.is_lowercase() || first == '_')
    }

    /// An expression that starts with `.field`: the lambda of one
    /// parameter whose body is the whole expression, with its span (06
    /// §15.08 "Field shorthand"). Only a call's argument may be one
    /// (P0029), and it reads the parameter once (P0030); the repair of
    /// each writes the lambda.
    fn parse_field_shorthand(&mut self, argument: bool) -> Option<Expression> {
        let start = self.current().span.start;
        let outer = self.shorthand.replace(Shorthand { dots: Vec::new() });
        let body = self.parse_expression();
        let shorthand = std::mem::replace(&mut self.shorthand, outer)?;
        let body = body?;
        let span = Span {
            start,
            end: body.span.end,
        };
        let dot = Span {
            start,
            end: start + 1,
        };
        if !argument || shorthand.dots.len() > 1 {
            let lambda = self.shorthand_lambda(span, &shorthand.dots);
            let (code, message, at) = if argument {
                (
                    "P0030",
                    format!("a field shorthand reads its value once; write the lambda: `{lambda}`"),
                    Span {
                        start: shorthand.dots[1],
                        end: shorthand.dots[1] + 1,
                    },
                )
            } else {
                (
                    "P0029",
                    format!("a field shorthand is a call's argument; write the lambda: `{lambda}`"),
                    dot,
                )
            };
            let mut diagnostic = Diagnostic::error(code, message, self.source.range(at));
            diagnostic.repairs.push(Repair {
                label: format!("write `{lambda}`"),
                certainty: RepairCertainty::Proven,
                edits: vec![TextEdit {
                    range: self.source.range(span),
                    replacement: lambda,
                }],
            });
            self.diagnostics.push(diagnostic);
        }
        let parameter = Parameter {
            id: self.node_id(),
            name: SHORTHAND_PARAMETER.to_owned(),
            ty: None,
            mode: ParameterMode::Read,
            mutable: false,
            span: dot,
        };
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Lambda {
                is_move: false,
                parameters: vec![parameter],
                body: Block {
                    span: body.span,
                    statements: vec![Statement::Return {
                        span: body.span,
                        value: Some(Box::new(body)),
                    }],
                    tail: None,
                },
                parameter_spans: span,
            },
            span,
        })
    }

    /// The lambda a field shorthand at `span` is: `(p) => p.health`, with
    /// a parameter name the text doesn't use.
    fn shorthand_lambda(&self, span: Span, dots: &[u32]) -> String {
        let text = &self.source.text()[span.start as usize..span.end as usize];
        let used = |name: &str| {
            text.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == name)
        };
        let name = ["p", "q", "r", "item", "value"]
            .into_iter()
            .find(|name| !used(name))
            .unwrap_or("item0");
        let mut body = String::new();
        let mut from = 0;
        for dot in dots {
            let at = (dot - span.start) as usize;
            body.push_str(&text[from..at]);
            body.push_str(name);
            from = at;
        }
        body.push_str(&text[from..]);
        format!("({name}) => {body}")
    }

    /// Whether the `move` at the cursor starts a `move` lambda.
    pub(crate) fn move_starts_lambda(&self) -> bool {
        self.looks_like_lambda_after(1)
    }

    pub(crate) fn parse_postfix(&mut self) -> Option<Expression> {
        let expression = self.parse_primary()?;
        // Each call, field or index wraps the chain so far one level deeper.
        let mut levels = 0;
        let result = self.parse_postfix_chain(expression, &mut levels);
        self.leave(levels);
        result
    }

    fn parse_postfix_chain(
        &mut self,
        mut expression: Expression,
        levels: &mut usize,
    ) -> Option<Expression> {
        loop {
            if self.at_symbol(Symbol::LeftParen)
                || self.at_symbol(Symbol::Dot)
                || self.at_symbol(Symbol::LeftBracket)
            {
                *levels += 1;
                if !self.enter() {
                    return None;
                }
            }
            if self.take_symbol(Symbol::LeftParen).is_some() {
                let mut arguments = Vec::new();
                while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
                    if self.at_symbol(Symbol::Underscore) {
                        self.unexpected(
                            "`_` is not a placeholder; use `$` for partial application, as in `f($, 1)`",
                        );
                        self.bump();
                    } else {
                        arguments.push(self.parse_argument()?);
                    }
                    if self.take_symbol(Symbol::Comma).is_none() {
                        break;
                    }
                }
                self.expect_symbol(Symbol::RightParen, "expected `)` after arguments");
                let span = Span {
                    start: expression.span.start,
                    end: self.previous().span.end,
                };
                expression = Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Call {
                        callee: Box::new(expression),
                        arguments,
                    },
                    span,
                };
            } else if self.take_symbol(Symbol::Dot).is_some() {
                let (name, name_span) =
                    self.expect_member_name("expected a field name after `.`")?;
                expression = Expression {
                    id: self.node_id(),
                    span: Span {
                        start: expression.span.start,
                        end: name_span.end,
                    },
                    kind: ExpressionKind::Field {
                        value: Box::new(expression),
                        name,
                    },
                };
            } else if self.at_symbol(Symbol::Colon)
                && self.peek_n(1).kind == TokenKind::Symbol(Symbol::Colon)
            {
                expression = self.parse_turbofish(expression)?;
            } else if self.take_symbol(Symbol::LeftBracket).is_some() {
                let index = self.parse_range_or_expression()?;
                self.expect_symbol(Symbol::RightBracket, "expected `]` after index");
                expression = Expression {
                    id: self.node_id(),
                    span: Span {
                        start: expression.span.start,
                        end: self.previous().span.end,
                    },
                    kind: ExpressionKind::Index {
                        value: Box::new(expression),
                        index: Box::new(index),
                    },
                };
            } else {
                break;
            }
        }
        Some(expression)
    }

    /// An index, a `for` loop's iterable or a parenthesized expression: an
    /// expression, or a range `a..b` of two additive expressions (06 §15.10).
    pub(crate) fn parse_range_or_expression(&mut self) -> Option<Expression> {
        // A range's start is additive; anything else is a whole expression,
        // so `a < b..c` leaves `..` unparsed (P0001).
        let saved = (
            self.position,
            self.diagnostics.len(),
            self.next_id,
            self.reported_too_deep,
        );
        let expression = self.parse_additive();
        if expression.is_none() || !self.at_symbol(Symbol::DotDot) {
            self.position = saved.0;
            self.diagnostics.truncate(saved.1);
            self.next_id = saved.2;
            self.reported_too_deep = saved.3;
            return self.parse_expression();
        }
        let expression = expression?;
        self.bump();
        let end = self.parse_additive()?;
        Some(Expression {
            id: self.node_id(),
            span: Span {
                start: expression.span.start,
                end: end.span.end,
            },
            kind: ExpressionKind::Range {
                start: Box::new(expression),
                end: Box::new(end),
            },
        })
    }

    /// Whether a `..` comes before the `)` that closes the group just
    /// opened, outside any bracket nested in it.
    fn range_before_close(&self) -> bool {
        let mut depth = 0usize;
        for offset in 0.. {
            match &self.peek_n(offset).kind {
                TokenKind::Eof => return false,
                TokenKind::Symbol(Symbol::DotDot) if depth == 0 => return true,
                TokenKind::Symbol(Symbol::LeftParen | Symbol::LeftBracket | Symbol::LeftBrace) => {
                    depth += 1;
                }
                TokenKind::Symbol(
                    Symbol::RightParen | Symbol::RightBracket | Symbol::RightBrace,
                ) => match depth.checked_sub(1) {
                    Some(inner) => depth = inner,
                    None => return false,
                },
                _ => {}
            }
        }
        false
    }

    /// `value::<A, B>` after a name or a field (06 §15.08 "Function calls").
    fn parse_turbofish(&mut self, value: Expression) -> Option<Expression> {
        self.bump();
        self.bump();
        if !matches!(
            value.kind,
            ExpressionKind::Name(_) | ExpressionKind::Field { .. }
        ) {
            self.unexpected("`::<...>` follows a function or method name");
            return None;
        }
        if !self.at_symbol(Symbol::Less) {
            self.unexpected("expected `<` after `::`, as in `sizeOf::<Vec3>()`");
            return None;
        }
        let (arguments, _) = self.parse_type_arguments(false)?;
        Some(Expression {
            id: self.node_id(),
            span: Span {
                start: value.span.start,
                end: self.previous().span.end,
            },
            kind: ExpressionKind::Turbofish {
                value: Box::new(value),
                arguments,
            },
        })
    }

    /// `[a, b, c]` (06 §15.16 `array_literal`), with a `,` after the last
    /// element allowed.
    fn parse_array_literal(&mut self) -> Option<Expression> {
        let start = self.bump().span.start;
        let mut elements = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightBracket) {
            elements.push(self.parse_expression()?);
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.expect_symbol(
            Symbol::RightBracket,
            "expected `,` or `]` in an array literal",
        );
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::ArrayLiteral(elements),
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    pub(crate) fn parse_primary(&mut self) -> Option<Expression> {
        let token = self.current().clone();
        match token.kind {
            TokenKind::IntegerLiteral { .. }
            | TokenKind::FloatLiteral { .. }
            | TokenKind::StringLiteral(_)
            | TokenKind::CharacterLiteral(_)
            | TokenKind::BooleanLiteral(_) => {
                let literal = self.parse_literal()?;
                Some(Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Literal(literal),
                    span: token.span,
                })
            }
            TokenKind::InterpolatedString(pieces) => {
                self.bump();
                Some(self.interpolated_string(&pieces, token.span))
            }
            TokenKind::Identifier if self.looks_like_typed_record() => {
                let type_path = self.parse_path()?;
                self.parse_record_expression(token.span.start, Some(type_path))
            }
            TokenKind::Identifier => {
                let name = self.take_identifier()?;
                Some(Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Name(name),
                    span: token.span,
                })
            }
            TokenKind::Keyword(Keyword::Self_) if self.looks_like_typed_record() => {
                let type_path = self.parse_path()?;
                self.parse_record_expression(token.span.start, Some(type_path))
            }
            // `Self` heads a path as a type name does (01 §05.04.01); the
            // resolver gives it the impl's type.
            TokenKind::Keyword(Keyword::Self_) => {
                let span = self.bump().span;
                Some(Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Name("Self".to_owned()),
                    span,
                })
            }
            // `this` is valid as an expression — it's the receiver parameter (type: &Self).
            TokenKind::Keyword(Keyword::This) => {
                let span = self.bump().span;
                Some(Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Name("this".to_owned()),
                    span,
                })
            }
            TokenKind::Keyword(Keyword::Move) => {
                let start = self.bump().span.start;
                if !self.looks_like_lambda() {
                    self.unexpected("expected a lambda after `move`");
                    return None;
                }
                self.parse_lambda(true, start)
            }
            TokenKind::Symbol(Symbol::LeftParen) => {
                if self.looks_like_lambda() {
                    return self.parse_lambda(false, token.span.start);
                }
                self.bump();
                // `()` is the `unit` value (06 §15.16 `primary_expression`).
                if self.take_symbol(Symbol::RightParen).is_some() {
                    return Some(Expression {
                        id: self.node_id(),
                        kind: ExpressionKind::Literal(Literal::Unit),
                        span: Span {
                            start: token.span.start,
                            end: self.previous().span.end,
                        },
                    });
                }
                // `(a..b)` is a range as a value (02 §07.06.04 "Sequences").
                // Only a `..` before the matching `)` tries one, so nested
                // parentheses are parsed once each.
                let expression = if self.range_before_close() {
                    self.parse_range_or_expression()?
                } else {
                    self.parse_expression()?
                };
                let range = matches!(expression.kind, ExpressionKind::Range { .. });
                // `(a, b, …)` is a tuple (06 §15.16 `tuple_expression`).
                if !range && self.take_symbol(Symbol::Comma).is_some() {
                    let mut elements = vec![expression];
                    while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
                        elements.push(self.parse_expression()?);
                        if self.take_symbol(Symbol::Comma).is_none() {
                            break;
                        }
                    }
                    self.expect_symbol(Symbol::RightParen, "expected `,` or `)` in a tuple");
                    let span = Span {
                        start: token.span.start,
                        end: self.previous().span.end,
                    };
                    if elements.len() < 2
                        || self
                            .source
                            .slice(span)
                            .is_some_and(|text| text.ends_with(",)"))
                    {
                        self.error(
                            "P0014",
                            "a tuple has two or more elements, as in `(1, true)`, and no trailing `,`",
                            self.source.range(span),
                        );
                    }
                    return Some(Expression {
                        id: self.node_id(),
                        kind: ExpressionKind::Tuple(elements),
                        span,
                    });
                }
                self.expect_symbol(Symbol::RightParen, "expected `)` after expression");
                Some(Expression {
                    id: self.node_id(),
                    span: Span {
                        start: token.span.start,
                        end: self.previous().span.end,
                    },
                    ..expression
                })
            }
            TokenKind::Symbol(Symbol::LeftBrace) => {
                self.parse_record_expression(token.span.start, None)
            }
            TokenKind::Symbol(Symbol::LeftBracket) => self.parse_array_literal(),
            TokenKind::Keyword(Keyword::If) => self.parse_if_expression(),
            TokenKind::Keyword(Keyword::Match) => self.parse_match_expression(),
            TokenKind::Symbol(Symbol::Dot) if self.starts_dot_variant() => self.parse_dot_variant(),
            TokenKind::Symbol(Symbol::Dot) if self.starts_field_shorthand() => {
                match &mut self.shorthand {
                    Some(shorthand) => {
                        shorthand.dots.push(token.span.start);
                        Some(Expression {
                            id: self.node_id(),
                            kind: ExpressionKind::Name(SHORTHAND_PARAMETER.to_owned()),
                            span: token.span,
                        })
                    }
                    None => self.parse_field_shorthand(false),
                }
            }
            TokenKind::Symbol(Symbol::Dollar) => {
                self.unexpected("`$` is a placeholder only as a call argument, as in `f($, 1)`");
                self.bump();
                None
            }
            TokenKind::Symbol(Symbol::Underscore) => {
                let span = self.current().span;
                self.bump();
                self.error(
                    "P0001",
                    "`_` is a pattern wildcard only; use `_` in a match arm, not as a standalone expression".to_string(),
                    self.source.range(span),
                );
                None
            }
            _ => {
                self.unexpected("expected an expression");
                None
            }
        }
    }

    pub(crate) fn parse_if_expression(&mut self) -> Option<Expression> {
        let keyword = self.bump().span;
        let start = keyword.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `if`");
        let condition = self.parse_expression()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after condition");
        let then_block = self.parse_block(true)?;
        if !self.take_keyword(Keyword::Else) {
            // At the `if` whose `else` is missing: in a chain, the last
            // `else if` (06 §15.10).
            let range = self.source.range(keyword);
            self.error(
                "P0001",
                "value-producing `if` expressions require `else`",
                range,
            );
            return None;
        }
        let else_block = if self.at_keyword(Keyword::If) {
            // `else if`: an `else` block whose value is the next `if`,
            // with its range (06 §15.10).
            let inner = self.parse_if_expression()?;
            let span = inner.span;
            Block {
                statements: Vec::new(),
                tail: Some(Box::new(inner)),
                span,
            }
        } else {
            self.parse_block(true)?
        };
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::If {
                condition: Box::new(condition),
                then_block,
                else_block,
            },
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// A `match`'s subject. `$` alone is the piped value of the stage the
    /// `match` is (06 §15.08 "Pipelines"); `parse_pipeline` takes it. A
    /// marked `$` or a `$` beside other code in the subject is `P0032`.
    fn parse_match_subject(&mut self) -> Option<Expression> {
        let marked = matches!(
            self.current().kind,
            TokenKind::Keyword(Keyword::Mut | Keyword::Move)
        ) && matches!(self.peek_n(1).kind, TokenKind::Symbol(Symbol::Dollar));
        if marked {
            let start = self.bump().span.start;
            let span = self.bump().span;
            self.match_stage_error(
                Span {
                    start,
                    end: span.end,
                },
                "a `match` subject has no mark; write `match ($)`",
            );
            self.match_stages.push(span);
            return Some(Expression {
                id: self.node_id(),
                kind: ExpressionKind::Placeholder,
                span,
            });
        }
        if self.at_symbol(Symbol::Dollar)
            && matches!(self.peek_n(1).kind, TokenKind::Symbol(Symbol::RightParen))
        {
            let span = self.bump().span;
            self.match_stages.push(span);
            return Some(Expression {
                id: self.node_id(),
                kind: ExpressionKind::Placeholder,
                span,
            });
        }
        let subject = self.parse_expression()?;
        for span in self.unclaimed(stray_placeholders(&subject)) {
            self.match_stage_error(
                span,
                "a `match` stage's subject is `$` alone; match the piped value with `match ($)`",
            );
        }
        Some(subject)
    }

    /// `spans` less the subjects of `match ($)` forms, which are reported
    /// on their own.
    fn unclaimed(&self, spans: Vec<Span>) -> Vec<Span> {
        spans
            .into_iter()
            .filter(|span| !self.match_stages.contains(span))
            .collect()
    }

    pub(crate) fn match_stage_error(&mut self, span: Span, message: &str) {
        self.error("P0032", message, self.source.range(span));
    }

    pub(crate) fn parse_match_expression(&mut self) -> Option<Expression> {
        let start = self.bump().span.start;
        self.expect_symbol(Symbol::LeftParen, "expected `(` after `match`");
        let scrutinee = self.parse_match_subject()?;
        self.expect_symbol(Symbol::RightParen, "expected `)` after scrutinee");
        self.expect_symbol(Symbol::LeftBrace, "expected `{` before match arms");
        let mut arms = Vec::new();
        loop {
            if self.at_symbol(Symbol::RightBrace) || self.at_eof() {
                break;
            }
            let arm_span_start = self.current().span.start;
            // An arm may start with `|` (06 §15.05 "Or-patterns").
            self.take_symbol(Symbol::Pipe);
            let pattern = self.parse_or_pattern()?;
            // `pattern if (condition) =>` (06 §15.05 "Guards").
            let guard = if self.take_keyword(Keyword::If) {
                self.expect_symbol(Symbol::LeftParen, "expected `(` after `if`");
                let condition = self.parse_expression()?;
                self.expect_symbol(Symbol::RightParen, "expected `)` after the guard");
                Some(condition)
            } else {
                None
            };
            self.expect_symbol(Symbol::FatArrow, "expected `=>` between pattern and body");
            let block = self.parse_block(true)?;
            self.no_semicolon_after_brace();
            arms.push(MatchArm {
                pattern,
                guard,
                block,
                span: Span {
                    start: arm_span_start,
                    end: self.previous().span.end,
                },
                from_let_else: false,
            });
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` after match arms");
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// A string literal with parts as the chain of `String.new`,
    /// `String.with` and `String.withText` calls, in written order (06
    /// §15.09). A call and a text piece have the literal's
    /// range, a part's borrow the part with its braces, and its names and
    /// fields the text inside them. A part's `String.with` callee has the
    /// part's range, so an error about its type argument (T0037) points at
    /// the part. Empty text pieces add no call.
    fn interpolated_string(&mut self, pieces: &[StringPiece], literal: Span) -> Expression {
        let mut chain = self.string_call("new", Vec::new(), literal, literal);
        for piece in pieces {
            let (method, argument) = match piece {
                StringPiece::Text(text) if text.is_empty() => continue,
                StringPiece::Text(text) => (
                    "withText",
                    Expression {
                        id: self.node_id(),
                        kind: ExpressionKind::Literal(Literal::String(text.clone())),
                        span: literal,
                    },
                ),
                StringPiece::Part(part) => self.formatted_part(*part),
            };
            let callee = match piece {
                StringPiece::Part(part) => Span {
                    start: part.start - 1,
                    end: part.end + 1,
                },
                StringPiece::Text(_) => literal,
            };
            chain = self.string_call(method, vec![chain, argument], callee, literal);
        }
        chain
    }

    /// The call that adds the part whose inner text is at `part`, and its
    /// argument: `with` and the part's value, or, for a part with a format
    /// (06 §15.09.05), `withText` and the value's text written with the
    /// format's calls (02 §07.06.14). Each call has the part's range with
    /// its braces, so an error about the value's type is at the part; a
    /// format that isn't one is P0035 at its text.
    fn formatted_part(&mut self, part: Span) -> (&'static str, Expression) {
        let braces = Span {
            start: part.start - 1,
            end: part.end + 1,
        };
        let Some(split) = crate::lexer::part_format(self.source, part) else {
            return ("with", self.interpolated_part(part, braces));
        };
        let value = self.interpolated_part(split.expression, braces);
        let Some(spec) = split.spec else {
            self.error(
                "P0035",
                "a part's format is an optional `<` or `>`, a width and `.` with decimals, as in `{value:>9.2}`",
                self.source.range(split.format),
            );
            return ("with", value);
        };
        let text = match spec.decimals {
            Some(decimals) => {
                let decimals = self.integer_literal(decimals, split.format);
                let callee = Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Field {
                        value: Box::new(value),
                        name: "toFixed".to_owned(),
                    },
                    span: braces,
                };
                Expression {
                    id: self.node_id(),
                    kind: ExpressionKind::Call {
                        callee: Box::new(callee),
                        arguments: vec![decimals],
                    },
                    span: braces,
                }
            }
            None => self.string_call("of", vec![value], braces, braces),
        };
        let text = match spec.width {
            Some(width) => {
                let width = self.integer_literal(width, split.format);
                let method = if spec.left { "padRight" } else { "padLeft" };
                self.string_call(method, vec![text, width], braces, braces)
            }
            None => text,
        };
        ("withText", text)
    }

    /// An integer literal of a part's format, with the format's range.
    fn integer_literal(&mut self, digits: String, span: Span) -> Expression {
        Expression {
            id: self.node_id(),
            kind: ExpressionKind::Literal(Literal::Integer(digits)),
            span,
        }
    }

    /// The value of the part whose expression's text is at `part` (06
    /// "String literals"): the expression parsed from the part's own
    /// tokens, so each node has the range of its text. `with`'s read
    /// parameter reads a place through a borrow and takes a temporary as it
    /// is (02 §06.01.06). An empty part is P0001.
    fn interpolated_part(&mut self, part: Span, braces: Span) -> Expression {
        self.part_expression(part, braces)
            .unwrap_or_else(|| Expression {
                id: self.node_id(),
                kind: ExpressionKind::Literal(Literal::String(String::new())),
                span: part,
            })
    }

    /// The one expression the part at `part` holds; `None` after its error.
    fn part_expression(&mut self, part: Span, braces: Span) -> Option<Expression> {
        let mut lexical = crate::lexer::lex_span(self.source, part);
        self.diagnostics.append(&mut lexical.diagnostics);
        if matches!(
            lexical.tokens.first().map(|token| &token.kind),
            Some(TokenKind::Eof)
        ) {
            let mut diagnostic = Diagnostic::error(
                "P0001",
                "a part of a string literal holds an expression, and this one is empty; write `\\{` for a brace",
                self.source.range(braces),
            );
            diagnostic.repairs.push(Repair {
                label: "write the brace as `\\{`".to_owned(),
                certainty: RepairCertainty::Suggested,
                edits: vec![TextEdit {
                    range: self.source.range(Span {
                        start: braces.start,
                        end: braces.start + 1,
                    }),
                    replacement: "\\{".to_owned(),
                }],
            });
            self.diagnostics.push(diagnostic);
            return None;
        }
        let mut tokens = lexical.tokens;
        super::methods::reserved_names(self.source, &mut tokens, &mut self.diagnostics);
        let outer = std::mem::replace(&mut self.tokens, tokens);
        let position = std::mem::replace(&mut self.position, 0);
        let expression = self.parse_expression();
        if expression.is_some() && !self.at_eof() {
            self.unexpected("expected `}` to end the part of the string literal");
        }
        self.tokens = outer;
        self.position = position;
        expression
    }

    /// `String.<method>(arguments)`: the call and `String` have the range
    /// `span`, the callee `callee`.
    fn string_call(
        &mut self,
        method: &str,
        arguments: Vec<Expression>,
        callee: Span,
        span: Span,
    ) -> Expression {
        let type_name = Expression {
            id: self.node_id(),
            kind: ExpressionKind::Name("String".to_owned()),
            span,
        };
        let callee = Expression {
            id: self.node_id(),
            kind: ExpressionKind::Field {
                value: Box::new(type_name),
                name: method.to_owned(),
            },
            span: callee,
        };
        Expression {
            id: self.node_id(),
            kind: ExpressionKind::Call {
                callee: Box::new(callee),
                arguments,
            },
            span,
        }
    }
}

/// The `$` in `expression` that no pipeline stage inside it fills: each is
/// out of place in a `match` stage (06 §15.08 "Pipelines").
fn stray_placeholders(expression: &Expression) -> Vec<Span> {
    let mut finder = Placeholders(Vec::new());
    finder.visit_expression(expression);
    finder.0
}

fn block_placeholders(block: &Block) -> Vec<Span> {
    let mut finder = Placeholders(Vec::new());
    finder.visit_block(block);
    finder.0
}

struct Placeholders(Vec<Span>);

impl<'ast> Visitor<'ast> for Placeholders {
    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Placeholder => self.0.push(expression.span),
            // A later stage's `$` is that stage's.
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                left,
                ..
            } => self.visit_expression(left),
            _ => walk_expression(self, expression),
        }
    }
}
