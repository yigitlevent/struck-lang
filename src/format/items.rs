//! Declarations: what a `.srd` file holds, functions, imports and extern
//! blocks (06 §15.15).

use super::build::{Blanks, Builder, Last};
use super::doc::{Doc, Fit};
use crate::ast::*;
use crate::lexer::{Keyword, Symbol};
use crate::source::Span;

/// A member of an `impl`, `trait` or `extern` body.
enum Member<'t> {
    Function(&'t Function),
    Other(Span),
    /// A `when Trait` section of a type's `impl` block (01 §05.04).
    Section(&'t ImplDeclaration),
}

impl Member<'_> {
    fn span(&self) -> Span {
        match self {
            Member::Function(function) => function.span,
            Member::Other(span) => *span,
            Member::Section(section) => section.span,
        }
    }
}

impl Builder<'_> {
    pub(super) fn module(&mut self, module: &Module) -> Vec<Doc> {
        // The parser gives each `when` section its own declaration right
        // after its block's: the block prints them as members.
        let mut written: Vec<(&Declaration, &[Declaration])> = Vec::new();
        let mut index = 0;
        while index < module.declarations.len() {
            let next = module.declarations[index + 1..]
                .iter()
                .position(|declaration| !is_section(declaration))
                .map_or(module.declarations.len(), |count| index + 1 + count);
            written.push((
                &module.declarations[index],
                &module.declarations[index + 1..next],
            ));
            index = next;
        }
        let spans: Vec<Span> = written
            .iter()
            .map(|(declaration, _)| declaration.span)
            .collect();
        let ends = self.ends(&spans, self.tokens.len());
        let head = self.head();
        let mut imports = Vec::new();
        let mut rest = Vec::new();
        for ((declaration, sections), end) in written.into_iter().zip(ends) {
            let mut piece = self.piece(end, |builder, out| {
                builder.declaration(declaration, sections, end, out)
            });
            if let DeclarationKind::Import(import) = &declaration.kind {
                piece.import = Some(import.module.clone());
                imports.push(piece);
            } else {
                rest.push(piece);
            }
        }
        imports.sort_by(|a, b| a.import.cmp(&b.import));
        let had_imports = !imports.is_empty();
        let mut out = head;
        out.extend(Builder::join(imports, Blanks::None));
        if had_imports && !rest.is_empty() {
            out.extend([Doc::Hard, Doc::Blank, Doc::Blank]);
        }
        out.extend(Builder::join(rest, Blanks::Kept));
        self.last = if out.is_empty() {
            Last::Start
        } else {
            Last::Comment
        };
        self.end_comments(self.tokens.len(), &mut out);
        out
    }

    fn declaration(
        &mut self,
        declaration: &Declaration,
        sections: &[Declaration],
        end: usize,
        out: &mut Vec<Doc>,
    ) {
        self.attributes(end, out);
        match &declaration.kind {
            DeclarationKind::Function(function) => self.function(function, Some(end), out),
            DeclarationKind::Binding(binding) => self.child(&binding.value, out),
            DeclarationKind::Type(ty) => self.type_declaration(ty, end, out),
            DeclarationKind::Impl(declaration_impl) => {
                let mut members: Vec<Member> = declaration_impl
                    .methods
                    .iter()
                    .map(Member::Function)
                    .chain(
                        declaration_impl
                            .associated_types
                            .iter()
                            .map(|binding| Member::Other(binding.span)),
                    )
                    .chain(sections.iter().filter_map(|section| match &section.kind {
                        DeclarationKind::Impl(section) => Some(Member::Section(section)),
                        _ => None,
                    }))
                    .collect();
                members.sort_by_key(|member| member.span().start);
                self.members(&members, Blanks::Members, out);
            }
            DeclarationKind::Trait(declaration_trait) => {
                let mut members: Vec<Member> = declaration_trait
                    .methods
                    .iter()
                    .map(Member::Function)
                    .chain(
                        declaration_trait
                            .associated_types
                            .iter()
                            .map(|associated| Member::Other(associated.span)),
                    )
                    .collect();
                members.sort_by_key(|member| member.span().start);
                self.members(&members, Blanks::Members, out);
            }
            DeclarationKind::Import(import) => self.import(import, end, out),
            DeclarationKind::Extern(declaration_extern) => {
                let members: Vec<Member> = declaration_extern
                    .items
                    .iter()
                    .map(|item| {
                        Member::Other(match item {
                            ExternItem::Function(function) => function.span,
                            ExternItem::Data(data) => data.span,
                        })
                    })
                    .collect();
                self.members(&members, Blanks::Members, out);
            }
        }
    }

    /// The attributes that start an item, each on its own line.
    pub(super) fn attributes(&mut self, end: usize, out: &mut Vec<Doc>) {
        while self.cursor + 1 < end && self.is(self.cursor, Symbol::At) {
            self.to(self.cursor + 2, out);
            if self.is(self.cursor, Symbol::LeftParen) {
                let close = self.matching(self.cursor);
                self.to(close + 1, out);
            }
            self.line(Doc::Hard, out);
        }
    }

    /// The first token from the cursor on that is `symbol`, before `end`.
    pub(super) fn find(&self, symbol: Symbol, end: usize) -> Option<usize> {
        (self.cursor..end.min(self.tokens.len())).find(|&at| self.is(at, symbol))
    }

    /// A function or method: its signature on one line, unless a comment
    /// breaks its parameters; its `where` clause on the next line.
    pub(super) fn function(&mut self, function: &Function, end: Option<usize>, out: &mut Vec<Doc>) {
        let end = end.unwrap_or_else(|| self.first(function.span.end));
        if let (Some(_), Some(body)) = (&function.test, &function.body) {
            // `test "name" { … }` (05 §13.08): no parameters, never one line.
            let open = self.first(body.span.start);
            self.to(open, out);
            self.block(body, out);
            return;
        }
        let Some(open) = self.parameters_open(end) else {
            self.to(end, out);
            return;
        };
        self.to(open, out);
        self.parameters(open, out);
        let body_open = function
            .body
            .as_ref()
            .map(|body| self.first(body.span.start));
        let signature_end = body_open.unwrap_or(end);
        let where_at = function
            .where_clause
            .first()
            .map(|predicate| self.first(predicate.span.start).saturating_sub(1))
            .filter(|&at| self.is_keyword(at, Keyword::Where));
        if let Some(where_at) = where_at {
            self.to(where_at, out);
            let clause = self.indented(|builder, docs| {
                builder.line(Doc::Hard, docs);
                builder.to(signature_end, docs);
            });
            out.push(clause);
        } else {
            self.to(signature_end, out);
        }
        if let Some(body) = &function.body {
            self.function_body(body, out);
        }
    }

    /// The `(` of a function's parameters: after `let`, `rec`, the name and
    /// the type parameters.
    fn parameters_open(&self, end: usize) -> Option<usize> {
        let mut at = (self.cursor..end).find(|&at| self.is_keyword(at, Keyword::Let))? + 1;
        if self.is_keyword(at, Keyword::Rec) {
            at += 1;
        }
        at += 1;
        if self.is(at, Symbol::Less) {
            at = self.matching(at) + 1;
        }
        (at < end && self.is(at, Symbol::LeftParen)).then_some(at)
    }

    /// A parameter list: on one line unless a comment breaks it, then one
    /// parameter per line.
    pub(super) fn parameters(&mut self, open: usize, out: &mut Vec<Doc>) {
        let close = self.matching(open);
        let mut group = Vec::new();
        self.emit(open, &mut group);
        if close > open + 1 {
            let commas = self.top_commas(open + 1, close);
            let inner = self.indented(|builder, docs| {
                builder.line(Doc::Soft, docs);
                for comma in commas {
                    builder.to(comma + 1, docs);
                    builder.line(Doc::Line, docs);
                }
                builder.to(close, docs);
            });
            group.push(inner);
            self.line(Doc::Soft, &mut group);
        }
        self.to(close, &mut group);
        self.emit(close, &mut group);
        out.push(Doc::group(group, Fit::Never));
    }

    /// The commas between `start` and `end` outside any bracket, other than
    /// the ones left out.
    fn top_commas(&self, start: usize, end: usize) -> Vec<usize> {
        let mut commas = Vec::new();
        let mut at = start;
        while at < end {
            match self.symbol(at) {
                Some(Symbol::LeftParen | Symbol::LeftBracket | Symbol::LeftBrace) => {
                    at = self.matching(at);
                }
                Some(Symbol::Less) if self.roles.role[at] != super::roles::Role::Binary => {
                    at = self.matching(at);
                }
                Some(Symbol::Comma) if !self.roles.skip[at] => commas.push(at),
                _ => {}
            }
            at += 1;
        }
        commas
    }

    fn type_declaration(&mut self, ty: &TypeDeclaration, end: usize, out: &mut Vec<Doc>) {
        match &ty.definition {
            TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                if let Some(open) = self.find(Symbol::LeftBrace, end) {
                    self.to(open, out);
                    self.fields(fields, open, out);
                }
            }
            TypeDefinition::Union(variants) => {
                let Some(first) = self.find(Symbol::Pipe, end) else {
                    return;
                };
                self.to(first, out);
                let spans: Vec<Span> = variants.iter().map(|variant| variant.span).collect();
                let list = self.indented(|builder, docs| {
                    builder.line(Doc::Hard, docs);
                    let ends = builder.ends(&spans, end);
                    let pieces = ends
                        .into_iter()
                        .map(|end| builder.piece(end, |_, _| {}))
                        .collect();
                    docs.extend(Builder::join(pieces, Blanks::None));
                });
                out.push(list);
            }
            // `nominal T` and an alias's type stay on the declaration's line.
            TypeDefinition::Nominal(_) | TypeDefinition::Alias(_) => {}
        }
    }

    /// A record type's fields, one per line, each ending in `;`.
    fn fields(&mut self, fields: &[FieldDeclaration], open: usize, out: &mut Vec<Doc>) {
        let close = self.matching(open);
        self.emit(open, out);
        let spans: Vec<Span> = fields.iter().map(|field| field.span).collect();
        self.body(
            &spans,
            close,
            Blanks::Members,
            out,
            |builder, _, end, docs| {
                builder.attributes(end, docs);
                builder.to(end, docs);
                if !builder.is(end - 1, Symbol::Semicolon) {
                    docs.push(Doc::Text(";".to_owned()));
                }
            },
        );
    }

    /// The items between a `{` already printed and its `}` at `close`, one
    /// per line, then the `}`.
    fn body(
        &mut self,
        spans: &[Span],
        close: usize,
        blanks: Blanks,
        out: &mut Vec<Doc>,
        item: impl Fn(&mut Self, usize, usize, &mut Vec<Doc>),
    ) {
        if spans.is_empty()
            && !self.has_comment_in(Span {
                start: self.tokens[self.cursor.saturating_sub(1)].span.end,
                end: self.tokens[close].span.start,
            })
        {
            self.to(close, out);
            self.emit(close, out);
            return;
        }
        let inner = self.indented(|builder, docs| {
            builder.line(Doc::Hard, docs);
            let ends = builder.ends(spans, close);
            let pieces = ends
                .into_iter()
                .enumerate()
                .map(|(index, end)| {
                    builder.piece(end, |builder, docs| item(builder, index, end, docs))
                })
                .collect();
            docs.extend(Builder::join(pieces, blanks));
            builder.end_comments(close, docs);
        });
        out.push(inner);
        self.line(Doc::Hard, out);
        self.emit(close, out);
    }

    fn members(&mut self, members: &[Member], blanks: Blanks, out: &mut Vec<Doc>) {
        let Some(open) = self.find(Symbol::LeftBrace, self.tokens.len()) else {
            return;
        };
        self.to(open, out);
        let close = self.matching(open);
        self.emit(open, out);
        let spans: Vec<Span> = members.iter().map(Member::span).collect();
        self.body(&spans, close, blanks, out, |builder, index, end, docs| {
            builder.attributes(end, docs);
            match &members[index] {
                Member::Function(function) => builder.function(function, Some(end), docs),
                Member::Other(_) => builder.to(end, docs),
                Member::Section(section) => builder.section(section, end, docs),
            }
        });
    }

    /// A `when Trait` section: `when Eq;` on one line, or its members
    /// laid out as an `impl` body's (01 §05.04).
    fn section(&mut self, section: &ImplDeclaration, end: usize, out: &mut Vec<Doc>) {
        let braced = self.find(Symbol::LeftBrace, end).is_some();
        if !braced {
            self.to(end, out);
            return;
        }
        let mut members: Vec<Member> = section
            .methods
            .iter()
            .map(Member::Function)
            .chain(
                section
                    .associated_types
                    .iter()
                    .map(|binding| Member::Other(binding.span)),
            )
            .collect();
        members.sort_by_key(|member| member.span().start);
        self.members(&members, Blanks::Members, out);
        self.to(end, out);
    }

    /// An import on one line, its names sorted.
    fn import(&mut self, import: &ImportDeclaration, end: usize, out: &mut Vec<Doc>) {
        let Some(open) = self.find(Symbol::LeftParen, end) else {
            return;
        };
        let close = self.matching(open);
        let inside = Span {
            start: self.tokens[open].span.end,
            end: self.tokens[close].span.start,
        };
        if import.items.is_empty() || self.has_comment_in(inside) {
            return;
        }
        self.to(open + 1, out);
        let mut items: Vec<(&str, String)> = import
            .items
            .iter()
            .map(|item| {
                let (start, end) = self.range(item.span);
                (item.name.as_str(), self.flat(start, end))
            })
            .collect();
        items.sort_by(|a, b| a.0.cmp(b.0));
        let names: Vec<String> = items.into_iter().map(|(_, text)| text).collect();
        out.push(Doc::Text(names.join(", ")));
        self.cursor = close;
        self.last = Last::Comment;
    }

    /// The tokens from `start` to `end` on one line, without comments.
    fn flat(&self, start: usize, end: usize) -> String {
        let mut text = String::new();
        let mut previous = None;
        for at in start..end {
            if self.roles.skip[at] {
                continue;
            }
            if let Some(previous) = previous {
                if self.space(previous, at) {
                    text.push(' ');
                }
            }
            text.push_str(self.token_text(at));
            previous = Some(at);
        }
        text
    }
}

fn is_section(declaration: &Declaration) -> bool {
    matches!(&declaration.kind, DeclarationKind::Impl(declaration) if declaration.section)
}
