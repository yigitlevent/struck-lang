//! The text of a syntax tree, which the `parse` stage prints and the tests
//! compare with `compiler/`'s (04 §11.01.01): a line for each node, indented
//! two spaces for each level, `<Kind> <start> <end>` and then the node's
//! other fields in a fixed order, each as `name=value`. A list is the node's
//! child lines in order, and an optional or ambiguous child follows a line
//! that names it (`Else`, `Guard`, `Bounds`).

use crate::ast::*;
use crate::effect::EffectSet;
use crate::source::Span;
use std::fmt::Write;

/// The tree of `module`, a line for each node.
pub(crate) fn tree_text(module: &Module) -> String {
    let mut tree = Tree {
        text: String::new(),
    };
    tree.line(0, format!("Module {}", module.node_count));
    for declaration in &module.declarations {
        tree.declaration(1, declaration);
    }
    tree.text
}

struct Tree {
    text: String,
}

/// `value` in quotes: a `\` or `"` after a `\`, and a control character as
/// `\u` with its decimal code and a `;`.
pub(crate) fn quoted(value: &str) -> String {
    let mut text = "\"".to_owned();
    for c in value.chars() {
        let code = u32::from(c);
        if c == '\\' || c == '"' {
            text.push('\\');
            text.push(c);
        } else if code < 32 || code == 127 {
            write!(text, "\\u{code};").unwrap();
        } else {
            text.push(c);
        }
    }
    text.push('"');
    text
}

fn at(span: Span) -> String {
    format!("{} {}", span.start, span.end)
}

fn range(span: Option<Span>) -> String {
    span.map_or("-".to_owned(), |span| {
        format!("{}-{}", span.start, span.end)
    })
}

fn effects(set: EffectSet) -> String {
    let names = set.names().join(",");
    if names.is_empty() {
        "-".to_owned()
    } else {
        names
    }
}

fn optional(value: Option<&str>) -> String {
    value.map_or("-".to_owned(), quoted)
}

fn literal(literal: &Literal) -> String {
    match literal {
        Literal::Integer(text) => format!("integer {}", quoted(text)),
        Literal::Float(text) => format!("float {}", quoted(text)),
        Literal::String(text) => format!("string {}", quoted(text)),
        Literal::Character(text) => format!("character {}", quoted(text)),
        Literal::Boolean(value) => format!("boolean {value}"),
        Literal::Unit => "unit".to_owned(),
    }
}

fn unary(operator: UnaryOperator) -> &'static str {
    match operator {
        UnaryOperator::Not => "Not",
        UnaryOperator::Positive => "Positive",
        UnaryOperator::Negative => "Negative",
        UnaryOperator::BorrowShared => "BorrowShared",
        UnaryOperator::BorrowMutable => "BorrowMutable",
        UnaryOperator::Dereference => "Dereference",
        UnaryOperator::Try => "Try",
        UnaryOperator::Mut => "Mut",
        UnaryOperator::Move => "Move",
    }
}

fn binary(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Pipeline => "Pipeline",
        BinaryOperator::Or => "Or",
        BinaryOperator::And => "And",
        BinaryOperator::Equal => "Equal",
        BinaryOperator::NotEqual => "NotEqual",
        BinaryOperator::Less => "Less",
        BinaryOperator::LessEqual => "LessEqual",
        BinaryOperator::Greater => "Greater",
        BinaryOperator::GreaterEqual => "GreaterEqual",
        BinaryOperator::Add => "Add",
        BinaryOperator::Subtract => "Subtract",
        BinaryOperator::Multiply => "Multiply",
        BinaryOperator::Divide => "Divide",
        BinaryOperator::Remainder => "Remainder",
        BinaryOperator::BitAnd => "BitAnd",
        BinaryOperator::BitOr => "BitOr",
        BinaryOperator::BitXor => "BitXor",
        BinaryOperator::ShiftLeft => "ShiftLeft",
        BinaryOperator::ShiftRight => "ShiftRight",
    }
}

fn mode(mode: ParameterMode) -> &'static str {
    match mode {
        ParameterMode::Read => "Read",
        ParameterMode::Mut => "Mut",
        ParameterMode::Move => "Move",
    }
}

fn direction(direction: ExternDirection) -> &'static str {
    match direction {
        ExternDirection::Import => "Import",
        ExternDirection::Export => "Export",
    }
}

impl Tree {
    fn line(&mut self, depth: usize, text: String) {
        for _ in 0..depth {
            self.text.push_str("  ");
        }
        self.text.push_str(&text);
        self.text.push('\n');
    }

    fn declaration(&mut self, depth: usize, declaration: &Declaration) {
        self.line(
            depth,
            format!(
                "Declaration {} exported={}",
                at(declaration.span),
                declaration.exported
            ),
        );
        for attribute in &declaration.attributes {
            self.attribute(depth + 1, attribute);
        }
        let depth = depth + 1;
        match &declaration.kind {
            DeclarationKind::Type(declaration) => self.type_declaration(depth, declaration),
            DeclarationKind::Function(function) => self.function(depth, function),
            DeclarationKind::Binding(binding) => self.binding(depth, binding),
            DeclarationKind::Impl(declaration) => self.impl_declaration(depth, declaration),
            DeclarationKind::Trait(declaration) => self.trait_declaration(depth, declaration),
            DeclarationKind::Import(declaration) => {
                self.line(
                    depth,
                    format!(
                        "Import {} module={}",
                        at(declaration.span),
                        quoted(&declaration.module.join(":"))
                    ),
                );
                for item in &declaration.items {
                    self.line(
                        depth + 1,
                        format!(
                            "ImportItem {} name={} alias={}",
                            at(item.span),
                            quoted(&item.name),
                            optional(item.alias.as_deref())
                        ),
                    );
                }
            }
            DeclarationKind::Extern(declaration) => self.extern_declaration(depth, declaration),
        }
    }

    fn attribute(&mut self, depth: usize, attribute: &Attribute) {
        self.line(
            depth,
            format!(
                "Attribute {} name={}",
                at(attribute.span),
                quoted(&attribute.name)
            ),
        );
        for (index, argument) in attribute.arguments.iter().enumerate() {
            let place = attribute
                .argument_spans
                .get(index)
                .map_or("- -".to_owned(), |span| at(*span));
            let text = match argument {
                AttributeArgument::Identifier(name) => format!("identifier {}", quoted(name)),
                AttributeArgument::Literal(value) => literal(value),
            };
            self.line(depth + 1, format!("Argument {place} {text}"));
        }
    }

    fn type_declaration(&mut self, depth: usize, declaration: &TypeDeclaration) {
        let table = match &declaration.table {
            Some(options) => format!(
                "table handles={} sortedSpan={}",
                options.handles,
                range(options.sorted_span)
            ),
            None => "table=-".to_owned(),
        };
        self.line(
            depth,
            format!(
                "Type {} name={} {table}",
                at(declaration.span),
                quoted(&declaration.name)
            ),
        );
        self.type_parameters(depth + 1, &declaration.type_parameters);
        if let Some(options) = &declaration.table {
            for column in &options.sorted {
                self.line(
                    depth + 1,
                    format!(
                        "SortColumn {} name={}",
                        at(column.span),
                        quoted(&column.name)
                    ),
                );
            }
        }
        let depth = depth + 1;
        match &declaration.definition {
            TypeDefinition::Record(fields) => {
                self.line(depth, "Record".to_owned());
                for field in fields {
                    self.field(depth + 1, field);
                }
            }
            TypeDefinition::Schema(fields) => {
                self.line(depth, "Schema".to_owned());
                for field in fields {
                    self.field(depth + 1, field);
                }
            }
            TypeDefinition::Union(variants) => {
                self.line(depth, "Union".to_owned());
                for variant in variants {
                    self.variant(depth + 1, variant);
                }
            }
            TypeDefinition::Nominal(ty) => {
                self.line(depth, "Nominal".to_owned());
                self.type_expression(depth + 1, ty);
            }
            TypeDefinition::Alias(ty) => {
                self.line(depth, "Alias".to_owned());
                self.type_expression(depth + 1, ty);
            }
        }
    }

    fn field(&mut self, depth: usize, field: &FieldDeclaration) {
        self.line(
            depth,
            format!(
                "Field {} name={} pub={} flatten={}",
                at(field.span),
                quoted(&field.name),
                field.is_pub,
                field.flatten
            ),
        );
        self.type_expression(depth + 1, &field.ty);
    }

    fn variant(&mut self, depth: usize, variant: &VariantDeclaration) {
        let form = match variant.form {
            VariantForm::Named => "Named",
            VariantForm::AnonymousRecord => "AnonymousRecord",
            VariantForm::Literal => "Literal",
        };
        let constant = variant.constant.as_ref().map_or("-".to_owned(), literal);
        self.line(
            depth,
            format!(
                "Variant {} name={} form={form} fields={} constant={constant}",
                at(variant.span),
                quoted(&variant.name),
                if variant.fields.is_some() {
                    "some"
                } else {
                    "none"
                }
            ),
        );
        for field in variant.fields.iter().flatten() {
            self.field(depth + 1, field);
        }
    }

    fn type_parameters(&mut self, depth: usize, parameters: &[TypeParameter]) {
        for parameter in parameters {
            self.line(
                depth,
                format!(
                    "TypeParameter {} id={} name={}",
                    at(parameter.span),
                    parameter.id.0,
                    quoted(&parameter.name)
                ),
            );
            self.bounds(depth + 1, &parameter.bounds);
            if let Some(default) = &parameter.default {
                self.line(depth + 1, "Default".to_owned());
                self.type_expression(depth + 2, default);
            }
        }
    }

    fn bounds(&mut self, depth: usize, bounds: &[TypeExpression]) {
        if bounds.is_empty() {
            return;
        }
        self.line(depth, "Bounds".to_owned());
        for bound in bounds {
            self.type_expression(depth + 1, bound);
        }
    }

    fn type_expression(&mut self, depth: usize, ty: &TypeExpression) {
        let references: Vec<&str> = ty
            .references
            .iter()
            .map(|reference| match reference {
                ReferenceKind::Shared => "&",
                ReferenceKind::Mutable => "&mut",
            })
            .collect();
        self.line(
            depth,
            format!(
                "TypeExpression {} id={} path={} package={} references={} dynamic={} tuple={} effects={} send={} sync={} constant={} pathSpan={}",
                at(ty.span),
                ty.id.0,
                quoted(&ty.path.join(".")),
                optional(ty.package.as_deref()),
                if references.is_empty() { "-".to_owned() } else { references.join(",") },
                ty.dynamic,
                ty.tuple,
                effects(ty.effects),
                ty.capabilities.send,
                ty.capabilities.sync,
                ty.constant.map_or("-".to_owned(), |value| value.to_string()),
                range(Some(ty.path_span)),
            ),
        );
        for argument in &ty.arguments {
            self.type_expression(depth + 1, argument);
        }
        for argument in &ty.associated {
            self.line(
                depth + 1,
                format!(
                    "Associated {} name={}",
                    at(argument.span),
                    quoted(&argument.name)
                ),
            );
            self.type_expression(depth + 2, &argument.ty);
        }
        if let Some(callable) = &ty.callable {
            self.line(
                depth + 1,
                format!(
                    "Callable effects={} stated={}",
                    effects(callable.effects),
                    callable.effects_stated
                ),
            );
            for (parameter, written) in callable.parameters.iter().zip(&callable.modes) {
                self.line(
                    depth + 2,
                    format!("CallableParameter mode={}", mode(*written)),
                );
                self.type_expression(depth + 3, parameter);
            }
            self.line(depth + 2, "CallableResult".to_owned());
            self.type_expression(depth + 3, &callable.result);
        }
    }

    fn function(&mut self, depth: usize, function: &Function) {
        let effects_text = match &function.effects {
            Some(declared) => format!("{}@{}", effects(declared.set), range(Some(declared.span))),
            None => "-".to_owned(),
        };
        let test = match &function.test {
            Some((name, span)) => format!("{}@{}", quoted(name), range(Some(*span))),
            None => "-".to_owned(),
        };
        self.line(
            depth,
            format!(
                "Function {} id={} name={} recursive={} attributeStart={} effects={effects_text} test={test}",
                at(function.span),
                function.id.0,
                quoted(&function.name),
                function.recursive,
                function.attribute_start
            ),
        );
        self.type_parameters(depth + 1, &function.type_parameters);
        for parameter in &function.parameters {
            self.parameter(depth + 1, parameter);
        }
        if let Some(result) = &function.result {
            self.line(depth + 1, "Result".to_owned());
            self.type_expression(depth + 2, result);
        }
        for predicate in &function.where_clause {
            self.line(depth + 1, format!("Where {}", at(predicate.span)));
            self.type_expression(depth + 2, &predicate.ty);
            self.bounds(depth + 2, &predicate.bounds);
        }
        if let Some(body) = &function.body {
            self.line(depth + 1, "Body".to_owned());
            self.block(depth + 2, body);
        }
    }

    fn parameter(&mut self, depth: usize, parameter: &Parameter) {
        self.line(
            depth,
            format!(
                "Parameter {} id={} name={} mode={} mutable={}",
                at(parameter.span),
                parameter.id.0,
                quoted(&parameter.name),
                mode(parameter.mode),
                parameter.mutable
            ),
        );
        if let Some(ty) = &parameter.ty {
            self.type_expression(depth + 1, ty);
        }
    }

    fn binding(&mut self, depth: usize, binding: &Binding) {
        let binding_mode = match binding.mode {
            BindingMode::Value => "Value",
            BindingMode::SharedBorrow => "SharedBorrow",
            BindingMode::MutableBorrow => "MutableBorrow",
        };
        self.line(
            depth,
            format!(
                "Binding {} id={} mutable={} mode={binding_mode} name={}",
                at(binding.span),
                binding.id.0,
                binding.mutable,
                quoted(&binding.name)
            ),
        );
        if let Some(annotation) = &binding.annotation {
            self.line(depth + 1, "Annotation".to_owned());
            self.type_expression(depth + 2, annotation);
        }
        self.expression(depth + 1, &binding.value);
    }

    fn impl_declaration(&mut self, depth: usize, declaration: &ImplDeclaration) {
        self.line(
            depth,
            format!(
                "Impl {} unsafe={} section={} onlySections={}",
                at(declaration.span),
                declaration.is_unsafe,
                declaration.section,
                declaration.only_sections
            ),
        );
        self.type_parameters(depth + 1, &declaration.type_parameters);
        if let Some(trait_ref) = &declaration.trait_ref {
            self.line(depth + 1, "Trait".to_owned());
            self.type_expression(depth + 2, trait_ref);
        }
        self.line(depth + 1, "Target".to_owned());
        self.type_expression(depth + 2, &declaration.target);
        for binding in &declaration.associated_types {
            self.line(
                depth + 1,
                format!(
                    "AssociatedBinding {} id={} name={}",
                    at(binding.span),
                    binding.id.0,
                    quoted(&binding.name)
                ),
            );
            self.type_expression(depth + 2, &binding.ty);
        }
        for method in &declaration.methods {
            self.function(depth + 1, method);
        }
    }

    fn trait_declaration(&mut self, depth: usize, declaration: &TraitDeclaration) {
        self.line(
            depth,
            format!(
                "Trait {} id={} name={}",
                at(declaration.span),
                declaration.id.0,
                quoted(&declaration.name)
            ),
        );
        self.type_parameters(depth + 1, &declaration.type_parameters);
        for item in &declaration.associated_types {
            self.line(
                depth + 1,
                format!(
                    "AssociatedType {} id={} name={}",
                    at(item.span),
                    item.id.0,
                    quoted(&item.name)
                ),
            );
            self.bounds(depth + 2, &item.bounds);
        }
        for method in &declaration.methods {
            self.function(depth + 1, method);
        }
    }

    fn extern_declaration(&mut self, depth: usize, declaration: &ExternDeclaration) {
        self.line(
            depth,
            format!(
                "Extern {} abi={}",
                at(declaration.span),
                quoted(&declaration.abi)
            ),
        );
        for item in &declaration.items {
            match item {
                ExternItem::Function(function) => {
                    let effects_text = match &function.effects {
                        Some(declared) => {
                            format!("{}@{}", effects(declared.set), range(Some(declared.span)))
                        }
                        None => "-".to_owned(),
                    };
                    self.line(
                        depth + 1,
                        format!(
                            "ExternFunction {} direction={} name={} linkName={} linkNameSpan={} effects={effects_text}",
                            at(function.span),
                            direction(function.direction),
                            quoted(&function.name),
                            optional(function.link_name.as_deref()),
                            range(function.link_name_span)
                        ),
                    );
                    for parameter in &function.parameters {
                        self.parameter(depth + 2, parameter);
                    }
                    self.line(depth + 2, "Result".to_owned());
                    self.type_expression(depth + 3, &function.result);
                }
                ExternItem::Data(data) => {
                    self.line(
                        depth + 1,
                        format!(
                            "ExternData {} direction={} mutable={} name={} linkName={} linkNameSpan={}",
                            at(data.span),
                            direction(data.direction),
                            data.mutable,
                            quoted(&data.name),
                            optional(data.link_name.as_deref()),
                            range(data.link_name_span)
                        ),
                    );
                    self.type_expression(depth + 2, &data.ty);
                }
            }
        }
    }

    fn block(&mut self, depth: usize, block: &Block) {
        self.line(depth, format!("Block {}", at(block.span)));
        for statement in &block.statements {
            self.statement(depth + 1, statement);
        }
        if let Some(tail) = &block.tail {
            self.line(depth + 1, "Tail".to_owned());
            self.expression(depth + 2, tail);
        }
    }

    fn statement(&mut self, depth: usize, statement: &Statement) {
        match statement {
            Statement::Binding(binding) => self.binding(depth, binding),
            Statement::Function(function) => self.function(depth, function),
            Statement::Return { value, span } => {
                self.line(depth, format!("Return {}", at(*span)));
                if let Some(value) = value {
                    self.expression(depth + 1, value);
                }
            }
            Statement::Assignment {
                target,
                value,
                span,
            } => {
                self.line(depth, format!("Assignment {}", at(*span)));
                self.expression(depth + 1, target);
                self.expression(depth + 1, value);
            }
            Statement::CompoundAssignment {
                op,
                target,
                value,
                span,
            } => {
                self.line(
                    depth,
                    format!("CompoundAssignment {} operator={}", at(*span), binary(*op)),
                );
                self.expression(depth + 1, target);
                self.expression(depth + 1, value);
            }
            Statement::Expression {
                expression,
                discarded,
                span,
            } => {
                self.line(
                    depth,
                    format!("ExpressionStatement {} discarded={discarded}", at(*span)),
                );
                self.expression(depth + 1, expression);
            }
            Statement::Unsafe { block, span } => {
                self.line(depth, format!("Unsafe {}", at(*span)));
                self.block(depth + 1, block);
            }
            Statement::If {
                condition,
                then_block,
                else_block,
                span,
            } => {
                self.line(depth, format!("If {}", at(*span)));
                self.expression(depth + 1, condition);
                self.block(depth + 1, then_block);
                if let Some(else_block) = else_block {
                    self.line(depth + 1, "Else".to_owned());
                    self.block(depth + 2, else_block);
                }
            }
            Statement::ForEach {
                binding_id,
                binding,
                binding_span,
                mutable,
                iterable,
                body,
                parallel,
                span,
            } => {
                self.line(
                    depth,
                    format!(
                        "ForEach {} bindingId={} binding={} bindingSpan={} mutable={mutable} parallel={parallel}",
                        at(*span),
                        binding_id.0,
                        quoted(binding),
                        range(Some(*binding_span))
                    ),
                );
                self.expression(depth + 1, iterable);
                self.block(depth + 1, body);
            }
            Statement::ForC(statement) => {
                let operator = statement.update_operator.map_or("-", binary);
                self.line(
                    depth,
                    format!("ForC {} updateOperator={operator}", at(statement.span)),
                );
                self.binding(depth + 1, &statement.binding);
                self.expression(depth + 1, &statement.condition);
                self.expression(depth + 1, &statement.update_target);
                self.expression(depth + 1, &statement.update_value);
                self.block(depth + 1, &statement.body);
            }
            Statement::Destructure {
                pattern,
                value,
                span,
            } => {
                self.line(depth, format!("Destructure {}", at(*span)));
                self.pattern(depth + 1, pattern);
                self.expression(depth + 1, value);
            }
            Statement::While {
                condition,
                body,
                span,
            } => {
                self.line(depth, format!("While {}", at(*span)));
                self.expression(depth + 1, condition);
                self.block(depth + 1, body);
            }
        }
    }

    fn expression(&mut self, depth: usize, expression: &Expression) {
        let head = |kind: &str, rest: String| {
            format!(
                "{kind} {} id={}{rest}",
                at(expression.span),
                expression.id.0
            )
        };
        match &expression.kind {
            ExpressionKind::Literal(value) => {
                self.line(depth, head("Literal", format!(" {}", literal(value))));
            }
            ExpressionKind::ArrayLiteral(elements) => {
                self.line(depth, head("ArrayLiteral", String::new()));
                for element in elements {
                    self.expression(depth + 1, element);
                }
            }
            ExpressionKind::Name(name) => {
                self.line(depth, head("Name", format!(" name={}", quoted(name))));
            }
            ExpressionKind::Unary { operator, operand } => {
                self.line(
                    depth,
                    head("Unary", format!(" operator={}", unary(*operator))),
                );
                self.expression(depth + 1, operand);
            }
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => {
                self.line(
                    depth,
                    head("Binary", format!(" operator={}", binary(*operator))),
                );
                self.expression(depth + 1, left);
                self.expression(depth + 1, right);
            }
            ExpressionKind::Call { callee, arguments } => {
                self.line(depth, head("Call", String::new()));
                self.expression(depth + 1, callee);
                for argument in arguments {
                    self.expression(depth + 1, argument);
                }
            }
            ExpressionKind::Field { value, name } => {
                self.line(depth, head("Field", format!(" name={}", quoted(name))));
                self.expression(depth + 1, value);
            }
            ExpressionKind::Index { value, index } => {
                self.line(depth, head("Index", String::new()));
                self.expression(depth + 1, value);
                self.expression(depth + 1, index);
            }
            ExpressionKind::Range { start, end } => {
                self.line(depth, head("Range", String::new()));
                self.expression(depth + 1, start);
                self.expression(depth + 1, end);
            }
            ExpressionKind::Tuple(elements) => {
                self.line(depth, head("Tuple", String::new()));
                for element in elements {
                    self.expression(depth + 1, element);
                }
            }
            ExpressionKind::Record { type_path, fields } => {
                let path = type_path
                    .as_ref()
                    .map_or("-".to_owned(), |path| quoted(&path.join(".")));
                self.line(depth, head("Record", format!(" typePath={path}")));
                self.initializers(depth + 1, fields);
            }
            ExpressionKind::Lambda {
                is_move,
                parameters,
                body,
                parameter_spans,
            } => {
                self.line(
                    depth,
                    head(
                        "Lambda",
                        format!(
                            " move={is_move} parameterSpans={}",
                            range(Some(*parameter_spans))
                        ),
                    ),
                );
                for parameter in parameters {
                    self.parameter(depth + 1, parameter);
                }
                self.block(depth + 1, body);
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.line(depth, head("If", String::new()));
                self.expression(depth + 1, condition);
                self.block(depth + 1, then_block);
                self.block(depth + 1, else_block);
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.line(depth, head("Match", String::new()));
                self.expression(depth + 1, scrutinee);
                for arm in arms {
                    self.line(
                        depth + 1,
                        format!("Arm {} fromLetElse={}", at(arm.span), arm.from_let_else),
                    );
                    self.pattern(depth + 2, &arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.line(depth + 2, "Guard".to_owned());
                        self.expression(depth + 3, guard);
                    }
                    self.block(depth + 2, &arm.block);
                }
            }
            ExpressionKind::Placeholder => {
                self.line(depth, head("Placeholder", String::new()));
            }
            ExpressionKind::Turbofish { value, arguments } => {
                self.line(depth, head("Turbofish", String::new()));
                self.expression(depth + 1, value);
                for argument in arguments {
                    self.type_expression(depth + 1, argument);
                }
            }
            ExpressionKind::Variant { name, payload } => {
                let form = match payload {
                    VariantArguments::None => "none",
                    VariantArguments::Positional(_) => "positional",
                    VariantArguments::Record(_) => "record",
                };
                self.line(
                    depth,
                    head("Variant", format!(" name={} payload={form}", quoted(name))),
                );
                match payload {
                    VariantArguments::None => {}
                    VariantArguments::Positional(arguments) => {
                        for argument in arguments {
                            self.expression(depth + 1, argument);
                        }
                    }
                    VariantArguments::Record(fields) => self.initializers(depth + 1, fields),
                }
            }
            ExpressionKind::Is { value, pattern } => {
                self.line(depth, head("Is", String::new()));
                self.expression(depth + 1, value);
                self.pattern(depth + 1, pattern);
            }
        }
    }

    fn initializers(&mut self, depth: usize, fields: &[RecordInitializer]) {
        for field in fields {
            match field {
                RecordInitializer::Field {
                    name,
                    name_span,
                    value,
                } => {
                    self.line(
                        depth,
                        format!(
                            "FieldInitializer name={} nameSpan={}",
                            quoted(name),
                            range(Some(*name_span))
                        ),
                    );
                    self.expression(depth + 1, value);
                }
                RecordInitializer::Update(value) => {
                    self.line(depth, "UpdateInitializer".to_owned());
                    self.expression(depth + 1, value);
                }
            }
        }
    }

    fn pattern(&mut self, depth: usize, pattern: &Pattern) {
        let head = |kind: &str, rest: String| {
            format!("{kind} {} id={}{rest}", at(pattern.span), pattern.id.0)
        };
        match &pattern.kind {
            PatternKind::Variant { path, payload } => {
                let form = match payload {
                    VariantPayload::None => "none".to_owned(),
                    VariantPayload::Binding(name, id, span) => format!(
                        "binding name={} id={} span={}",
                        quoted(name),
                        id.0,
                        range(Some(*span))
                    ),
                    VariantPayload::Record(_) => "record".to_owned(),
                    VariantPayload::Positional(_) => "positional".to_owned(),
                };
                self.line(
                    depth,
                    head(
                        "VariantPattern",
                        format!(" path={} payload={form}", quoted(&path.join("."))),
                    ),
                );
                match payload {
                    VariantPayload::None | VariantPayload::Binding(..) => {}
                    VariantPayload::Record(fields) => self.field_patterns(depth + 1, fields),
                    VariantPayload::Positional(patterns) => {
                        for element in patterns {
                            self.pattern(depth + 1, element);
                        }
                    }
                }
            }
            PatternKind::Binding { name } => {
                self.line(
                    depth,
                    head("BindingPattern", format!(" name={}", quoted(name))),
                );
            }
            PatternKind::Literal(value) => {
                self.line(
                    depth,
                    head("LiteralPattern", format!(" {}", literal(value))),
                );
            }
            PatternKind::Tuple(elements) => {
                self.line(depth, head("TuplePattern", String::new()));
                for element in elements {
                    self.pattern(depth + 1, element);
                }
            }
            PatternKind::Record(fields) => {
                self.line(depth, head("RecordPattern", String::new()));
                self.field_patterns(depth + 1, fields);
            }
            PatternKind::Ignore => {
                self.line(depth, head("IgnorePattern", String::new()));
            }
            PatternKind::Reference { mutable, name } => {
                self.line(
                    depth,
                    head(
                        "ReferencePattern",
                        format!(" mutable={mutable} name={}", quoted(name)),
                    ),
                );
            }
            PatternKind::Move(inner) => {
                self.line(depth, head("MovePattern", String::new()));
                self.pattern(depth + 1, inner);
            }
            PatternKind::Copy(inner) => {
                self.line(depth, head("CopyPattern", String::new()));
                self.pattern(depth + 1, inner);
            }
            PatternKind::Or(patterns) => {
                self.line(depth, head("OrPattern", String::new()));
                for element in patterns {
                    self.pattern(depth + 1, element);
                }
            }
        }
    }

    fn field_patterns(&mut self, depth: usize, fields: &[FieldPattern]) {
        for field in fields {
            self.line(
                depth,
                format!(
                    "FieldPattern {} id={} name={}",
                    at(field.span),
                    field.id.0,
                    quoted(&field.name)
                ),
            );
            if let Some(pattern) = &field.pattern {
                self.pattern(depth + 1, pattern);
            }
        }
    }
}

#[cfg(test)]
mod tests;
