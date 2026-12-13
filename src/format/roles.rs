//! What the syntax tree says about each token: whether an operator is
//! binary, whether a `:` joins a path, and which tokens the formatter leaves
//! out (06 §15.15).

use crate::ast::*;
use crate::lexer::{Symbol, Token, TokenKind};
use crate::source::Span;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Role {
    #[default]
    Plain,
    /// The operator of a binary expression: spaced on both sides.
    Binary,
    /// The `?` or `:` of a conditional: spaced on both sides.
    Ternary,
    /// The second `<` or `>` of a shift, or the `<=` or `>=` of a shift
    /// assignment: written against the token before it.
    Joined,
    /// A unary `+`, written against its operand.
    UnaryPlus,
    /// A `:` in a module path, `utils:vec` or `physics2d:Body`.
    PathColon,
}

pub(super) struct Roles {
    pub(super) role: Vec<Role>,
    pub(super) skip: Vec<bool>,
}

pub(super) fn roles(tokens: &[Token], module: &Module) -> Roles {
    let mut walk = Walk {
        tokens,
        role: vec![Role::Plain; tokens.len()],
        skip: vec![false; tokens.len()],
    };
    for declaration in &module.declarations {
        walk.declaration(declaration);
    }
    // A trailing comma before a closing bracket.
    for at in 0..tokens.len().saturating_sub(1) {
        if walk.is(at, Symbol::Comma)
            && [
                Symbol::RightParen,
                Symbol::RightBracket,
                Symbol::RightBrace,
                Symbol::Greater,
            ]
            .iter()
            .any(|&close| walk.is(at + 1, close))
        {
            walk.skip[at] = true;
        }
    }
    Roles {
        role: walk.role,
        skip: walk.skip,
    }
}

struct Walk<'a> {
    tokens: &'a [Token],
    role: Vec<Role>,
    skip: Vec<bool>,
}

impl Walk<'_> {
    fn is(&self, at: usize, symbol: Symbol) -> bool {
        self.tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Symbol(symbol))
    }

    /// The first token that starts at or after `position`.
    fn first(&self, position: u32) -> usize {
        self.tokens
            .partition_point(|token| token.span.start < position)
    }

    fn mark(&mut self, at: usize, role: Role) {
        if let Some(slot) = self.role.get_mut(at) {
            *slot = role;
        }
    }

    /// Leaves out the `;` right after a `}` that ends at `end`.
    fn skip_semicolon_after(&mut self, end: u32) {
        let at = self.first(end);
        if at > 0 && self.is(at - 1, Symbol::RightBrace) && self.is(at, Symbol::Semicolon) {
            self.skip[at] = true;
        }
    }

    /// Marks the two tokens of a `<<=` or `>>=` after the target that ends
    /// at `end` (06 §15.11).
    fn shift_assignment(&mut self, end: u32) {
        let at = self.first(end);
        if (self.is(at, Symbol::Less) && self.is(at + 1, Symbol::LessEqual))
            || (self.is(at, Symbol::Greater) && self.is(at + 1, Symbol::GreaterEqual))
        {
            self.mark(at, Role::Binary);
            self.mark(at + 1, Role::Joined);
        }
    }

    fn colons_in(&mut self, span: Span) {
        let (start, end) = (self.first(span.start), self.first(span.end));
        for at in start..end {
            if self.is(at, Symbol::Colon) {
                self.mark(at, Role::PathColon);
            }
        }
    }

    fn declaration(&mut self, declaration: &Declaration) {
        match &declaration.kind {
            DeclarationKind::Type(ty) => {
                self.type_parameters(&ty.type_parameters);
                match &ty.definition {
                    TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                        self.fields(fields)
                    }
                    TypeDefinition::Nominal(base) | TypeDefinition::Alias(base) => self.ty(base),
                    TypeDefinition::Union(variants) => {
                        for variant in variants {
                            if let Some(fields) = &variant.fields {
                                self.fields(fields);
                                // A variant's record is on one line: no `;`
                                // after its last field.
                                let close = self.first(variant.span.end).saturating_sub(1);
                                if self.is(close, Symbol::RightBrace)
                                    && close > 0
                                    && self.is(close - 1, Symbol::Semicolon)
                                {
                                    self.skip[close - 1] = true;
                                }
                            }
                        }
                    }
                }
                self.skip_semicolon_after(declaration_close(self, declaration.span));
            }
            DeclarationKind::Function(function) => self.function(function),
            DeclarationKind::Binding(binding) => self.binding(binding),
            DeclarationKind::Impl(declaration_impl) => {
                self.type_parameters(&declaration_impl.type_parameters);
                if let Some(trait_ref) = &declaration_impl.trait_ref {
                    self.ty(trait_ref);
                }
                self.ty(&declaration_impl.target);
                for binding in &declaration_impl.associated_types {
                    self.ty(&binding.ty);
                }
                for method in &declaration_impl.methods {
                    self.function(method);
                }
                self.skip_semicolon_after(declaration_close(self, declaration.span));
            }
            DeclarationKind::Trait(declaration_trait) => {
                self.type_parameters(&declaration_trait.type_parameters);
                for associated in &declaration_trait.associated_types {
                    for bound in &associated.bounds {
                        self.ty(bound);
                    }
                }
                for method in &declaration_trait.methods {
                    self.function(method);
                }
                self.skip_semicolon_after(declaration_close(self, declaration.span));
            }
            DeclarationKind::Import(import) => {
                let start = self.first(import.span.start);
                let end = self.first(import.span.end);
                for at in start..end {
                    if self.is(at, Symbol::LeftParen) {
                        break;
                    }
                    if self.is(at, Symbol::Colon) {
                        self.mark(at, Role::PathColon);
                    }
                }
            }
            DeclarationKind::Extern(declaration_extern) => {
                for item in &declaration_extern.items {
                    match item {
                        ExternItem::Function(function) => {
                            for parameter in &function.parameters {
                                if let Some(ty) = &parameter.ty {
                                    self.ty(ty);
                                }
                            }
                            self.ty(&function.result);
                        }
                        ExternItem::Data(data) => self.ty(&data.ty),
                    }
                }
                self.skip_semicolon_after(declaration_close(self, declaration.span));
            }
        }
    }

    fn fields(&mut self, fields: &[FieldDeclaration]) {
        for field in fields {
            self.ty(&field.ty);
        }
    }

    fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            for bound in &parameter.bounds {
                self.ty(bound);
            }
            if let Some(default) = &parameter.default {
                self.ty(default);
            }
        }
    }

    fn ty(&mut self, ty: &TypeExpression) {
        self.colons_in(ty.path_span);
        for argument in &ty.arguments {
            self.ty(argument);
        }
        for associated in &ty.associated {
            self.ty(&associated.ty);
        }
        if let Some(callable) = &ty.callable {
            for parameter in &callable.parameters {
                self.ty(parameter);
            }
            self.ty(&callable.result);
        }
    }

    fn function(&mut self, function: &Function) {
        self.type_parameters(&function.type_parameters);
        for parameter in &function.parameters {
            if let Some(ty) = &parameter.ty {
                self.ty(ty);
            }
        }
        if let Some(result) = &function.result {
            self.ty(result);
        }
        for predicate in &function.where_clause {
            self.ty(&predicate.ty);
            for bound in &predicate.bounds {
                self.ty(bound);
            }
        }
        if let Some(body) = &function.body {
            self.block(body);
            self.skip_semicolon_after(body.span.end);
        }
    }

    fn binding(&mut self, binding: &Binding) {
        if let Some(annotation) = &binding.annotation {
            self.ty(annotation);
        }
        self.expression(&binding.value);
    }

    fn block(&mut self, block: &Block) {
        for statement in &block.statements {
            self.statement(statement);
        }
        if let Some(tail) = &block.tail {
            self.expression(tail);
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Binding(binding) => self.binding(binding),
            Statement::Function(function) => self.function(function),
            Statement::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
                self.shift_assignment(target.span.end);
                self.expression(target);
                self.expression(value);
            }
            Statement::Expression { expression, .. } => self.expression(expression),
            Statement::Unsafe { block, .. } => self.block(block),
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                self.expression(condition);
                self.block(then_block);
                if let Some(else_block) = else_block {
                    self.block(else_block);
                }
            }
            Statement::ForEach { iterable, body, .. } => {
                self.expression(iterable);
                self.block(body);
            }
            Statement::ForC(statement) => {
                self.binding(&statement.binding);
                self.expression(&statement.condition);
                self.shift_assignment(statement.update_target.span.end);
                self.expression(&statement.update_target);
                self.expression(&statement.update_value);
                self.block(&statement.body);
            }
            Statement::Destructure { value, .. } => self.expression(value),
            Statement::While {
                condition, body, ..
            } => {
                self.expression(condition);
                self.block(body);
            }
        }
    }

    fn expression(&mut self, expression: &Expression) {
        match &expression.kind {
            ExpressionKind::Literal(_) | ExpressionKind::Name(_) | ExpressionKind::Placeholder => {}
            ExpressionKind::Unary { operator, operand } => {
                if *operator == UnaryOperator::Positive {
                    let at = self.first(operand.span.start);
                    if at > 0 {
                        self.mark(at - 1, Role::UnaryPlus);
                    }
                }
                self.expression(operand);
            }
            ExpressionKind::Binary {
                left,
                operator,
                right,
            } => {
                let at = self.first(left.span.end);
                self.mark(at, Role::Binary);
                if matches!(
                    operator,
                    BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight
                ) {
                    self.mark(at + 1, Role::Joined);
                }
                self.expression(left);
                self.expression(right);
            }
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => {
                let question = self.first(condition.span.end);
                self.mark(question, Role::Ternary);
                let colon = self.first(then_value.span.end);
                self.mark(colon, Role::Ternary);
                self.expression(condition);
                self.expression(then_value);
                self.expression(else_value);
            }
            ExpressionKind::Call { callee, arguments } => {
                self.expression(callee);
                for argument in arguments {
                    self.expression(argument);
                }
            }
            ExpressionKind::Field { value, .. } => self.expression(value),
            ExpressionKind::Index { value, index } => {
                self.expression(value);
                self.expression(index);
            }
            ExpressionKind::Range { start, end } => {
                self.expression(start);
                self.expression(end);
            }
            ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    self.expression(element);
                }
            }
            ExpressionKind::Record { fields, .. } => {
                for field in fields {
                    match field {
                        RecordInitializer::Field { value, .. }
                        | RecordInitializer::Update(value) => self.expression(value),
                    }
                }
            }
            ExpressionKind::Lambda {
                parameters, body, ..
            } => {
                for parameter in parameters {
                    if let Some(ty) = &parameter.ty {
                        self.ty(ty);
                    }
                }
                match body.expression_body() {
                    Some(value) => self.expression(value),
                    None => self.block(body),
                }
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition);
                self.block(then_block);
                self.block(else_block);
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.expression(scrutinee);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.expression(guard);
                    }
                    self.block(&arm.block);
                    // A let-else's `;` ends its statement (06 §15.10).
                    if !arm.from_let_else {
                        self.skip_semicolon_after(arm.block.span.end);
                    }
                }
            }
            ExpressionKind::Turbofish { value, arguments } => {
                self.expression(value);
                for argument in arguments {
                    self.ty(argument);
                }
            }
            ExpressionKind::Variant { payload, .. } => match payload {
                VariantArguments::None => {}
                VariantArguments::Positional(arguments) => {
                    for argument in arguments {
                        self.expression(argument);
                    }
                }
                VariantArguments::Record(fields) => {
                    for field in fields {
                        match field {
                            RecordInitializer::Field { value, .. }
                            | RecordInitializer::Update(value) => self.expression(value),
                        }
                    }
                }
            },
            ExpressionKind::Is { value, .. } => self.expression(value),
        }
    }
}

/// Where the `}` that closes a declaration ends: before its `;`.
fn declaration_close(walk: &Walk, span: Span) -> u32 {
    let end = walk.first(span.end);
    if end > 0 && walk.is(end - 1, Symbol::Semicolon) {
        walk.tokens[end - 1].span.start
    } else {
        span.end
    }
}
