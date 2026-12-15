use super::*;

impl<'a> Parser<'a> {
    /// Reports the error `code` at `range`.
    pub(super) fn error(
        &mut self,
        code: &str,
        message: impl Into<String>,
        range: crate::source::SourceRange,
    ) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    pub(crate) fn binary(
        &mut self,
        operator: BinaryOperator,
        left: Expression,
        right: Expression,
    ) -> Expression {
        Expression {
            id: self.node_id(),
            span: Span {
                start: left.span.start,
                end: right.span.end,
            },
            kind: ExpressionKind::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            },
        }
    }

    pub(crate) fn take_identifier(&mut self) -> Option<String> {
        let token = self.current();
        let name = match &token.kind {
            TokenKind::Identifier => self.bump().span,
            _ => return None,
        };
        self.source.slice(name).map(str::to_owned)
    }

    pub(crate) fn expect_identifier(&mut self, message: &str) -> Option<(String, Span)> {
        let token = self.current().clone();
        self.take_identifier()
            .map(|name| (name, token.span))
            .or_else(|| {
                self.unexpected_name(message);
                None
            })
    }

    /// A method name after `let` in a trait or impl, or after `.`: an
    /// identifier, or `from`, which names the conversion method
    /// (`trait From<T>`, `i32.from(x)`) though it also starts a `from` clause.
    pub(crate) fn expect_member_name(&mut self, message: &str) -> Option<(String, Span)> {
        if self.at_keyword(Keyword::From) {
            let span = self.bump().span;
            return Some(("from".to_owned(), span));
        }
        self.expect_identifier(message)
    }

    /// Accept a parameter name: `this` keyword or any identifier except reserved keywords.
    /// `mut` or `move` before a parameter's name (02 §06.01.06).
    /// The flag is `move mut`'s `mut`, which the body's binding takes.
    pub(crate) fn take_parameter_mode(&mut self) -> (ParameterMode, bool) {
        if self.take_keyword(Keyword::Mut) {
            (ParameterMode::Mut, false)
        } else if self.take_keyword(Keyword::Move) {
            (ParameterMode::Move, self.take_keyword(Keyword::Mut))
        } else {
            (ParameterMode::Read, false)
        }
    }

    /// The type a parameter has under `mode`: a `mut` parameter's is a
    /// `&mut` of the written type, and a receiver with no type written is
    /// `Self` (`move this`) or `&mut Self` (`mut this`).
    pub(crate) fn parameter_type(
        &mut self,
        mode: ParameterMode,
        name: &str,
        name_span: Span,
        ty: Option<TypeExpression>,
    ) -> Option<TypeExpression> {
        let ty = match ty {
            None if name == "this" && mode != ParameterMode::Read => Some(TypeExpression {
                package: None,
                id: self.node_id(),
                path: vec!["Self".to_owned()],
                arguments: Vec::new(),
                associated: Vec::new(),
                references: Vec::new(),
                callable: None,
                dynamic: false,
                effects: crate::effect::EffectSet::EMPTY,
                capabilities: Default::default(),
                constant: None,
                tuple: false,
                path_span: name_span,
                span: name_span,
            }),
            ty => ty,
        };
        if let Some(ty) = &ty {
            self.reference_in_parameter(mode, Some(name_span), ty);
        }
        ty.map(|mut ty| {
            if mode == ParameterMode::Mut {
                ty.references.insert(0, ReferenceKind::Mutable);
            }
            ty
        })
    }

    /// `View<T>` or `ViewMut<T>` written as a parameter's type: T0084,
    /// whose repair writes `T`, with `mut` for `ViewMut` (02 §06.01.07).
    fn view_in_parameter(
        &mut self,
        mode: ParameterMode,
        name_span: Option<Span>,
        ty: &TypeExpression,
        first: ReferenceKind,
    ) -> bool {
        let text = self.source.slice(ty.span).unwrap_or_default();
        let Some(open) = ["View<", "ViewMut<", "SliceMut<"]
            .into_iter()
            .find_map(|prefix| text.starts_with(prefix).then_some(prefix.len()))
        else {
            return false;
        };
        // `s: SliceMut<T>` becomes `mut s: Slice<T>`.
        let slice = text.starts_with("SliceMut<");
        let range = self.source.range(ty.span);
        let mut diagnostic = Diagnostic::error(
            "T0084",
            "a view type is a result, never a parameter: a parameter reads its argument, and `mut` before its name lets it write",
            range.clone(),
        );
        if mode == ParameterMode::Read && text.ends_with('>') {
            let inner = text[open..text.len() - 1].trim();
            let inner = if slice {
                format!("Slice<{inner}>")
            } else {
                inner.to_owned()
            };
            let mut edits = vec![crate::diagnostic::TextEdit {
                range,
                replacement: inner,
            }];
            if first == ReferenceKind::Mutable {
                match name_span {
                    Some(name) => edits.push(crate::diagnostic::TextEdit {
                        range: self.source.range(Span {
                            start: name.start,
                            end: name.start,
                        }),
                        replacement: "mut ".to_owned(),
                    }),
                    None => edits[0].replacement.insert_str(0, "mut "),
                }
            }
            diagnostic.repairs.push(crate::diagnostic::Repair {
                label: if slice {
                    "write `mut` and `Slice`".to_owned()
                } else {
                    "remove `View`".to_owned()
                },
                certainty: crate::diagnostic::RepairCertainty::Proven,
                edits,
            });
        }
        self.diagnostics.push(diagnostic);
        true
    }

    /// `ViewMut<Slice<T>>`: T0097, whose repair writes `SliceMut<T>`
    /// (02 §06.01.07).
    pub(crate) fn view_mut_of_slice(&mut self, span: Span, viewed: &TypeExpression) {
        let slice = viewed.references.is_empty()
            && !viewed.dynamic
            && viewed.arguments.len() == 1
            && matches!(viewed.path.as_slice(), [name] if name == "Slice");
        if !slice {
            return;
        }
        let element = self
            .source
            .slice(viewed.arguments[0].span)
            .unwrap_or_default()
            .to_owned();
        let range = self.source.range(span);
        let mut diagnostic = Diagnostic::error(
            "T0097",
            format!("a writable view of a slice is `SliceMut<{element}>`, not `ViewMut<Slice<{element}>>`"),
            range.clone(),
        );
        diagnostic.repairs.push(crate::diagnostic::Repair {
            label: format!("write `SliceMut<{element}>`"),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit {
                range,
                replacement: format!("SliceMut<{element}>"),
            }],
        });
        self.diagnostics.push(diagnostic);
    }

    /// `&T` or `&mut T` written as a parameter's type: `&` is no type, so
    /// it is a syntax error (02 §06.01.06 "Modes"). A `View<T>` there is
    /// T0084.
    pub(crate) fn reference_in_parameter(
        &mut self,
        mode: ParameterMode,
        name_span: Option<Span>,
        ty: &TypeExpression,
    ) {
        let Some(first) = ty.references.first().copied() else {
            return;
        };
        if self.view_in_parameter(mode, name_span, ty, first) {
            return;
        }
        let ampersand = Span {
            start: ty.span.start,
            end: ty.span.start + 1,
        };
        self.old_form(ampersand, "a type", "&");
    }

    /// `&` or `&mut` written in a type: a syntax error; a view of a value
    /// is `View<T>` (02 §06.01.07).
    pub(crate) fn reference_in_type(&mut self, span: Span) {
        let Some(text) = self.source.slice(span) else {
            return;
        };
        if !text.starts_with('&') {
            return;
        }
        let ampersand = Span {
            start: span.start,
            end: span.start + 1,
        };
        self.old_form(ampersand, "a type", "&");
    }

    /// A token the grammar has no place for where a reference form was
    /// once written (`&`, `*`, `ref`, `from`): P0001 (06 §15.16).
    pub(crate) fn old_form(&mut self, written: Span, expected: &str, found: &str) {
        let range = self.source.range(written);
        self.error(
            "P0001",
            format!("expected {expected}, found `{found}`"),
            range,
        );
    }

    /// Takes a written `ref`: a syntax error before a binding's name or in
    /// a pattern.
    pub(crate) fn removed_ref(&mut self, pattern: bool) {
        let span = self.bump().span;
        let expected = if pattern { "a pattern" } else { "a name" };
        self.old_form(span, expected, "ref");
    }

    pub(crate) fn take_this_or_param_name(&mut self) -> Option<(String, Span)> {
        let token = self.current().clone();
        if matches!(self.current().kind, TokenKind::Keyword(Keyword::This)) {
            self.bump();
            return Some(("this".to_owned(), token.span));
        }
        if matches!(self.current().kind, TokenKind::Identifier) {
            self.bump();
            let name = self.source.slice(token.span).map(str::to_owned)?;
            return Some((name, token.span));
        }
        self.unexpected_name("expected a parameter name");
        None
    }

    /// Accept a type name: `Self` keyword or a regular identifier (but not
    /// `this`, `pub`, or other reserved words).
    pub(crate) fn take_self_or_type_name(&mut self) -> Option<(String, Span)> {
        let token = self.current().clone();
        if matches!(self.current().kind, TokenKind::Keyword(Keyword::Self_)) {
            self.bump();
            return Some(("Self".to_owned(), token.span));
        }
        if matches!(self.current().kind, TokenKind::Identifier) {
            return self.take_identifier().map(|name| (name, token.span));
        }
        self.unexpected_name("expected a type name");
        None
    }

    pub(crate) fn at_eof(&self) -> bool {
        matches!(self.current().kind, TokenKind::Eof)
    }

    pub(crate) fn at_keyword(&self, keyword: Keyword) -> bool {
        self.current().kind == TokenKind::Keyword(keyword)
    }

    pub(crate) fn take_keyword(&mut self, keyword: Keyword) -> bool {
        if self.at_keyword(keyword) {
            self.bump();
            true
        } else {
            false
        }
    }

    pub(crate) fn at_symbol(&self, symbol: Symbol) -> bool {
        self.current().kind == TokenKind::Symbol(symbol)
    }

    pub(crate) fn current_symbol(&self) -> Option<Symbol> {
        if let TokenKind::Symbol(sym) = self.current().kind {
            Some(sym)
        } else {
            None
        }
    }

    pub(crate) fn take_symbol(&mut self, symbol: Symbol) -> Option<Token> {
        self.at_symbol(symbol).then(|| self.bump())
    }

    /// The `;` that ends a declaration: required after anything but a
    /// closing `}`, and an error after one (06 §15.03).
    pub(crate) fn end_declaration(&mut self, message: &str) {
        if self.previous().kind == TokenKind::Symbol(Symbol::RightBrace) {
            self.no_semicolon_after_brace();
        } else {
            self.expect_symbol(Symbol::Semicolon, message);
        }
    }

    /// After the `}` that ends a declaration or a match arm: a `;` there is
    /// P0024, with the fix that deletes it, and parsing goes on without it.
    pub(crate) fn no_semicolon_after_brace(&mut self) {
        let Some(semicolon) = self.take_symbol(Symbol::Semicolon) else {
            return;
        };
        let range = self.source.range(semicolon.span);
        let mut diagnostic = Diagnostic::error(
            "P0024",
            "no `;` after the `}` that ends a declaration or a match arm",
            range.clone(),
        );
        diagnostic.repairs.push(crate::diagnostic::Repair {
            label: "delete the `;`".to_owned(),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit {
                range,
                replacement: String::new(),
            }],
        });
        self.diagnostics.push(diagnostic);
    }

    pub(crate) fn expect_symbol(&mut self, symbol: Symbol, message: &str) -> bool {
        if self.take_symbol(symbol).is_some() {
            true
        } else {
            self.unexpected(message);
            false
        }
    }

    /// Takes the `>` that closes type parameters or arguments. A `>=` there
    /// is that `>` followed by `=` (`Option<i32>= …`), so it is split.
    pub(crate) fn expect_closing_angle(&mut self, message: &str) -> bool {
        if self.at_symbol(Symbol::GreaterEqual) {
            let span = self.current().span;
            let split = span.start + 1;
            self.tokens[self.position] = Token {
                kind: TokenKind::Symbol(Symbol::Assign),
                span: Span {
                    start: split,
                    end: span.end,
                },
            };
            self.tokens.insert(
                self.position,
                Token {
                    kind: TokenKind::Symbol(Symbol::Greater),
                    span: Span {
                        start: span.start,
                        end: split,
                    },
                },
            );
        }
        self.expect_symbol(Symbol::Greater, message)
    }

    pub(crate) fn current(&self) -> &Token {
        self.tokens
            .get(self.position)
            .or_else(|| self.tokens.last())
            .expect("lexer always emits an EOF token")
    }

    pub(crate) fn previous(&self) -> &Token {
        self.tokens
            .get(self.position.saturating_sub(1))
            .unwrap_or_else(|| self.current())
    }

    pub(crate) fn peek_n(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.position.saturating_add(offset))
            .or_else(|| self.tokens.last())
            .expect("lexer always emits an EOF token")
    }

    pub(crate) fn bump(&mut self) -> Token {
        let token = self.current().clone();
        if !matches!(token.kind, TokenKind::Eof) {
            self.position += 1;
        }
        token
    }

    /// Where only a plain string literal is taken (06 "Explicit
    /// conversions"), a literal with parts is P0026. The token becomes a
    /// plain literal of the same text, so parsing goes on.
    pub(crate) fn plain_literal_only(&mut self, place: &str) {
        let token = self.current().clone();
        let TokenKind::InterpolatedString(pieces) = token.kind else {
            return;
        };
        self.error(
            "P0026",
            format!(
                "{place} is a plain string literal and can't have parts; write `\\{{` for a brace"
            ),
            self.source.range(token.span),
        );
        let mut text = String::new();
        for piece in pieces {
            match piece {
                StringPiece::Text(piece) => text.push_str(&piece),
                StringPiece::Part(part) => {
                    text.push('{');
                    text.push_str(self.source.slice(part).unwrap_or_default());
                    text.push('}');
                }
            }
        }
        self.tokens[self.position].kind = TokenKind::StringLiteral(text);
    }

    pub(crate) fn unexpected(&mut self, message: &str) {
        let range = self.source.range(self.current().span);
        self.error("P0001", message, range);
    }

    /// Reports a missing name. A keyword where a name belongs gets its own
    /// message, since it looks like a name to the reader. The keyword is
    /// consumed, so parsing goes on from the token after it.
    pub(crate) fn unexpected_name(&mut self, message: &str) {
        let token = self.current().clone();
        if !matches!(token.kind, TokenKind::Keyword(_)) {
            self.unexpected(message);
            return;
        }
        let word = self.source.slice(token.span).unwrap_or_default().to_owned();
        self.error(
            "P0013",
            format!("`{word}` is a reserved keyword and cannot be used as a name; {message}"),
            self.source.range(token.span),
        );
        self.bump();
    }

    pub(crate) fn unsupported(&mut self, message: &str) {
        self.error("P0002", message, self.source.range(self.current().span));
    }

    pub(crate) fn synchronize_field(&mut self) {
        while !self.at_eof()
            && !self.at_symbol(Symbol::Semicolon)
            && !self.at_symbol(Symbol::RightBrace)
        {
            self.bump();
        }
        self.take_symbol(Symbol::Semicolon);
    }

    pub(crate) fn synchronize_declaration(&mut self) {
        let mut braces = 0usize;
        while !self.at_eof() {
            if braces == 0 && self.at_symbol(Symbol::Semicolon) {
                self.bump();
                return;
            }
            match self.current().kind {
                TokenKind::Symbol(Symbol::LeftBrace) => braces += 1,
                TokenKind::Symbol(Symbol::RightBrace) if braces > 0 => braces -= 1,
                TokenKind::Symbol(Symbol::RightBrace) => return,
                _ => {}
            }
            self.bump();
        }
    }

    /// Whether the current token starts a statement that can't continue an
    /// expression: `let`, `return`, `if`, `for` or `while`.
    pub(crate) fn at_statement_keyword(&self) -> bool {
        matches!(
            self.current().kind,
            TokenKind::Keyword(
                Keyword::Let | Keyword::Return | Keyword::If | Keyword::For | Keyword::While
            )
        )
    }

    /// Whether a line break separates the current token from the one before.
    pub(crate) fn newline_before_current(&self) -> bool {
        if self.position == 0 {
            return false;
        }
        let (from, to) = (
            self.previous().span.end as usize,
            self.current().span.start as usize,
        );
        self.source
            .text()
            .get(from..to)
            .is_some_and(|between| between.contains('\n'))
    }

    pub(crate) fn at_declaration_start(&self) -> bool {
        self.at_symbol(Symbol::At)
            || matches!(
                self.current().kind,
                TokenKind::Keyword(
                    Keyword::Export
                        | Keyword::Type
                        | Keyword::Let
                        | Keyword::Impl
                        | Keyword::Import
                        | Keyword::Extern
                        | Keyword::Trait
                        | Keyword::Const
                        | Keyword::Table
                )
            )
    }

    /// Skips the rest of a broken statement: to its `;`, the `}` that ends
    /// the block, or a statement keyword that starts a later line (the
    /// `;` was most likely forgotten at the line's end).
    pub(crate) fn synchronize_statement(&mut self) {
        let mut braces = 0usize;
        while !self.at_eof() {
            if braces == 0 {
                if self.take_symbol(Symbol::Semicolon).is_some() {
                    return;
                }
                if self.at_symbol(Symbol::RightBrace) {
                    return;
                }
                if self.at_statement_keyword() && self.newline_before_current() {
                    return;
                }
            }
            match self.current().kind {
                TokenKind::Symbol(Symbol::LeftBrace) => braces += 1,
                TokenKind::Symbol(Symbol::RightBrace) if braces > 0 => braces -= 1,
                _ => {}
            }
            self.bump();
        }
    }
}
