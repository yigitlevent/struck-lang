use super::*;
use crate::effect::{Effect, EffectSet};

impl<'a> Parser<'a> {
    pub(crate) fn new(source: &'a SourceFile, lexical: LexOutput) -> Self {
        let mut tokens = lexical.tokens;
        let mut diagnostics = lexical.diagnostics;
        reserved_names(source, &mut tokens, &mut diagnostics);
        Self {
            source,
            tokens,
            position: 0,
            diagnostics,
            next_id: 0,
            depth: 0,
            reported_too_deep: false,
            unsized_head: false,
            bound_head: false,
            parameter_head: false,
            viewed_argument: false,
            sections: Vec::new(),
            shorthand: None,
            match_stages: Vec::new(),
            body_returns: false,
            statement_returns: false,
            tests: 0,
        }
    }

    /// Enters one more level of nesting. Past [`MAX_NESTING`] it reports
    /// `P0010` (once per file) and returns `false`; the caller then gives up
    /// on the construct, and `leave` must still be called.
    pub(crate) fn enter(&mut self) -> bool {
        self.depth += 1;
        if self.depth <= MAX_NESTING {
            return true;
        }
        if !self.reported_too_deep {
            self.reported_too_deep = true;
            self.error(
                "P0010",
                format!("code is nested more than {MAX_NESTING} levels deep"),
                self.source.range(self.current().span),
            );
        }
        false
    }

    /// Enters `levels` levels at once; on failure none stay entered.
    pub(crate) fn enter_levels(&mut self, levels: usize) -> bool {
        for entered in 1..=levels {
            if !self.enter() {
                self.leave(entered);
                return false;
            }
        }
        true
    }

    pub(crate) fn leave(&mut self, levels: usize) {
        self.depth -= levels;
    }

    /// Runs `parse` one level deeper, or reports `P0010` instead.
    pub(crate) fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let result = if self.enter() { parse(self) } else { None };
        self.leave(1);
        result
    }

    /// A new node id, unique within this module.
    pub(crate) fn node_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    pub(crate) fn is_srd(&self) -> bool {
        self.source.path().ends_with(".srd")
    }

    /// `from a, b` after a result: no clause of the grammar, as what a
    /// view views is inferred from the body (02 §06.01.01 rule 1). A
    /// syntax error, and the names after it are skipped.
    pub(crate) fn skip_from_clause(&mut self) {
        if !matches!(self.current().kind, TokenKind::Keyword(Keyword::From)) {
            return;
        }
        let from = self.bump().span;
        self.old_form(from, "`{` or `;`", "from");
        while self.take_this_or_param_name().is_some() {
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
    }

    /// Parses `<T: Bound + Bound = Default, U>` (06 §15.16 `type_parameters`), or
    /// nothing when the next token is not `<`.
    pub(crate) fn parse_type_parameters(&mut self) -> Vec<TypeParameter> {
        let mut parameters = Vec::new();
        if self.take_symbol(Symbol::Less).is_none() {
            return parameters;
        }
        while !self.at_eof() && !self.at_symbol(Symbol::Greater) {
            let start = self.current().span.start;
            let Some((name, _)) = self.expect_identifier("expected a type parameter name") else {
                self.skip_angle_arguments_within(1);
                return parameters;
            };
            let bounds = if self.take_symbol(Symbol::Colon).is_some() {
                self.parse_bounds()
            } else {
                Vec::new()
            };
            let default = if self.take_symbol(Symbol::Assign).is_some() {
                self.unsized_head = true;
                self.parse_type_expression()
            } else {
                None
            };
            parameters.push(TypeParameter {
                id: self.node_id(),
                name,
                bounds,
                default,
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            });
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.expect_closing_angle("expected `>` after the type parameters");
        parameters
    }

    /// Parses `Bound + Bound` (06 §15.16 `trait_bound`).
    fn parse_bounds(&mut self) -> Vec<TypeExpression> {
        let mut bounds = Vec::new();
        loop {
            // `Fn(A) -> R` (06 §15.16 `fn_bound`).
            if self.at_identifier("Fn")
                && self.peek_n(1).kind == TokenKind::Symbol(Symbol::LeftParen)
            {
                let start = self.current().span.start;
                if let Some(bound) = self.parse_callable_type(start, Vec::new(), false) {
                    bounds.push(bound);
                }
            } else if let Some(bound) = {
                self.unsized_head = true;
                self.parse_type_expression()
            } {
                bounds.push(bound);
            }
            if self.take_symbol(Symbol::Plus).is_none() {
                break;
            }
        }
        bounds
    }

    /// Parses a `where` clause after a function's result (06
    /// §15.16 `where_clause`).
    pub(crate) fn parse_where_clause(&mut self) -> Vec<WherePredicate> {
        let mut predicates = Vec::new();
        if !self.take_keyword(Keyword::Where) {
            return predicates;
        }
        loop {
            let start = self.current().span.start;
            if self.at_symbol(Symbol::LeftBrace) || self.at_symbol(Symbol::Semicolon) {
                self.unexpected("expected a `where` predicate, as in `where T: Copy`");
                break;
            }
            self.unsized_head = true;
            self.bound_head = true;
            let Some(ty) = self.parse_type_expression() else {
                break;
            };
            if !self.expect_symbol(Symbol::Colon, "expected `:` and a bound after the type") {
                break;
            }
            let bounds = self.parse_bounds();
            predicates.push(WherePredicate {
                ty,
                bounds,
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            });
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        predicates
    }

    pub(crate) fn parse_module(mut self) -> ParseOutput {
        let mut declarations = Vec::new();
        while !self.at_eof() {
            // Sections of a block that failed to parse are dropped with it,
            // as are its `match ($)` subjects.
            self.sections.clear();
            self.match_stages.clear();
            let start_position = self.position;
            let attribute_start = self.current().span.start;
            let mut attributes = self.parse_attributes();
            let export_start = self.current().span.start;
            let exported = self.take_keyword(Keyword::Export);
            let start = attributes.first().map_or_else(
                || self.current().span.start,
                |attribute| attribute.span.start,
            );

            let keyword_kind = self.current().kind.clone();
            let keyword_span = self.current().span;
            let kind = match keyword_kind {
                TokenKind::Keyword(Keyword::Type) if !self.is_srd() => {
                    self.error(
                        "P0003",
                        "type declarations are only allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Type) => self.parse_type_declaration(),
                TokenKind::Keyword(Keyword::Let) if self.is_srd() => {
                    self.error(
                        "P0004",
                        "let declarations are not allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Let) => self.parse_let_declaration(),
                TokenKind::Keyword(Keyword::Test) if self.is_srd() => {
                    self.error(
                        "P0004",
                        "test declarations are not allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Test) => self.parse_test_declaration(),
                TokenKind::Keyword(Keyword::Import) if self.is_srd() => {
                    self.error(
                        "P0005",
                        "import declarations are not allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Extern) if self.is_srd() => {
                    self.error(
                        "P0006",
                        "extern declarations are not allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Trait) if !self.is_srd() => {
                    self.error(
                        "P0003",
                        "trait declarations are only allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Trait) => self.parse_trait_declaration(),
                TokenKind::Keyword(Keyword::Impl) => self.parse_impl_declaration(None),
                // `unsafe impl …`: the long form (P0028) or a block (T0080).
                TokenKind::Keyword(Keyword::Unsafe)
                    if self.peek_n(1).kind == TokenKind::Keyword(Keyword::Impl) =>
                {
                    let start = self.bump().span.start;
                    self.parse_impl_declaration(Some(start))
                }
                TokenKind::Keyword(Keyword::Import) => self.parse_import_declaration(),
                TokenKind::Keyword(Keyword::Extern) => self.parse_extern_declaration(),
                TokenKind::Keyword(Keyword::Table) if !self.is_srd() => {
                    self.error(
                        "P0003",
                        "table declarations are only allowed in `.srd` files".to_string(),
                        self.source.range(self.current().span),
                    );
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Table) => {
                    let handles = self.take_handles(&mut attributes);
                    let (sorted, sorted_span) = self.take_sorted(&mut attributes);
                    self.parse_table_declaration(TableOptions {
                        handles,
                        sorted,
                        sorted_span,
                    })
                }
                TokenKind::Keyword(Keyword::Const) => {
                    self.unsupported("`const` declarations are not supported yet");
                    self.bump();
                    self.synchronize_declaration();
                    None
                }
                TokenKind::Keyword(Keyword::Match) => {
                    self.unexpected("`match` is an expression, not a declaration");
                    self.synchronize_declaration();
                    None
                }
                _ => {
                    self.unexpected("expected a declaration");
                    self.synchronize_declaration();
                    None
                }
            };

            if !matches!(keyword_kind, TokenKind::Keyword(Keyword::Table)) {
                self.reject_table_option(&mut attributes, "handles");
                self.reject_table_option(&mut attributes, "sorted");
            }
            let kind = kind.map(|kind| self.take_effects(kind, &mut attributes, attribute_start));
            if let Some(kind) = kind {
                // `export` on a schema declaration (06 §15.16): P0007, with
                // the repair that deletes it; the declaration stays.
                let schema = match &kind {
                    DeclarationKind::Type(declaration) if declaration.table.is_some() => "table",
                    DeclarationKind::Type(_) => "type",
                    DeclarationKind::Trait(_) => "trait",
                    _ => "",
                };
                if exported && !schema.is_empty() {
                    let mut diagnostic = Diagnostic::error(
                        "P0007",
                        format!("`export` is not allowed on {schema} declarations"),
                        self.source.range(keyword_span),
                    );
                    diagnostic.repairs.push(crate::diagnostic::Repair {
                        label: "delete `export`".to_owned(),
                        certainty: crate::diagnostic::RepairCertainty::Proven,
                        edits: vec![crate::diagnostic::TextEdit {
                            range: self.source.range(Span {
                                start: export_start,
                                end: keyword_span.start,
                            }),
                            replacement: String::new(),
                        }],
                    });
                    self.diagnostics.push(diagnostic);
                    let end = self.previous().span.end;
                    declarations.push(Declaration {
                        attributes,
                        exported: false,
                        kind,
                        span: Span { start, end },
                    });
                    continue;
                }
                // Forbid `export` on import, extern, and impl declarations
                if exported {
                    let forbidden_decl = match &kind {
                        DeclarationKind::Import(_) => "import",
                        DeclarationKind::Extern(_) => "extern",
                        DeclarationKind::Impl(_) => "impl",
                        _ => "",
                    };
                    if !forbidden_decl.is_empty() {
                        let span = self.source.range(keyword_span);
                        self.error(
                            "P0007",
                            format!("`export` is not allowed on {forbidden_decl} declarations"),
                            span,
                        );
                    } else {
                        let end = self.previous().span.end;
                        declarations.push(Declaration {
                            attributes,
                            exported,
                            kind,
                            span: Span { start, end },
                        });
                    }
                } else {
                    let end = self.previous().span.end;
                    declarations.push(Declaration {
                        attributes,
                        exported,
                        kind,
                        span: Span { start, end },
                    });
                }
                // A `match ($)` no stage took is outside a pipeline (06
                // §15.08 "Pipelines").
                for span in std::mem::take(&mut self.match_stages) {
                    self.match_stage_error(
                        span,
                        "`match ($)` matches a pipeline's piped value; write it as a stage, `x |> match ($) { … }`",
                    );
                }
                // A block's `when` sections follow it.
                declarations.append(&mut self.sections);
            } else if self.position == start_position {
                self.bump();
            } else if !self.at_declaration_start() {
                self.synchronize_declaration();
            }
        }

        ParseOutput {
            module: Module {
                declarations,
                node_count: self.next_id,
            },
            diagnostics: self.diagnostics,
        }
    }

    /// Takes a table declaration's `@handles` out of its attributes.
    fn take_handles(&mut self, attributes: &mut Vec<Attribute>) -> bool {
        let mut handles = false;
        while let Some(position) = attributes
            .iter()
            .position(|attribute| attribute.name == "handles")
        {
            let attribute = attributes.remove(position);
            let message = if !attribute.arguments.is_empty() {
                "`@handles` takes no arguments"
            } else if handles {
                "a table takes one `@handles`"
            } else {
                handles = true;
                continue;
            };
            self.error(
                "P0001",
                message.to_string(),
                self.source.range(attribute.span),
            );
        }
        handles
    }

    /// Takes a table declaration's `@sorted(column, …)` out of its
    /// attributes: the key columns and the attribute's span (02 §07.02.06).
    /// A second `@sorted` or an argument that is not a name is P0001; the
    /// type checker judges the names.
    fn take_sorted(&mut self, attributes: &mut Vec<Attribute>) -> (Vec<SortColumn>, Option<Span>) {
        let mut columns = Vec::new();
        let mut sorted_span = None;
        while let Some(position) = attributes
            .iter()
            .position(|attribute| attribute.name == "sorted")
        {
            let attribute = attributes.remove(position);
            if sorted_span.is_some() {
                self.error(
                    "P0001",
                    "a table takes one `@sorted`".to_string(),
                    self.source.range(attribute.span),
                );
                continue;
            }
            sorted_span = Some(attribute.span);
            for (argument, span) in attribute.arguments.iter().zip(&attribute.argument_spans) {
                match argument {
                    AttributeArgument::Identifier(name) => columns.push(SortColumn {
                        name: name.clone(),
                        span: *span,
                    }),
                    AttributeArgument::Literal(_) => self.error(
                        "P0001",
                        "`@sorted` takes the names of the row's fields".to_string(),
                        self.source.range(*span),
                    ),
                }
            }
        }
        (columns, sorted_span)
    }

    /// `@handles` or `@sorted` on anything but a table declaration
    /// (02 §07.01).
    fn reject_table_option(&mut self, attributes: &mut Vec<Attribute>, name: &str) {
        while let Some(position) = attributes
            .iter()
            .position(|attribute| attribute.name == name)
        {
            let span = attributes.remove(position).span;
            self.error(
                "P0001",
                format!("`@{name}` applies only to a `table` declaration"),
                self.source.range(span),
            );
        }
    }

    /// `table Player { … };`: the row record, with `@flatten` allowed on
    /// its fields; `table Shape | Circle { … } | Dot;`: a union, one
    /// sub-table per variant (02 §07.01).
    fn parse_table_declaration(&mut self, options: TableOptions) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        let (name, _) = self.expect_identifier("expected a table name")?;
        let definition = if self.at_symbol(Symbol::Pipe) {
            TypeDefinition::Union(self.parse_variant_list(true)?)
        } else if self.at_symbol(Symbol::LeftBrace) {
            TypeDefinition::Record(self.parse_field_list(false, true)?)
        } else {
            self.unexpected(
                "expected `{` and the row's fields, or `|` and the variants, after the table name",
            );
            return None;
        };
        self.end_declaration("expected `;` after table declaration");
        let span = Span {
            start,
            end: self.previous().span.end,
        };
        Some(DeclarationKind::Type(TypeDeclaration {
            name,
            type_parameters: Vec::new(),
            definition,
            table: Some(options),
            span,
        }))
    }

    /// Moves a function's `@effects` attribute into the function. On any
    /// other declaration `@effects` is an error: an extern item takes it
    /// inside the block (03 §09.03).
    fn take_effects(
        &mut self,
        kind: DeclarationKind,
        attributes: &mut Vec<Attribute>,
        attribute_start: u32,
    ) -> DeclarationKind {
        let position = attributes
            .iter()
            .position(|attribute| attribute.name == "effects");
        let DeclarationKind::Function(function) = kind else {
            if let Some(position) = position {
                let span = attributes.remove(position).span;
                self.error(
                    "P0001",
                    "`@effects` applies only to functions, method signatures and extern items"
                        .to_string(),
                    self.source.range(span),
                );
            }
            return kind;
        };
        let effects = position.map(|position| {
            let attribute = attributes.remove(position);
            self.effects_attribute(&attribute)
        });
        if let Some(second) = attributes
            .iter()
            .find(|attribute| attribute.name == "effects")
        {
            self.error(
                "P0001",
                "a function takes one `@effects`; list every effect in it".to_string(),
                self.source.range(second.span),
            );
        }
        DeclarationKind::Function(Function {
            effects,
            attribute_start,
            ..function
        })
    }

    /// The attributes before a method in an `impl` or `trait` block: only
    /// `@effects`, and only on an `.srd` signature (06 §15.06).
    fn parse_member_effects(&mut self) -> Option<Effects> {
        let mut effects = None;
        for attribute in self.parse_attributes() {
            let message = if attribute.name != "effects" {
                "only `@effects` is valid on a method"
            } else if effects.is_some() {
                "a method takes one `@effects`; list every effect in it"
            } else if !self.is_srd() {
                "`@effects` belongs on the method's signature in the `.srd` file"
            } else {
                effects = Some(self.effects_attribute(&attribute));
                continue;
            };
            self.error(
                "P0001",
                message.to_string(),
                self.source.range(attribute.span),
            );
        }
        effects
    }

    /// `@effects(io, unsafe)`: each argument must be an effect name.
    fn effects_attribute(&mut self, attribute: &Attribute) -> Effects {
        let mut set = EffectSet::EMPTY;
        for argument in &attribute.arguments {
            match argument {
                AttributeArgument::Identifier(name) => {
                    set.extend(self.effect_named(name, attribute.span));
                }
                AttributeArgument::Literal(_) => {
                    self.error(
                        "P0001",
                        "`@effects` takes effect names, as in `@effects(io)`".to_string(),
                        self.source.range(attribute.span),
                    );
                }
            }
        }
        Effects {
            set,
            span: attribute.span,
        }
    }

    /// The effect `name` names. Any other name is P0012: the one place an
    /// effect's name is read (`crate::effect`).
    fn effect_named(&mut self, name: &str, span: Span) -> Option<Effect> {
        let effect = Effect::parse(name);
        if effect.is_none() {
            self.error(
                "P0012",
                format!(
                    "`{name}` is not an effect; the effects are {}",
                    EffectSet::ALL.written()
                ),
                self.source.range(span),
            );
        }
        effect
    }

    pub(crate) fn parse_attributes(&mut self) -> Vec<Attribute> {
        let mut attributes = Vec::new();
        while self.at_symbol(Symbol::At) {
            let start = self.bump().span.start;
            // `@dyn trait` (01 §05.04): the one keyword that names an attribute.
            let name = if self.take_keyword(Keyword::Dyn) {
                "dyn".to_owned()
            } else {
                let Some((name, _)) = self.expect_identifier("expected an attribute name") else {
                    break;
                };
                name
            };
            let mut arguments = Vec::new();
            let mut argument_spans = Vec::new();
            if self.take_symbol(Symbol::LeftParen).is_some() {
                while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
                    let argument_start = self.current().span.start;
                    if let Some(argument) = self.parse_attribute_argument() {
                        arguments.push(argument);
                        argument_spans.push(Span {
                            start: argument_start,
                            end: self.previous().span.end,
                        });
                    } else {
                        self.unexpected("expected an attribute argument");
                        self.bump();
                    }
                    if self.take_symbol(Symbol::Comma).is_none() {
                        break;
                    }
                }
                self.expect_symbol(Symbol::RightParen, "expected `)` after attribute arguments");
            }
            let end = self.previous().span.end;
            attributes.push(Attribute {
                name,
                arguments,
                argument_spans,
                span: Span { start, end },
            });
        }
        attributes
    }

    pub(crate) fn parse_attribute_argument(&mut self) -> Option<AttributeArgument> {
        if matches!(self.current().kind, TokenKind::Identifier) {
            return self.take_identifier().map(AttributeArgument::Identifier);
        }
        // `@effects(unsafe)`: the effect is named by its keyword.
        if self.take_keyword(Keyword::Unsafe) {
            return Some(AttributeArgument::Identifier("unsafe".to_owned()));
        }
        // `@derive(copy)`, written from habit: the type checker says how
        // `Copy` is stated (01 §05.04.07).
        if self.take_keyword(Keyword::Copy) {
            return Some(AttributeArgument::Identifier("copy".to_owned()));
        }
        self.plain_literal_only("an attribute's argument");
        self.parse_literal().map(AttributeArgument::Literal)
    }

    pub(crate) fn parse_type_declaration(&mut self) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        let is_schema = self.take_keyword(Keyword::Schema);
        let (name, _) = self.expect_identifier("expected a type name")?;
        let type_parameters = self.parse_type_parameters();
        self.expect_symbol(Symbol::Assign, "expected `=` after type name");

        let definition = if self.at_symbol(Symbol::LeftBrace) {
            if is_schema {
                TypeDefinition::Schema(self.parse_fields(false)?)
            } else {
                TypeDefinition::Record(self.parse_fields(false)?)
            }
        } else if self.at_symbol(Symbol::Pipe) {
            TypeDefinition::Union(self.parse_variants()?)
        } else if !is_schema && self.take_keyword(Keyword::Nominal) {
            TypeDefinition::Nominal(self.parse_type_expression()?)
        } else if !is_schema {
            if !self.at_type_start() {
                self.unexpected(
                    "expected a record body, a union variant list, `nominal` and a type, or the type an alias names",
                );
                return None;
            }
            TypeDefinition::Alias(self.parse_type_expression()?)
        } else {
            self.unexpected("expected a schema's record body");
            return None;
        };
        self.end_declaration("expected `;` after type declaration");
        let span = Span {
            start,
            end: self.previous().span.end,
        };
        Some(DeclarationKind::Type(TypeDeclaration {
            name,
            type_parameters,
            definition,
            table: None,
            span,
        }))
    }

    pub(crate) fn parse_fields(
        &mut self,
        allow_final_separator_omission: bool,
    ) -> Option<Vec<FieldDeclaration>> {
        self.parse_field_list(allow_final_separator_omission, false)
    }

    /// A record body. `@flatten` is allowed only in a table declaration.
    fn parse_field_list(
        &mut self,
        allow_final_separator_omission: bool,
        in_table: bool,
    ) -> Option<Vec<FieldDeclaration>> {
        self.expect_symbol(Symbol::LeftBrace, "expected `{`");
        let mut fields = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            let flatten = self.field_attributes(in_table);
            let is_pub = self.take_keyword(Keyword::Pub);
            let start = self.current().span.start;
            let Some((name, _)) = self.expect_identifier("expected a field name") else {
                self.synchronize_field();
                if self.at_symbol(Symbol::RightBrace) {
                    break;
                }
                continue;
            };
            self.expect_symbol(Symbol::Colon, "expected `:` after field name");
            let ty = self.parse_type_expression()?;
            let end = self.previous().span.end;
            fields.push(FieldDeclaration {
                name,
                ty,
                span: Span { start, end },
                is_pub,
                flatten,
            });

            if self.take_symbol(Symbol::Semicolon).is_some() {
                continue;
            }
            if allow_final_separator_omission && self.at_symbol(Symbol::RightBrace) {
                break;
            }
            self.unexpected("expected `;` after field declaration");
            self.synchronize_field();
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` after fields");
        Some(fields)
    }

    /// A field's attributes: `@flatten` in a table, nothing elsewhere.
    fn field_attributes(&mut self, in_table: bool) -> bool {
        let mut flatten = false;
        for attribute in self.parse_attributes() {
            let message = if attribute.name != "flatten" {
                format!(
                    "`@{}` is not a field attribute; a table field takes `@flatten`",
                    attribute.name
                )
            } else if !in_table {
                "`@flatten` applies only to a field of a `table` declaration".to_owned()
            } else if !attribute.arguments.is_empty() {
                "`@flatten` takes no arguments".to_owned()
            } else if flatten {
                "a field takes one `@flatten`".to_owned()
            } else {
                flatten = true;
                continue;
            };
            self.error("P0001", message, self.source.range(attribute.span));
        }
        flatten
    }

    pub(crate) fn parse_variants(&mut self) -> Option<Vec<VariantDeclaration>> {
        self.parse_variant_list(false)
    }

    /// A union body; in a table declaration a variant's field may take
    /// `@flatten` (02 §07.01).
    fn parse_variant_list(&mut self, in_table: bool) -> Option<Vec<VariantDeclaration>> {
        let mut variants = Vec::new();
        while self.take_symbol(Symbol::Pipe).is_some() {
            let start = self.previous().span.start;
            let (name, form, fields, constant) = if self.at_symbol(Symbol::LeftBrace) {
                let fields = self.parse_field_list(true, in_table)?;
                (
                    anonymous_variant_name(&fields),
                    VariantForm::AnonymousRecord,
                    Some(fields),
                    None,
                )
            } else if let Some(literal) = self.take_signed_literal("a literal variant") {
                (
                    literal.source_text(),
                    VariantForm::Literal,
                    None,
                    Some(literal),
                )
            } else {
                let (name, _) = self.expect_identifier("expected a variant name")?;
                let (fields, constant) = if self.take_symbol(Symbol::Assign).is_some() {
                    let Some(value) = self.take_signed_literal("a constant variant's value") else {
                        self.unexpected("expected a literal value for constant variant");
                        return None;
                    };
                    (None, Some(value))
                } else if self.at_symbol(Symbol::LeftBrace) {
                    (Some(self.parse_field_list(true, in_table)?), None)
                } else {
                    (None, None)
                };
                (name, VariantForm::Named, fields, constant)
            };
            let end = self.previous().span.end;
            variants.push(VariantDeclaration {
                name,
                form,
                fields,
                constant,
                span: Span { start, end },
            });
        }
        if variants.is_empty() {
            self.unexpected("expected at least one union variant");
            None
        } else {
            Some(variants)
        }
    }

    pub(crate) fn parse_let_declaration(&mut self) -> Option<DeclarationKind> {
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
            return self
                .parse_function_after_name(start, recursive, name)
                .map(DeclarationKind::Function);
        }
        if recursive {
            self.unexpected("`let rec` must declare a function");
            return None;
        }
        self.parse_binding_after_name(start, mutable, mode, name, false)
            .map(DeclarationKind::Binding)
    }

    pub(crate) fn parse_binding_after_name(
        &mut self,
        start: u32,
        mutable: bool,
        mode: BindingMode,
        name: String,
        local: bool,
    ) -> Option<Binding> {
        let annotation = if self.take_symbol(Symbol::Colon).is_some() {
            self.parse_type_expression()
        } else {
            None
        };
        self.expect_symbol(Symbol::Assign, "expected `=` in binding declaration");
        let value = if local {
            self.parse_binding_value()?
        } else {
            self.parse_expression()?
        };
        self.expect_symbol(Symbol::Semicolon, "expected `;` after binding declaration");
        Some(Binding {
            id: self.node_id(),
            mutable,
            mode,
            name,
            annotation,
            value,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// A local `let`'s value: `move place` states that the `let` moves the
    /// place (02 §06.01.04 "A `let` from a place", rule 5), as the `move`
    /// mark on an argument does; `move` before a lambda is a `move` lambda.
    fn parse_binding_value(&mut self) -> Option<Expression> {
        if !self.at_keyword(Keyword::Move) || self.move_starts_lambda() {
            return self.parse_expression();
        }
        let start = self.bump().span.start;
        let operand = self.parse_expression()?;
        let span = Span {
            start,
            end: operand.span.end,
        };
        Some(Expression {
            id: self.node_id(),
            kind: ExpressionKind::Unary {
                operator: UnaryOperator::Move,
                operand: Box::new(operand),
            },
            span,
        })
    }

    /// `test "name" { … }` (05 §13.08): a function with no parameters and a
    /// `unit` result, named `test#N` in file order.
    pub(crate) fn parse_test_declaration(&mut self) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        self.plain_literal_only("a test's name");
        let name_token = self.bump();
        let TokenKind::StringLiteral(name) = name_token.kind else {
            unreachable!("`test` before anything but a string is read as a name");
        };
        if !self.at_symbol(Symbol::LeftBrace) {
            self.unexpected("expected `{` after the test's name: a test takes no parameters");
            self.synchronize_declaration();
            return None;
        }
        let body = self.parse_block(false)?;
        self.no_semicolon_after_brace();
        let function_name = format!("test#{}", self.tests);
        self.tests += 1;
        Some(DeclarationKind::Function(Function {
            id: self.node_id(),
            recursive: false,
            name: function_name,
            type_parameters: Vec::new(),
            parameters: Vec::new(),
            result: None,
            where_clause: Vec::new(),
            body: Some(body),
            effects: None,
            attribute_start: start,
            signature: None,
            test: Some((name, name_token.span)),
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    pub(crate) fn parse_function_after_name(
        &mut self,
        start: u32,
        recursive: bool,
        name: String,
    ) -> Option<Function> {
        let type_parameters = self.parse_type_parameters();
        self.expect_symbol(Symbol::LeftParen, "expected `(` after function name");
        let mut parameters = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
            let param_start = self.current().span.start;
            let (mode, mutable) = self.take_parameter_mode();
            let (param_name, name_span) = self.take_this_or_param_name()?;
            let ty = if self.take_symbol(Symbol::Colon).is_some() {
                self.unsized_head = true;
                self.parameter_head = true;
                self.parse_type_expression()
            } else {
                None
            };
            let ty = self.parameter_type(mode, &param_name, name_span, ty);
            parameters.push(Parameter {
                id: self.node_id(),
                name: param_name,
                ty,
                mode,
                mutable,
                span: Span {
                    start: param_start,
                    end: self.previous().span.end,
                },
            });
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.expect_symbol(Symbol::RightParen, "expected `)` after parameters");
        let result = if self.take_symbol(Symbol::Colon).is_some() {
            self.parse_type_expression()
        } else {
            None
        };
        self.skip_from_clause();
        let where_clause = self.parse_where_clause();
        let body = if self.at_symbol(Symbol::LeftBrace) {
            // Normal function with body: parse_block consumes the `{`
            self.body_returns = result.as_ref().is_some_and(
                |ty| !matches!(ty.path.as_slice(), [only] if only == "unit" || only == "never"),
            );
            let block = self.parse_block(false)?;
            self.no_semicolon_after_brace();
            Some(block)
        } else if let Some(semicolon) = self.take_symbol(Symbol::Semicolon) {
            // A bodyless signature is only allowed in `.srd` schema files.
            if !self.is_srd() {
                self.error(
                    "P0009",
                    format!(
                        "function `{name}` needs a body; bodyless signatures belong in `.srd` files"
                    ),
                    self.source.range(Span {
                        start,
                        end: semicolon.span.end,
                    }),
                );
            }
            None
        } else {
            self.unexpected("expected `{` to begin function body or `;` after result type");
            return None;
        };
        Some(Function {
            id: self.node_id(),
            recursive,
            name,
            type_parameters,
            parameters,
            result,
            where_clause,
            body,
            effects: None,
            attribute_start: start,
            signature: None,
            test: None,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// `impl …`, after `unsafe` when `unsafe_start` gives where it starts.
    /// Each `when Trait` section of the block becomes its own impl, queued
    /// in `sections` (01 §05.04).
    pub(crate) fn parse_impl_declaration(
        &mut self,
        unsafe_start: Option<u32>,
    ) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        let start = unsafe_start.unwrap_or(start);
        let head = self.position;
        let type_parameters = self.parse_type_parameters();
        let target_at = self.position;
        self.unsized_head = true;
        let first = self.parse_type_expression()?;
        let long_form = self.at_keyword(Keyword::For);
        let (trait_ref, target) = if self.take_keyword(Keyword::For) {
            self.unsized_head = true;
            (Some(first), self.parse_type_expression()?)
        } else {
            (None, first)
        };
        self.expect_symbol(Symbol::Assign, "expected `=` after impl target");
        self.expect_symbol(Symbol::LeftBrace, "expected `{` after impl target");
        let mut methods = Vec::new();
        let mut associated_types = Vec::new();
        let mut has_sections = false;
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            let unsafe_section = self.at_keyword(Keyword::Unsafe)
                && self.peek_n(1).kind == TokenKind::Keyword(Keyword::When);
            if self.at_keyword(Keyword::When) || unsafe_section {
                let block = (trait_ref.is_none()).then_some((head, target_at));
                self.parse_when_section(block)?;
                has_sections = true;
                continue;
            }
            self.parse_impl_member(&mut associated_types, &mut methods)?;
        }
        let close = self.current().span;
        self.expect_symbol(Symbol::RightBrace, "expected `}` after impl methods");
        if long_form {
            if let Some(trait_ref) = &trait_ref {
                self.long_form_impl(
                    start,
                    unsafe_start.is_some(),
                    head,
                    trait_ref,
                    &target,
                    close,
                );
            }
        }
        self.end_declaration("expected `;` after impl block");
        let only_sections = has_sections && methods.is_empty() && associated_types.is_empty();
        Some(DeclarationKind::Impl(ImplDeclaration {
            type_parameters,
            trait_ref,
            target,
            associated_types,
            methods,
            is_unsafe: unsafe_start.is_some(),
            section: false,
            only_sections,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    /// One member of an impl block or a `when` section: an associated type
    /// or a method. `None` stops the block.
    fn parse_impl_member(
        &mut self,
        associated_types: &mut Vec<AssociatedTypeBinding>,
        methods: &mut Vec<Function>,
    ) -> Option<()> {
        if self.at_keyword(Keyword::Type) {
            if let Some(binding) = self.parse_associated_type_binding() {
                associated_types.push(binding);
            }
            return Some(());
        }
        let attribute_start = self.current().span.start;
        let effects = self.parse_member_effects();
        if !self.at_keyword(Keyword::Let) {
            self.unexpected("expected a method declaration");
            self.synchronize_declaration();
            return Some(());
        }
        let method = self.parse_member_function("impl members must be functions")?;
        let method = method.map(|method| Function {
            effects,
            attribute_start,
            ..method
        });
        if let Some(method) = method {
            self.check_method_body_placement(&method);
            methods.push(method);
        }
        Some(())
    }

    /// `impl Type = { when Trait { … } }`: an impl is a `when` section of its
    /// type's block (01 §05.04.06), so the long form is P0028, whose proven
    /// repair writes the section in a block of its own. A blanket impl's
    /// block is on its type parameter: `impl<T: Show> T = { when Loud; }`.
    fn long_form_impl(
        &mut self,
        start: u32,
        is_unsafe: bool,
        head: usize,
        trait_ref: &TypeExpression,
        target: &TypeExpression,
        close: Span,
    ) {
        let text = self.source.text();
        let parameters = {
            let from = self.tokens[head].span.start as usize;
            let to = trait_ref.span.start as usize;
            text[from..to].trim().to_owned()
        };
        let slice = |span: Span| text[span.start as usize..span.end as usize].to_owned();
        let trait_text = slice(trait_ref.span);
        let target_text = slice(target.span);
        let inner = &text[target.span.end as usize..close.start as usize];
        let inner = &inner[inner.find('{').map_or(0, |at| at + 1)..];
        let when = format!(
            "{}when {trait_text}",
            if is_unsafe { "unsafe " } else { "" }
        );
        let section = if inner.trim().is_empty() {
            format!("{when};")
        } else {
            let members: String = inner
                .trim_matches('\n')
                .lines()
                .map(|line| {
                    if line.trim().is_empty() {
                        "\n".to_owned()
                    } else {
                        format!("  {line}\n")
                    }
                })
                .collect();
            if inner.contains('\n') {
                format!("{when} {{\n{members}  }}")
            } else {
                format!("{when} {{{inner}}}")
            }
        };
        let replacement = if inner.contains('\n') && !inner.trim().is_empty() {
            format!("impl{parameters} {target_text} = {{\n  {section}\n}}")
        } else {
            format!("impl{parameters} {target_text} = {{ {section} }}")
        };
        let range = self.source.range(Span {
            start,
            end: close.end,
        });
        let mut diagnostic = Diagnostic::error(
            "P0028",
            format!("an impl is a `when` section of its type's block: `impl{parameters} {target_text} = {{ {when} … }}`"),
            self.source.range(trait_ref.span),
        );
        diagnostic.repairs.push(crate::diagnostic::Repair {
            label: format!("write `{when}` in `{target_text}`'s block"),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit { range, replacement }],
        });
        self.diagnostics.push(diagnostic);
    }

    /// `when Trait;` or `when Trait { … }` (01 §05.04). `block` gives where
    /// the type's block writes its type parameters and its target; `None`
    /// in an `impl Trait for Type`, where a section is P0001.
    fn parse_when_section(&mut self, block: Option<(usize, usize)>) -> Option<()> {
        let start = self.current().span.start;
        let is_unsafe = self.take_keyword(Keyword::Unsafe);
        self.bump();
        if block.is_none() {
            self.error(
                "P0001",
                "a `when` section belongs in the type's own `impl` block".to_owned(),
                self.source.range(self.previous().span),
            );
        }
        self.unsized_head = true;
        let trait_ref = self.parse_type_expression()?;
        let mut methods = Vec::new();
        let mut associated_types = Vec::new();
        if self.take_symbol(Symbol::Semicolon).is_none() {
            self.expect_symbol(
                Symbol::LeftBrace,
                "expected `;` or `{` after the section's trait",
            );
            while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
                if self.at_keyword(Keyword::When) {
                    self.unexpected("a `when` section can't hold another");
                    self.synchronize_declaration();
                    continue;
                }
                self.parse_impl_member(&mut associated_types, &mut methods)?;
            }
            self.expect_symbol(Symbol::RightBrace, "expected `}` after the section");
            self.no_semicolon_after_brace();
        }
        let span = Span {
            start,
            end: self.previous().span.end,
        };
        let Some((head, target_at)) = block else {
            return Some(());
        };
        // The block's type parameters and target, parsed again from their
        // tokens: new nodes, at the text the user wrote.
        let resume = self.position;
        let reported = self.diagnostics.len();
        self.position = head;
        let type_parameters = self.parse_type_parameters();
        self.position = target_at;
        self.unsized_head = true;
        let target = self.parse_type_expression();
        self.diagnostics.truncate(reported);
        self.position = resume;
        self.sections.push(Declaration {
            attributes: Vec::new(),
            exported: false,
            kind: DeclarationKind::Impl(ImplDeclaration {
                type_parameters,
                trait_ref: Some(trait_ref),
                target: target?,
                associated_types,
                methods,
                is_unsafe,
                section: true,
                only_sections: false,
                span,
            }),
            span,
        });
        Some(())
    }

    /// Parses `let name(...)...;` inside an `impl` or `trait` block. `None`
    /// stops the block; `Some(None)` skips a member that is not a function.
    fn parse_member_function(&mut self, not_function: &str) -> Option<Option<Function>> {
        let method_start = self.bump().span.start;
        let recursive = self.take_keyword(Keyword::Rec);
        let (name, _) = self.expect_member_name("expected a method name")?;
        if !self.at_symbol(Symbol::LeftParen) && !self.at_symbol(Symbol::Less) {
            self.unexpected(not_function);
            self.synchronize_declaration();
            return Some(None);
        }
        Some(Some(self.parse_function_after_name(
            method_start,
            recursive,
            name,
        )?))
    }

    /// `type Item = i32;` in an impl. It declares a type, so it belongs in
    /// the `.srd` file (P0003).
    fn parse_associated_type_binding(&mut self) -> Option<AssociatedTypeBinding> {
        let start = self.bump().span.start;
        if !self.is_srd() {
            self.error(
                "P0003",
                "associated types are only declared in `.srd` files".to_string(),
                self.source.range(self.previous().span),
            );
        }
        let (name, _) = self.expect_identifier("expected an associated type name")?;
        self.expect_symbol(
            Symbol::Assign,
            "expected `=` after the associated type name",
        );
        self.unsized_head = true;
        let ty = self.parse_type_expression()?;
        self.expect_symbol(Symbol::Semicolon, "expected `;` after the associated type");
        Some(AssociatedTypeBinding {
            id: self.node_id(),
            name,
            ty,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// Parses `trait Name<T> = { type Item: Bound; let f(this): R; };` (06
    /// §15.16 `trait_declaration`). Only `.srd` files reach here.
    pub(crate) fn parse_trait_declaration(&mut self) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        let (name, _) = self.expect_identifier("expected a trait name")?;
        let type_parameters = self.parse_type_parameters();
        self.expect_symbol(Symbol::Assign, "expected `=` after the trait name");
        self.expect_symbol(Symbol::LeftBrace, "expected `{` to begin the trait");
        let mut methods = Vec::new();
        let mut associated_types = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            if self.at_keyword(Keyword::Type) {
                let item_start = self.bump().span.start;
                let (item_name, _) = self.expect_identifier("expected an associated type name")?;
                let bounds = if self.take_symbol(Symbol::Colon).is_some() {
                    self.parse_bounds()
                } else {
                    Vec::new()
                };
                self.expect_symbol(Symbol::Semicolon, "expected `;` after the associated type");
                associated_types.push(AssociatedType {
                    id: self.node_id(),
                    name: item_name,
                    bounds,
                    span: Span {
                        start: item_start,
                        end: self.previous().span.end,
                    },
                });
                continue;
            }
            let attribute_start = self.current().span.start;
            let effects = self.parse_member_effects();
            if !self.at_keyword(Keyword::Let) {
                self.unexpected("expected a method signature or an associated type");
                self.synchronize_declaration();
                continue;
            }
            let method = self.parse_member_function("trait members must be functions")?;
            let method = method.map(|method| Function {
                effects,
                attribute_start,
                ..method
            });
            if let Some(method) = method {
                // A body here is the method's default.
                methods.push(method);
            }
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` after the trait");
        self.end_declaration("expected `;` after the trait");
        Some(DeclarationKind::Trait(TraitDeclaration {
            id: self.node_id(),
            name,
            type_parameters,
            associated_types,
            methods,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    /// Method bodies belong in the mirrored `.sr` file, not in `.srd`.
    fn check_method_body_placement(&mut self, method: &Function) {
        if self.is_srd() && method.body.is_some() {
            self.error(
                "P0008",
                format!(
                    "method `{}` has a body in a `.srd` file; move the body to the mirrored `.sr` file",
                    method.name
                ),
                self.source.range(method.span),
            );
        }
    }

    pub(crate) fn parse_import_declaration(&mut self) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        let mut module = Vec::new();
        let (first, _) = self.expect_identifier("expected a module path")?;
        module.push(first);
        while self.take_symbol(Symbol::Colon).is_some() {
            let (part, _) = self.expect_identifier("expected a module path segment")?;
            module.push(part);
        }
        self.expect_symbol(Symbol::LeftParen, "expected `(` before imported names");
        let mut items = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
            let item_start = self.current().span.start;
            let (name, _) = self.expect_identifier("expected an imported name")?;
            let alias = if self.take_keyword(Keyword::As) {
                self.take_identifier().or_else(|| {
                    self.unexpected("expected an alias after `as`");
                    None
                })
            } else {
                None
            };
            items.push(ImportItem {
                name,
                alias,
                span: Span {
                    start: item_start,
                    end: self.previous().span.end,
                },
            });
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.expect_symbol(Symbol::RightParen, "expected `)` after imported names");
        self.expect_symbol(Symbol::Semicolon, "expected `;` after import");
        Some(DeclarationKind::Import(ImportDeclaration {
            module,
            items,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    pub(crate) fn parse_extern_declaration(&mut self) -> Option<DeclarationKind> {
        let start = self.bump().span.start;
        self.plain_literal_only("an `extern` ABI");
        let abi = if let TokenKind::StringLiteral(abi) = self.current().kind.clone() {
            self.bump();
            abi
        } else {
            self.unexpected("expected an ABI string literal after `extern`");
            return None;
        };
        self.expect_symbol(Symbol::LeftBrace, "expected `{` after the ABI string");
        let mut items = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightBrace) {
            let before = self.position;
            match self.parse_extern_item() {
                Some(item) => items.push(item),
                None => {
                    self.synchronize_statement();
                    if self.position == before && !self.at_symbol(Symbol::RightBrace) {
                        self.bump();
                    }
                }
            }
        }
        self.expect_symbol(Symbol::RightBrace, "expected `}` after extern items");
        self.end_declaration("expected `;` after extern block");
        Some(DeclarationKind::Extern(ExternDeclaration {
            abi,
            items,
            span: Span {
                start,
                end: self.previous().span.end,
            },
        }))
    }

    pub(crate) fn parse_extern_item(&mut self) -> Option<ExternItem> {
        let mut link_name = None;
        let mut link_name_span = None;
        let mut effects = None;
        for attribute in self.parse_attributes() {
            if attribute.name == "effects" && effects.is_none() {
                effects = Some(self.effects_attribute(&attribute));
            } else if attribute.name == "effects" {
                self.unexpected("an extern item takes one `@effects`; list every effect in it");
                return None;
            } else if attribute.name == "link_name" {
                match attribute.arguments.as_slice() {
                    [AttributeArgument::Literal(Literal::String(name))] => {
                        link_name = Some(name.clone());
                        link_name_span = Some(attribute.span);
                    }
                    _ => {
                        self.unexpected("`@link_name` takes one string literal");
                        return None;
                    }
                }
            } else {
                self.unexpected("only `@link_name` and `@effects` are valid on extern items");
                return None;
            }
        }
        let start = self.current().span.start;
        let direction = if self.take_keyword(Keyword::Import) {
            ExternDirection::Import
        } else if self.take_keyword(Keyword::Export) {
            ExternDirection::Export
        } else {
            self.unexpected("expected `import` or `export`");
            return None;
        };
        if let (ExternDirection::Export, Some(effects)) = (direction, &effects) {
            self.error(
                "P0001",
                "`@effects` belongs on the exported function's own declaration, not its `extern` item"
                    .to_string(),
                self.source.range(effects.span),
            );
        }
        if !self.take_keyword(Keyword::Let) {
            self.unexpected("expected `let` in extern item");
            return None;
        }
        let mutable = self.take_keyword(Keyword::Mut);
        let (name, _) = self.expect_identifier("expected an extern name")?;
        if self.at_symbol(Symbol::LeftParen) {
            if mutable {
                self.unexpected("`mut` is not valid on an extern function");
                return None;
            }
            let parameters = self.parse_extern_parameters()?;
            self.expect_symbol(Symbol::Colon, "expected `:` before the extern result type");
            self.unsized_head = true;
            let result = self.parse_type_expression()?;
            self.expect_symbol(Symbol::Semicolon, "expected `;` after extern function");
            Some(ExternItem::Function(ExternFunction {
                direction,
                name,
                parameters,
                result,
                link_name,
                link_name_span,
                effects,
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            }))
        } else {
            if let Some(effects) = &effects {
                self.error(
                    "P0001",
                    "`@effects` applies to extern functions; using extern data is `unsafe`"
                        .to_string(),
                    self.source.range(effects.span),
                );
            }
            self.expect_symbol(Symbol::Colon, "expected `:` before the extern data type");
            self.unsized_head = true;
            let ty = self.parse_type_expression()?;
            self.expect_symbol(Symbol::Semicolon, "expected `;` after extern data item");
            Some(ExternItem::Data(ExternData {
                direction,
                mutable,
                name,
                ty,
                link_name,
                link_name_span,
                span: Span {
                    start,
                    end: self.previous().span.end,
                },
            }))
        }
    }

    pub(crate) fn parse_extern_parameters(&mut self) -> Option<Vec<Parameter>> {
        self.expect_symbol(Symbol::LeftParen, "expected `(` after extern function name");
        let mut parameters = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
            let param_start = self.current().span.start;
            let (mode, mutable) = self.take_parameter_mode();
            let (param_name, name_span) = self.expect_identifier("expected a parameter name")?;
            let ty = if self.take_symbol(Symbol::Colon).is_some() {
                self.unsized_head = true;
                self.parameter_head = true;
                self.parse_type_expression()
            } else {
                None
            };
            let ty = self.parameter_type(mode, &param_name, name_span, ty);
            parameters.push(Parameter {
                id: self.node_id(),
                name: param_name,
                ty,
                mode,
                mutable,
                span: Span {
                    start: param_start,
                    end: self.previous().span.end,
                },
            });
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.expect_symbol(Symbol::RightParen, "expected `)` after parameters");
        Some(parameters)
    }

    /// Whether a type expression can start at the current token.
    fn at_type_start(&self) -> bool {
        matches!(self.current().kind, TokenKind::Identifier)
            || self.at_keyword(Keyword::Dyn)
            || self.at_keyword(Keyword::Self_)
            || self.at_symbol(Symbol::LeftParen)
            || self.at_symbol(Symbol::Ampersand)
            || self.at_symbol(Symbol::AndAnd)
    }

    pub(crate) fn parse_type_expression(&mut self) -> Option<TypeExpression> {
        let unsized_head = std::mem::take(&mut self.unsized_head);
        let parameter_head = std::mem::take(&mut self.parameter_head);
        let bound_head = std::mem::take(&mut self.bound_head);
        let start = self.current().span.start;
        let mut references = Vec::new();
        loop {
            if self.take_symbol(Symbol::AndAnd).is_some() {
                references.extend([ReferenceKind::Shared, ReferenceKind::Shared]);
            } else if self.take_symbol(Symbol::Ampersand).is_some() {
                references.push(if self.take_keyword(Keyword::Mut) {
                    ReferenceKind::Mutable
                } else {
                    ReferenceKind::Shared
                });
            } else {
                break;
            }
        }
        // Each `&` is a level of the type.
        if !self.enter_levels(references.len()) {
            return None;
        }
        self.leave(references.len());
        // `dyn Fn(...)` is a callable type; `dyn Trait<…>` a trait object
        // (01 §05.04), its path and arguments read like a type's.
        if self.at_symbol(Symbol::LeftParen) {
            return self.parse_tuple_type(start, references);
        }
        let dynamic = self.take_keyword(Keyword::Dyn);
        if dynamic && self.at_identifier("Fn") {
            return self.parse_callable_type(start, references, true);
        }
        if self.at_identifier("Fn") && self.peek_n(1).kind == TokenKind::Symbol(Symbol::LeftParen) {
            self.unexpected(
                "`Fn(...)` without `dyn` is a bound, as in `F: Fn(i32) -> i32`; write `dyn Fn(...)` for a callable a parameter reads",
            );
            self.skip_type_expression_tail();
            return None;
        }
        let path_start = self.current().span.start;
        let (mut first, _) = self.take_self_or_type_name()?;
        // `physics2d:Body` names a dependency's type (06 §15.12 "Names from
        // other packages"); the key is lowercase, so `T: Copy` stays a bound.
        // The formatter writes it tight. A `where` predicate's subject is a
        // type parameter, so `where i32: Copy` reads a bound there.
        let mut package = None;
        if !bound_head
            && self.at_symbol(Symbol::Colon)
            && first.starts_with(|c: char| c.is_ascii_lowercase())
            && self.peek_n(1).kind == TokenKind::Identifier
        {
            self.take_symbol(Symbol::Colon);
            let (name, _) = self.expect_identifier("expected a type name after the package")?;
            package = Some(std::mem::replace(&mut first, name));
        }
        let mut path = vec![first];
        while self.take_symbol(Symbol::Dot).is_some() {
            let (part, _) = self.expect_identifier("expected a type path segment")?;
            path.push(part);
        }
        let path_end = self.previous().span.end;
        let (arguments, associated) = if self.at_symbol(Symbol::Less) {
            // `View<str>` is `&str`, not a view of a view.
            self.viewed_argument =
                matches!(path.as_slice(), [name] if name == "View" || name == "ViewMut");
            self.parse_type_arguments(true)?
        } else {
            (Vec::new(), Vec::new())
        };
        // `dyn Show + Send`: the thread capabilities it states (03 §10.01).
        let capabilities = if dynamic {
            self.parse_dyn_capabilities()
        } else {
            Capabilities::default()
        };
        // `dyn Show @effects(io)`: what dropping it may do (03 §09.03).
        let effects = if dynamic && self.at_symbol(Symbol::At) {
            match self.parse_type_effects("only `@effects(...)` may follow a `dyn` type") {
                Ok(effects) => effects,
                Err(open) => {
                    self.skip_type_tail_within(open);
                    return None;
                }
            }
        } else {
            EffectSet::EMPTY
        };
        let span = Span {
            start,
            end: self.previous().span.end,
        };
        // `View<T>` is `&T` and `ViewMut<T>` is `&mut T`; a view of a view
        // is a view (02 §06.01.07).
        if let ([name], [_], true, false) = (
            path.as_slice(),
            arguments.as_slice(),
            associated.is_empty(),
            dynamic,
        ) {
            let kind = match name.as_str() {
                "View" => Some(ReferenceKind::Shared),
                "ViewMut" => Some(ReferenceKind::Mutable),
                _ => None,
            };
            if let Some(kind) = kind {
                let mut viewed = arguments.into_iter().next().expect("one argument");
                if kind == ReferenceKind::Mutable {
                    self.view_mut_of_slice(span, &viewed);
                }
                match viewed.references.first_mut() {
                    Some(inner) => {
                        if kind == ReferenceKind::Shared {
                            *inner = ReferenceKind::Shared;
                        }
                    }
                    None => viewed.references.push(kind),
                }
                let mut written = references;
                written.extend(viewed.references);
                viewed.references = written;
                viewed.span = span;
                return Some(viewed);
            }
        }
        // `SliceMut<T>` is the writable view of a slice (02 §06.01.07).
        if !dynamic
            && associated.is_empty()
            && arguments.len() == 1
            && matches!(path.as_slice(), [name] if name == "SliceMut")
        {
            path = vec!["Slice".to_owned()];
            references.push(ReferenceKind::Mutable);
        }
        if !parameter_head {
            self.reference_in_type(span);
        }
        // A bare `str` or `Slice<T>` is a view where a value is wanted.
        let view = !unsized_head
            && references.is_empty()
            && !dynamic
            && match path.as_slice() {
                [name] => {
                    name == "str" && arguments.is_empty() || name == "Slice" && arguments.len() == 1
                }
                _ => false,
            };
        if view {
            references.push(ReferenceKind::Shared);
        }
        Some(TypeExpression {
            package,
            id: self.node_id(),
            path,
            arguments,
            associated,
            references,
            callable: None,
            dynamic,
            effects,
            capabilities,
            constant: None,
            tuple: false,
            path_span: Span {
                start: path_start,
                end: path_end,
            },
            span: Span {
                start,
                end: self.previous().span.end,
            },
        })
    }

    /// `(A, B, …)` (06 §15.16 `tuple_type`): two or more elements.
    fn parse_tuple_type(
        &mut self,
        start: u32,
        references: Vec<ReferenceKind>,
    ) -> Option<TypeExpression> {
        self.bump(); // `(`
        if !self.enter_levels(1) {
            return None;
        }
        let mut elements = Vec::new();
        let mut complete = true;
        while !self.at_eof() && !self.at_symbol(Symbol::RightParen) {
            match self.parse_type_expression() {
                Some(element) => elements.push(element),
                None => {
                    complete = false;
                    break;
                }
            }
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        self.leave(1);
        if !complete {
            self.skip_type_tail_within(1);
            return None;
        }
        if !self.expect_symbol(Symbol::RightParen, "expected `,` or `)` in a tuple type") {
            return None;
        }
        let span = Span {
            start,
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
                "a tuple type has two or more elements, as in `(i32, bool)`, and no trailing `,`",
                self.source.range(span),
            );
        }
        Some(TypeExpression {
            package: None,
            id: self.node_id(),
            path: Vec::new(),
            arguments: elements,
            associated: Vec::new(),
            references,
            callable: None,
            dynamic: false,
            effects: EffectSet::EMPTY,
            capabilities: Default::default(),
            constant: None,
            tuple: true,
            path_span: span,
            span,
        })
    }

    /// Parses `<A, B, Item = C>` (06 §15.16 `type_arguments`). Associated-type
    /// arguments come after the others; a turbofish takes none
    /// (`associated` false). Constant arguments are P0002: arrays
    /// build them. `None` after an error, with the arguments skipped.
    pub(crate) fn parse_type_arguments(
        &mut self,
        associated: bool,
    ) -> Option<(Vec<TypeExpression>, Vec<AssociatedTypeArgument>)> {
        self.bump(); // `<`
                     // The arguments are a level of the type.
        if !self.enter_levels(1) {
            return None;
        }
        let arguments = self.parse_type_argument_list(associated);
        self.leave(1);
        if arguments.is_none() {
            self.skip_angle_arguments_within(1);
        }
        arguments
    }

    fn parse_type_argument_list(
        &mut self,
        allow_associated: bool,
    ) -> Option<(Vec<TypeExpression>, Vec<AssociatedTypeArgument>)> {
        let mut arguments = Vec::new();
        let mut associated: Vec<AssociatedTypeArgument> = Vec::new();
        while !self.at_eof() && !self.at_symbol(Symbol::Greater) {
            if matches!(self.current().kind, TokenKind::IntegerLiteral { .. }) {
                arguments.push(self.parse_constant_type_argument()?);
                if self.take_symbol(Symbol::Comma).is_none() {
                    break;
                }
                continue;
            }
            if self.current().kind == TokenKind::Identifier
                && self.peek_n(1).kind == TokenKind::Symbol(Symbol::Assign)
            {
                if !allow_associated {
                    self.unexpected("a turbofish names types only, not `Item = …`");
                    return None;
                }
                let start = self.current().span.start;
                let (name, _) = self.expect_identifier("expected an associated type name")?;
                self.bump(); // `=`
                self.unsized_head = true;
                let ty = self.parse_type_expression()?;
                associated.push(AssociatedTypeArgument {
                    name,
                    ty,
                    span: Span {
                        start,
                        end: self.previous().span.end,
                    },
                });
            } else if !associated.is_empty() {
                self.unexpected("type arguments come before associated-type arguments, as in `Trait<A, Item = B>`");
                return None;
            } else {
                self.unsized_head = std::mem::take(&mut self.viewed_argument);
                arguments.push(self.parse_type_expression()?);
            }
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        if !self.expect_closing_angle("expected `>` after the type arguments") {
            return None;
        }
        Some((arguments, associated))
    }

    /// A constant argument, the `4` of `Array<f32, 4>` (02 §07.03): a plain
    /// decimal literal. The checker decides where one may stand.
    fn parse_constant_type_argument(&mut self) -> Option<TypeExpression> {
        let token = self.current().clone();
        let text = self.source.slice(token.span).unwrap_or_default().to_owned();
        let value = match &token.kind {
            TokenKind::IntegerLiteral { suffix: None, .. } => text.parse::<u64>().ok(),
            _ => None,
        };
        let Some(value) = value else {
            self.unexpected(
                "a constant argument is a plain decimal literal, as in `Array<f32, 4>`",
            );
            return None;
        };
        self.bump();
        Some(TypeExpression {
            package: None,
            id: self.node_id(),
            path: vec![value.to_string()],
            arguments: Vec::new(),
            associated: Vec::new(),
            references: Vec::new(),
            callable: None,
            dynamic: false,
            effects: EffectSet::EMPTY,
            capabilities: Default::default(),
            constant: Some(value),
            tuple: false,
            path_span: token.span,
            span: token.span,
        })
    }

    /// `Fn(A, B) -> R @effects(io)` after `dyn` (06 §15.16 `function_type`).
    fn parse_callable_type(
        &mut self,
        start: u32,
        references: Vec<ReferenceKind>,
        dynamic: bool,
    ) -> Option<TypeExpression> {
        // A callable type nests types, so it is a level of its own.
        if !self.enter_levels(1) {
            return None;
        }
        let callable = self.parse_callable_parts(dynamic);
        self.leave(1);
        let (callable, capabilities) = match callable {
            Ok(callable) => callable,
            Err(open) => {
                // Skip past the parentheses the failure left open, then the
                // rest of the type, so the enclosing list sees one error.
                self.skip_type_tail_within(open);
                return None;
            }
        };
        let end = self.previous().span.end;
        Some(TypeExpression {
            package: None,
            id: self.node_id(),
            path: Vec::new(),
            arguments: Vec::new(),
            associated: Vec::new(),
            references,
            callable: Some(Box::new(callable)),
            dynamic,
            effects: EffectSet::EMPTY,
            capabilities,
            constant: None,
            tuple: false,
            path_span: Span { start, end },
            span: Span { start, end },
        })
    }

    /// Parses `Fn(A, B) -> R @effects(e)`. On failure, gives how many
    /// parentheses it left open.
    /// After `dyn`, `+ Send` may follow the result (03 §10.01); in a bound,
    /// `+` starts the next bound.
    fn parse_callable_parts(
        &mut self,
        dynamic: bool,
    ) -> Result<(CallableType, Capabilities), usize> {
        self.bump(); // `Fn`
        if !self.expect_symbol(Symbol::LeftParen, "expected `(` after `Fn`") {
            return Err(0);
        }
        let mut parameters = Vec::new();
        let mut modes = Vec::new();
        while !self.at_symbol(Symbol::RightParen) && !self.at_eof() {
            let (mode, _) = self.take_parameter_mode();
            self.unsized_head = true;
            self.parameter_head = true;
            let mut parameter = self.parse_type_expression().ok_or(1usize)?;
            self.reference_in_parameter(mode, None, &parameter);
            if mode == ParameterMode::Mut {
                parameter.references.insert(0, ReferenceKind::Mutable);
            }
            parameters.push(parameter);
            modes.push(mode);
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        if !self.expect_symbol(Symbol::RightParen, "expected `)` after the parameter types") {
            return Err(1);
        }
        if !self.expect_symbol(
            Symbol::Arrow,
            "expected `->` and a result type: `dyn Fn(A) -> R`",
        ) {
            return Err(0);
        }
        let result = self.parse_type_expression().ok_or(0usize)?;
        let capabilities = if dynamic {
            self.parse_dyn_capabilities()
        } else {
            Capabilities::default()
        };
        let effects_stated = self.at_symbol(Symbol::At);
        let effects = if effects_stated {
            self.parse_type_effects("only `@effects(...)` may follow a `dyn Fn` type")?
        } else {
            EffectSet::EMPTY
        };
        Ok((
            CallableType {
                parameters,
                modes,
                result,
                effects,
                effects_stated,
            },
            capabilities,
        ))
    }

    /// `+ Send + Sync` after a `dyn` type (03 §10.01): a `+` there always
    /// extends the `dyn` type. Any other name is P0022.
    fn parse_dyn_capabilities(&mut self) -> Capabilities {
        let mut capabilities = Capabilities::default();
        while self.at_symbol(Symbol::Plus) {
            self.bump();
            let token = self.current().clone();
            let Some((name, _)) = self.expect_identifier("expected `Send` or `Sync` after `+`")
            else {
                break;
            };
            match name.as_str() {
                "Send" => capabilities.send = true,
                "Sync" => capabilities.sync = true,
                _ => self.error(
                    "P0022",
                    format!(
                        "only `Send` and `Sync` may follow `+` in a `dyn` type, not `{name}`; write other bounds on a type parameter"
                    ),
                    self.source.range(token.span),
                ),
            }
            // A generic argument list after the name is part of the error.
            if self.at_symbol(Symbol::Less) {
                let _ = self.parse_type_arguments(true);
            }
        }
        capabilities
    }

    /// `@effects(a, b)` after a `dyn` type; any other attribute is P0001
    /// with `other`. On failure, gives how many parentheses it left open.
    fn parse_type_effects(&mut self, other: &str) -> Result<EffectSet, usize> {
        if self.peek_n(1).kind != TokenKind::Identifier
            || self.source.slice(self.peek_n(1).span) != Some("effects")
        {
            self.unexpected(other);
            return Err(0);
        }
        self.bump();
        self.bump();
        if !self.expect_symbol(Symbol::LeftParen, "expected `(` after `@effects`") {
            return Err(0);
        }
        let mut effects = EffectSet::EMPTY;
        while !self.at_symbol(Symbol::RightParen) && !self.at_eof() {
            let (effect, span) = if self.at_keyword(Keyword::Unsafe) {
                ("unsafe".to_owned(), self.bump().span)
            } else {
                self.expect_identifier("expected an effect name")
                    .ok_or(1usize)?
            };
            effects.extend(self.effect_named(&effect, span));
            if self.take_symbol(Symbol::Comma).is_none() {
                break;
            }
        }
        if !self.expect_symbol(Symbol::RightParen, "expected `)` after the effects") {
            return Err(1);
        }
        Ok(effects)
    }

    fn at_identifier(&self, text: &str) -> bool {
        self.current().kind == TokenKind::Identifier
            && self.source.slice(self.current().span) == Some(text)
    }

    pub(crate) fn skip_type_expression_tail(&mut self) {
        self.skip_type_tail_within(0);
    }

    /// Like `skip_type_expression_tail`, starting `parentheses` deep.
    fn skip_type_tail_within(&mut self, parentheses: usize) {
        let mut parentheses = parentheses;
        let mut brackets = 0usize;
        let mut angles = 0usize;
        while !self.at_eof() {
            if parentheses == 0
                && brackets == 0
                && angles == 0
                && matches!(
                    self.current().kind,
                    TokenKind::Symbol(
                        Symbol::Comma
                            | Symbol::Semicolon
                            | Symbol::RightParen
                            | Symbol::RightBrace
                            | Symbol::LeftBrace
                            | Symbol::Assign
                            // The `>` closing the type arguments this type is in.
                            | Symbol::Greater
                    )
                )
            {
                return;
            }
            match self.current().kind {
                TokenKind::Symbol(Symbol::LeftParen) => parentheses += 1,
                TokenKind::Symbol(Symbol::RightParen) if parentheses > 0 => parentheses -= 1,
                TokenKind::Symbol(Symbol::LeftBracket) => brackets += 1,
                TokenKind::Symbol(Symbol::RightBracket) if brackets > 0 => brackets -= 1,
                TokenKind::Symbol(Symbol::Less) => angles += 1,
                TokenKind::Symbol(Symbol::Greater) if angles > 0 => angles -= 1,
                _ => {}
            }
            self.bump();
        }
    }

    /// Skips to just past the `>` that closes `depth` open `<`, stopping
    /// early at a `;` or `{`.
    pub(crate) fn skip_angle_arguments_within(&mut self, depth: usize) {
        let mut depth = depth;
        while !self.at_eof() && depth > 0 {
            if self.at_symbol(Symbol::Semicolon) || self.at_symbol(Symbol::LeftBrace) {
                return;
            }
            if self.take_symbol(Symbol::Less).is_some() {
                depth += 1;
            } else if self.take_symbol(Symbol::Greater).is_some() {
                depth -= 1;
            } else {
                self.bump();
            }
        }
    }
}

/// `test` starts a test only before its name's string (05 §13.08). Anywhere
/// else it was a name before it became a keyword, so it is reported (P0025)
/// and read as that name: the file still parses and resolves, and the
/// resolver adds a repair that renames it with every use.
pub(super) fn reserved_names(
    source: &SourceFile,
    tokens: &mut [Token],
    diagnostics: &mut Vec<Diagnostic>,
) {
    for index in 0..tokens.len() {
        if tokens[index].kind != TokenKind::Keyword(Keyword::Test)
            || matches!(
                tokens.get(index + 1).map(|token| &token.kind),
                Some(TokenKind::StringLiteral(_) | TokenKind::InterpolatedString(_))
            )
        {
            continue;
        }
        tokens[index].kind = TokenKind::Identifier;
        diagnostics.push(Diagnostic::error(
            "P0025",
            "`test` is a keyword; rename it",
            source.range(tokens[index].span),
        ));
    }
}
