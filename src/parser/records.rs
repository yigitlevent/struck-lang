use super::*;

impl<'a> Parser<'a> {
    /// A match arm's pattern. At the top level a lone name is a variant.
    pub(crate) fn parse_pattern(&mut self) -> Option<Pattern> {
        self.parse_pattern_at(false)
    }

    /// An arm's or an `is` test's patterns: one, or several joined by `|`
    /// (06 §15.05 "Or-patterns"). A name bound in each takes the node of
    /// its first binding, so every stage sees one local.
    pub(crate) fn parse_or_pattern(&mut self) -> Option<Pattern> {
        let first = self.parse_pattern()?;
        if !self.at_symbol(Symbol::Pipe) {
            return Some(first);
        }
        let start = first.span.start;
        let mut alternatives = vec![first];
        while self.take_symbol(Symbol::Pipe).is_some() {
            alternatives.push(self.parse_pattern()?);
        }
        let mut nodes = std::collections::HashMap::new();
        for alternative in &mut alternatives {
            share_binding_nodes(alternative, &mut nodes);
        }
        Some(Pattern {
            id: self.node_id(),
            kind: PatternKind::Or(alternatives),
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// A pattern; `nested` inside a field or element, where a lone name
    /// binds and `_` ignores.
    fn parse_pattern_at(&mut self, nested: bool) -> Option<Pattern> {
        let start = self.current().span.start;
        let kind = self.nested(|parser| parser.parse_pattern_kind(nested))?;
        Some(Pattern {
            id: self.node_id(),
            kind,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    fn parse_pattern_kind(&mut self, nested: bool) -> Option<PatternKind> {
        if self.take_keyword(Keyword::Move) {
            return Some(PatternKind::Move(Box::new(self.parse_pattern_at(nested)?)));
        }
        if self.take_keyword(Keyword::Copy) {
            return Some(PatternKind::Copy(Box::new(self.parse_pattern_at(nested)?)));
        }

        if self.at_symbol(Symbol::Underscore) {
            let span = self.bump().span;
            if nested {
                return Some(PatternKind::Ignore);
            }
            // No wildcard arm: matching is exhaustive (settled design).
            self.error(
                "P0016",
                "`_` is not a pattern — matching is exhaustive and has no wildcard".to_string(),
                self.source.range(span),
            );
            return None;
        }

        // `mut name` binds a writable part (02 §06.01.06).
        if self.take_keyword(Keyword::Mut) {
            let (name, _) = self.expect_identifier("expected identifier after `mut`")?;
            return Some(PatternKind::Reference {
                mutable: true,
                name,
            });
        }

        // `ref name` and `ref mut name` borrow the matched place.
        if self.at_keyword(Keyword::Ref) {
            self.removed_ref(true);
            let mutable = self.take_keyword(Keyword::Mut);
            let (name, _) = self.expect_identifier("expected identifier after `ref`")?;
            return Some(PatternKind::Reference { mutable, name });
        }

        if let Some(literal) = self.take_signed_literal("a match pattern") {
            return Some(PatternKind::Literal(literal));
        }

        // `(a, b, ...)`: at least two elements.
        if self.at_symbol(Symbol::LeftParen) {
            let start = self.bump().span.start;
            let elements = self.parse_pattern_list()?;
            if elements.len() < 2 {
                self.error(
                    "P0017",
                    "a tuple pattern needs at least two elements",
                    self.source.range(Span {
                        start,
                        end: self.previous().span.end,
                    }),
                );
            }
            return Some(PatternKind::Tuple(elements));
        }

        // `{ side }`: the anonymous record variant with exactly these fields.
        if self.at_symbol(Symbol::LeftBrace) {
            return Some(PatternKind::Record(self.parse_field_patterns()?));
        }

        // `.Name`: a variant of the matched value's union, also where a lone
        // name would bind (01 §05.03 "Cheap variants").
        let dotted = self.take_symbol(Symbol::Dot).is_some();
        let (first, _) = self.expect_identifier("expected a pattern")?;
        let mut path = vec![first];
        while !dotted && self.take_symbol(Symbol::Dot).is_some() {
            path.push(self.expect_identifier("expected path segment after `.`")?.0);
        }

        // `Some(n)`: the variant's one field, by position.
        if self.take_symbol(Symbol::LeftParen).is_some() {
            let elements = self.parse_pattern_list()?;
            return Some(PatternKind::Variant {
                path,
                payload: VariantPayload::Positional(elements),
            });
        }
        if self.at_symbol(Symbol::LeftBrace) {
            return Some(PatternKind::Variant {
                path,
                payload: VariantPayload::Record(self.parse_field_patterns()?),
            });
        }
        // `Circle c`: binds the payload.
        if matches!(self.current().kind, TokenKind::Identifier) {
            let (name, span) = self.expect_identifier("expected a payload binding")?;
            return Some(PatternKind::Variant {
                path,
                payload: VariantPayload::Binding(name, self.node_id(), span),
            });
        }
        if nested && !dotted && path.len() == 1 {
            return Some(PatternKind::Binding {
                name: path.remove(0),
            });
        }
        Some(PatternKind::Variant {
            path,
            payload: VariantPayload::None,
        })
    }

    /// The elements of a `(...)` pattern list, after the `(`, through the `)`.
    fn parse_pattern_list(&mut self) -> Option<Vec<Pattern>> {
        let mut elements = Vec::new();
        while !self.at_symbol(Symbol::RightParen) && !self.at_eof() {
            elements.push(self.parse_pattern_at(true)?);
            if !self.at_symbol(Symbol::RightParen) {
                self.expect_symbol(Symbol::Comma, "expected `,` or `)` in tuple pattern");
            }
        }
        self.expect_symbol(Symbol::RightParen, "expected `)` in tuple pattern");
        Some(elements)
    }

    /// `{ f, f: p, ... }`, starting at the `{`.
    fn parse_field_patterns(&mut self) -> Option<Vec<FieldPattern>> {
        self.bump();
        let mut fields = Vec::new();
        while !self.at_symbol(Symbol::RightBrace) && !self.at_eof() {
            let (name, span) = self.expect_identifier("expected field name in record pattern")?;
            let pattern = if self.take_symbol(Symbol::Colon).is_some() {
                Some(self.parse_pattern_at(true)?)
            } else {
                None
            };
            fields.push(FieldPattern {
                id: self.node_id(),
                name,
                pattern,
                span: Span {
                    start: span.start,
                    end: self.previous().span.end,
                },
            });
            if self.at_symbol(Symbol::RightBrace) {
                break;
            }
            self.expect_symbol(Symbol::Comma, "expected `,` between field patterns");
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` in record pattern");
        Some(fields)
    }

    pub(crate) fn parse_record_expression(
        &mut self,
        start: u32,
        type_path: Option<Vec<String>>,
    ) -> Option<Expression> {
        self.expect_symbol(Symbol::LeftBrace, "expected `{` in record expression");
        let mut fields = Vec::new();
        let mut has_update = false;
        loop {
            if self.at_symbol(Symbol::RightBrace) || self.at_eof() {
                break;
            }
            if self.at_symbol(Symbol::Ellipsis) {
                let ellipsis_span = self.source.range(self.current().span);
                if has_update {
                    self.bump();
                    let _ = self.parse_expression();
                    self.error(
                        "P0019",
                        "unexpected duplicate spread `...` in record — only one trailing `...base` is allowed".to_string(),
                        ellipsis_span,
                    );
                    continue;
                }
                self.bump();
                fields.push(RecordInitializer::Update(self.parse_expression()?));
                has_update = true;
            } else {
                let (name, name_span) = self.expect_identifier("expected a field name")?;
                self.expect_symbol(Symbol::Colon, "expected `:` after field name");
                fields.push(RecordInitializer::Field {
                    name,
                    name_span,
                    value: self.parse_expression()?,
                });
            }
            // Check for duplicate spread before the semicolon break handles the no-semicolon case
            if has_update && self.at_symbol(Symbol::Ellipsis) {
                let ellipsis_span = self.source.range(self.current().span);
                self.bump();
                let _ = self.parse_expression();
                self.error(
                    "P0019",
                    "unexpected duplicate spread `...` in record — only one trailing `...base` is allowed".to_string(),
                    ellipsis_span,
                );
                continue;
            }
            if self.take_symbol(Symbol::Semicolon).is_none() {
                break;
            }
            // After a `;`, if we already have a spread, error: spread must be trailing
            if has_update {
                if self.at_symbol(Symbol::RightBrace) || self.at_eof() {
                    break;
                }
                let diag_span = self.source.range(self.previous().span);
                self.error(
                    "P0020",
                    "`...base` must be the last entry in a record expression".to_string(),
                    diag_span,
                );
                break;
            }
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` after record fields");
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Record { type_path, fields },
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// A literal if the current token is one, consumed; otherwise nothing.
    /// `place` names where it is, for a literal with parts (P0026).
    pub(crate) fn take_literal(&mut self, place: &str) -> Option<Literal> {
        self.plain_literal_only(place);
        let is_literal = matches!(
            self.current().kind,
            TokenKind::IntegerLiteral { .. }
                | TokenKind::FloatLiteral { .. }
                | TokenKind::StringLiteral(_)
                | TokenKind::CharacterLiteral(_)
                | TokenKind::BooleanLiteral(_)
        );
        if is_literal {
            self.parse_literal()
        } else {
            None
        }
    }

    /// A literal, or a numeric literal after a `-` (`-1`, `-0.5`), as in a
    /// literal variant or pattern. The sign is kept in the literal's text.
    pub(crate) fn take_signed_literal(&mut self, place: &str) -> Option<Literal> {
        let negative = self.at_symbol(Symbol::Minus)
            && matches!(
                self.peek_n(1).kind,
                TokenKind::IntegerLiteral { .. } | TokenKind::FloatLiteral { .. }
            );
        if !negative {
            return self.take_literal(place);
        }
        self.bump();
        Some(match self.parse_literal()? {
            Literal::Integer(raw) => Literal::Integer(format!("-{raw}")),
            Literal::Float(raw) => Literal::Float(format!("-{raw}")),
            other => other,
        })
    }

    pub(crate) fn parse_literal(&mut self) -> Option<Literal> {
        let token = self.bump();
        Some(match token.kind {
            TokenKind::IntegerLiteral {
                text: Some(text), ..
            } => Literal::Integer(text),
            TokenKind::IntegerLiteral { .. } => {
                Literal::Integer(self.source.slice(token.span)?.to_owned())
            }
            TokenKind::FloatLiteral { .. } => {
                Literal::Float(self.source.slice(token.span)?.to_owned())
            }
            TokenKind::StringLiteral(value) => Literal::String(value),
            TokenKind::CharacterLiteral(value) => Literal::Character(value),
            TokenKind::BooleanLiteral(value) => Literal::Boolean(value),
            _ => return None,
        })
    }

    pub(crate) fn parse_path(&mut self) -> Option<Vec<String>> {
        // `Self.Circle { … }` and `Self { … }` (01 §05.04.01).
        let (first, _) = if self.at_keyword(Keyword::Self_) {
            let span = self.bump().span;
            ("Self".to_owned(), span)
        } else {
            self.expect_identifier("expected a type or value path")?
        };
        let mut path = vec![first];
        while self.at_symbol(Symbol::Dot) && matches!(self.peek_n(1).kind, TokenKind::Identifier) {
            self.bump();
            path.push(self.take_identifier()?);
        }
        Some(path)
    }

    pub(crate) fn looks_like_typed_record(&self) -> bool {
        if !matches!(
            self.current().kind,
            TokenKind::Identifier | TokenKind::Keyword(Keyword::Self_)
        ) {
            return false;
        }
        let mut offset = 1;
        while matches!(self.peek_n(offset).kind, TokenKind::Symbol(Symbol::Dot))
            && matches!(self.peek_n(offset + 1).kind, TokenKind::Identifier)
        {
            offset += 2;
        }
        matches!(
            self.peek_n(offset).kind,
            TokenKind::Symbol(Symbol::LeftBrace)
        )
    }

    /// Check if the current token position starts a lambda expression
    /// by looking ahead for `(params) =>` pattern.
    pub(crate) fn looks_like_lambda(&self) -> bool {
        self.looks_like_lambda_after(0)
    }

    /// [`Self::looks_like_lambda`] for the token `base` places ahead.
    pub(crate) fn looks_like_lambda_after(&self, base: usize) -> bool {
        if self.peek_n(base).kind != TokenKind::Symbol(Symbol::LeftParen) {
            return false;
        }
        // A parameter list holds only names, types and separators, so the
        // scan stops at the first token that can't appear in one. Nested
        // parentheses are a tuple type (`p: (Guard, i32)`), opened only
        // right after a `:` or inside another, so a parenthesized
        // expression stops the scan at once and parsing stays linear.
        let mut depth = 0usize;
        for offset in 1.. {
            match self.peek_n(base + offset).kind {
                TokenKind::Symbol(Symbol::LeftParen)
                    if depth > 0
                        || matches!(
                            self.peek_n(base + offset - 1).kind,
                            TokenKind::Symbol(Symbol::Colon)
                        ) =>
                {
                    depth += 1;
                }
                TokenKind::Symbol(Symbol::RightParen) if depth > 0 => depth -= 1,
                TokenKind::Symbol(Symbol::RightParen) => {
                    return matches!(
                        self.peek_n(base + offset + 1).kind,
                        TokenKind::Symbol(Symbol::FatArrow)
                    );
                }
                TokenKind::Identifier
                | TokenKind::Keyword(
                    Keyword::This | Keyword::Self_ | Keyword::Mut | Keyword::Move | Keyword::Dyn,
                )
                | TokenKind::Symbol(
                    Symbol::Comma
                    | Symbol::Colon
                    | Symbol::Dot
                    | Symbol::Ampersand
                    | Symbol::AndAnd
                    | Symbol::Underscore
                    | Symbol::Less
                    | Symbol::Greater,
                ) => {}
                _ => return false,
            }
        }
        false
    }

    /// Parse a lambda expression: `(params) => { body }`.
    ///
    /// Parameter list: comma-separated `name [":" type]`. A leading `move`
    /// (already consumed, `is_move`) makes the closure move its captures.
    /// Empty params `()` are valid (zero-argument closures).
    /// `_` may appear as a placeholder name (diagnosed later by type inference).
    pub(crate) fn parse_lambda(&mut self, is_move: bool, start: u32) -> Option<Expression> {
        self.bump(); // consume `(`
        let mut params = Vec::new();

        loop {
            // stop at `)`
            if self.take_symbol(Symbol::RightParen).is_some() {
                break;
            }
            if self.at_eof() {
                self.unexpected("expected `)` before `=>`");
                return None;
            }

            // A lambda's parameter takes a mode as a function's does (02
            // §06.01.06 "Modes").
            let (mode, mutable) = self.take_parameter_mode();
            // parameter name: identifier or `_`
            let (name, name_span) = self.take_this_or_param_name()?;

            // optional type annotation
            let ty: Option<TypeExpression> = if self.take_symbol(Symbol::Colon).is_some() {
                self.unsized_head = true;
                self.parameter_head = true;
                self.parse_type_expression()
            } else {
                None
            };

            let param_end = ty
                .as_ref()
                .map(|_| self.previous().span.end)
                .unwrap_or(name_span.end);

            let ty = self.parameter_type(mode, &name, name_span, ty);
            params.push(Parameter {
                id: self.node_id(),
                name,
                ty,
                mode,
                mutable,
                span: Span {
                    start: name_span.start,
                    end: param_end,
                },
            });

            // more params or end?
            if self.take_symbol(Symbol::Comma).is_none() {
                if self.take_symbol(Symbol::RightParen).is_none() {
                    self.unexpected("expected `,` or `)` in parameter list");
                    return None;
                }
                break;
            }
        }

        // consume `=>`
        self.expect_symbol(Symbol::FatArrow, "expected `=>` after lambda parameters");
        // `=> expression` is a body of that one trailing expression (06
        // §15.08 "Lambdas").
        let body = if self.at_symbol(Symbol::LeftBrace) {
            self.parse_block(true)?
        } else {
            let value = self.parse_expression()?;
            Block {
                span: value.span,
                statements: vec![Statement::Return {
                    span: value.span,
                    value: Some(Box::new(value)),
                }],
                tail: None,
            }
        };
        let span = Span::new(start, body.span.end).unwrap_or(body.span);

        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Lambda {
                is_move,
                parameters: params,
                body,
                parameter_spans: span,
            },
            span,
        })
    }
}

/// Gives each name `pattern` binds the node `nodes` holds for it, or holds
/// its own: the alternatives of an or-pattern bind one local.
fn share_binding_nodes(
    pattern: &mut Pattern,
    nodes: &mut std::collections::HashMap<String, NodeId>,
) {
    let mut share = |name: &str, node: &mut NodeId| {
        *node = *nodes.entry(name.to_owned()).or_insert(*node);
    };
    match &mut pattern.kind {
        PatternKind::Binding { name } | PatternKind::Reference { name, .. } => {
            let name = name.clone();
            share(&name, &mut pattern.id);
        }
        PatternKind::Variant { payload, .. } => match payload {
            VariantPayload::None => {}
            VariantPayload::Binding(name, node, _) => {
                let name = name.clone();
                share(&name, node);
            }
            VariantPayload::Record(fields) => share_field_nodes(fields, nodes),
            VariantPayload::Positional(elements) => {
                for element in elements {
                    share_binding_nodes(element, nodes);
                }
            }
        },
        PatternKind::Record(fields) => share_field_nodes(fields, nodes),
        PatternKind::Tuple(elements) | PatternKind::Or(elements) => {
            for element in elements {
                share_binding_nodes(element, nodes);
            }
        }
        PatternKind::Move(inner) | PatternKind::Copy(inner) => share_binding_nodes(inner, nodes),
        PatternKind::Literal(_) | PatternKind::Ignore => {}
    }
}

fn share_field_nodes(
    fields: &mut [FieldPattern],
    nodes: &mut std::collections::HashMap<String, NodeId>,
) {
    for field in fields {
        match &mut field.pattern {
            Some(pattern) => share_binding_nodes(pattern, nodes),
            None => {
                field.id = *nodes.entry(field.name.clone()).or_insert(field.id);
            }
        }
    }
}
