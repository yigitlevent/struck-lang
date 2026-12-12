//! Changes the tree as the type checker decided (02 §06.01.06): a `mut`
//! mark becomes a `&mut` borrow, a place given to a `&T` parameter is
//! borrowed, a value wanted through a reference is read with `*`, and a
//! `move` mark is dropped. The stages after the type checker see only the
//! forms they saw before modes.

use crate::ast::{
    BinaryOperator, Block, DeclarationKind, Expression, ExpressionKind, FieldPattern, Function,
    Parameter, ParameterMode, Pattern, PatternKind, RecordInitializer, ReferenceKind, Statement,
    UnaryOperator, VariantArguments, VariantPayload,
};
use crate::resolver::{
    ModuleId, NodeKey, ReferenceTarget, ResolvedProject, ResolvedReference, SymbolKey, SymbolKind,
};

use super::{Elaboration, Type, TypeCheckOutput, TypedExpression};
use crate::source::SourceRange;
use std::collections::HashMap;

/// Applies `types.elaborations` to `project`, and records the types of the
/// nodes it adds.
pub fn elaborate(project: &mut ResolvedProject, types: &mut TypeCheckOutput) {
    super::let_views::decide(project, types);
    // A read parameter typed `&T` is in every module with a body.
    let modules: std::collections::BTreeSet<ModuleId> = types
        .elaborations
        .keys()
        .chain(types.local_types.keys())
        .chain(types.written_variants.keys())
        .chain(types.positional_patterns.keys())
        .map(|key| key.module)
        .collect();
    // The last record of a node wins, as in the stages that read them.
    let known: HashMap<NodeKey, (Type, SourceRange)> = types
        .expressions
        .iter()
        .map(|expression| {
            (
                expression.node,
                (expression.ty.clone(), expression.range.clone()),
            )
        })
        .collect();
    // The qualifiers of short pipeline stages (06 §15.08
    // "Pipeline-directed names") took fresh nodes in the checker.
    let mut taken: HashMap<ModuleId, u32> = HashMap::new();
    for (key, name) in &types.pipeline_names {
        let last = name
            .call
            .map_or(name.qualifier.0, |call| call.0.max(name.qualifier.0));
        let next = taken.entry(key.module).or_default();
        *next = (*next).max(last + 1);
    }
    let mut qualifiers = Vec::new();
    let mut written = Vec::new();
    for module in &mut project.modules {
        if !modules.contains(&module.id) {
            continue;
        }
        let mut walker = Walker {
            module: module.id,
            next: module
                .ast
                .node_count
                .max(taken.get(&module.id).copied().unwrap_or(0)),
            known: &known,
            added: HashMap::new(),
            qualifiers: Vec::new(),
            written: Vec::new(),
            types,
        };
        for declaration in &mut module.ast.declarations {
            match &mut declaration.kind {
                DeclarationKind::Function(function) => walker.function(function),
                DeclarationKind::Binding(binding) => walker.expression(&mut binding.value),
                DeclarationKind::Impl(declaration) => {
                    for method in &mut declaration.methods {
                        walker.function(method);
                    }
                }
                DeclarationKind::Trait(declaration) => {
                    for method in &mut declaration.methods {
                        walker.function(method);
                    }
                }
                DeclarationKind::Type(_)
                | DeclarationKind::Import(_)
                | DeclarationKind::Extern(_) => {}
            }
        }
        module.ast.node_count = walker.next;
        qualifiers.append(&mut walker.qualifiers);
        written.append(&mut walker.written);
    }
    project.reference_index.extend(qualifiers);
    project.references.extend(written);
    project
        .references
        .extend(types.pattern_references.values().cloned());
}

struct Walker<'t> {
    module: ModuleId,
    /// The next fresh node id of the module.
    next: u32,
    /// The checked type and range of each node.
    known: &'t HashMap<NodeKey, (Type, SourceRange)>,
    /// The range of each node the walk added.
    added: HashMap<NodeKey, SourceRange>,
    /// The type each short stage's qualifier names.
    qualifiers: Vec<(NodeKey, ReferenceTarget)>,
    /// The variant each `.Name` names, at the name, for the tools.
    written: Vec<ResolvedReference>,
    types: &'t mut TypeCheckOutput,
}

impl Walker<'_> {
    fn key(&self, node: crate::ast::NodeId) -> NodeKey {
        NodeKey {
            module: self.module,
            node,
        }
    }

    fn function(&mut self, function: &mut Function) {
        self.parameters(&mut function.parameters);
        if let Some(body) = &mut function.body {
            self.block(body);
        }
    }

    /// A read parameter the checker typed `&T` is written `&T` (02
    /// §06.01.06 "Modes"), as the stages after the checker read it.
    fn parameters(&mut self, parameters: &mut [Parameter]) {
        for parameter in parameters {
            let Some(written) = &mut parameter.ty else {
                continue;
            };
            if parameter.mode != ParameterMode::Read || !written.references.is_empty() {
                continue;
            }
            let key = self.key(parameter.id);
            if let Some(Type::Reference { mutable: false, .. }) = self.types.local_types.get(&key) {
                written.references.push(ReferenceKind::Shared);
            }
        }
    }

    fn block(&mut self, block: &mut Block) {
        for statement in &mut block.statements {
            self.statement(statement);
        }
        if let Some(tail) = &mut block.tail {
            self.expression(tail);
        }
    }

    fn statement(&mut self, statement: &mut Statement) {
        match statement {
            Statement::Binding(binding) => {
                self.expression(&mut binding.value);
                if self.types.elaborations.get(&self.key(binding.id))
                    == Some(&Elaboration::ViewBinding)
                {
                    binding.mode = crate::ast::BindingMode::SharedBorrow;
                }
            }
            Statement::Destructure { pattern, value, .. } => {
                self.pattern(pattern);
                self.expression(value);
            }
            Statement::Function(function) => self.function(function),
            Statement::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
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
            Statement::ForEach {
                iterable,
                body,
                mutable,
                ..
            } => {
                // `let mut` on a loop that writes its elements is said by the
                // `&mut` it becomes (02 §06.01.06 "`for` bindings and
                // patterns").
                if matches!(
                    self.types.elaborations.get(&self.key(iterable.id)),
                    Some(
                        Elaboration::Borrow { mutable: true }
                            | Elaboration::Reborrow { mutable: true, .. }
                    )
                ) {
                    *mutable = false;
                }
                self.expression(iterable);
                self.block(body);
            }
            Statement::ForC(statement) => {
                self.expression(&mut statement.binding.value);
                self.expression(&mut statement.condition);
                self.expression(&mut statement.update_target);
                self.expression(&mut statement.update_value);
                self.block(&mut statement.body);
            }
            Statement::While {
                condition, body, ..
            } => {
                self.expression(condition);
                self.block(body);
            }
        }
    }

    fn pattern(&mut self, pattern: &mut Pattern) {
        match &mut pattern.kind {
            PatternKind::Tuple(elements) | PatternKind::Or(elements) => {
                for element in elements {
                    self.pattern(element);
                }
            }
            PatternKind::Variant {
                payload: payload @ VariantPayload::Positional(_),
                ..
            } => {
                // `Some(n)` is `Some { value: n }` (01 §05.03 "Cheap
                // variants").
                let Some(field) = self
                    .types
                    .positional_patterns
                    .get(&self.key(pattern.id))
                    .cloned()
                else {
                    return;
                };
                let VariantPayload::Positional(mut elements) =
                    std::mem::replace(payload, VariantPayload::None)
                else {
                    return;
                };
                let element = elements.remove(0);
                let id = crate::ast::NodeId(self.next);
                self.next += 1;
                *payload = VariantPayload::Record(vec![FieldPattern {
                    id,
                    name: field,
                    span: element.span,
                    pattern: Some(element),
                }]);
                self.pattern(pattern);
            }
            PatternKind::Record(fields)
            | PatternKind::Variant {
                payload: VariantPayload::Record(fields),
                ..
            } => {
                for field in fields {
                    if let Some(pattern) = &mut field.pattern {
                        self.pattern(pattern);
                    } else if self.types.elaborations.get(&self.key(field.id))
                        == Some(&Elaboration::ViewBinding)
                    {
                        field.pattern = Some(Pattern {
                            id: field.id,
                            kind: PatternKind::Reference {
                                mutable: false,
                                name: field.name.clone(),
                            },
                            span: field.span,
                        });
                    }
                }
            }
            PatternKind::Move(inner) | PatternKind::Copy(inner) => self.pattern(inner),
            PatternKind::Reference { name, .. } => {
                if self.types.elaborations.get(&self.key(pattern.id))
                    == Some(&Elaboration::BindAsIs)
                {
                    pattern.kind = PatternKind::Binding {
                        name: std::mem::take(name),
                    };
                }
            }
            PatternKind::Binding { name } => {
                if self.types.elaborations.get(&self.key(pattern.id))
                    == Some(&Elaboration::ViewBinding)
                {
                    pattern.kind = PatternKind::Reference {
                        mutable: false,
                        name: std::mem::take(name),
                    };
                }
            }
            PatternKind::Variant { .. } | PatternKind::Literal(_) | PatternKind::Ignore => {}
        }
    }

    fn expression(&mut self, expression: &mut Expression) {
        if let ExpressionKind::Binary {
            operator: BinaryOperator::Pipeline,
            right,
            ..
        } = &mut expression.kind
        {
            self.qualify_stage(right);
        }
        self.write_variant(expression);
        self.children(expression);
        let key = self.key(expression.id);
        if let Some(call) = self.types.nominal_calls.get(&key).copied() {
            self.nominal_call(expression, call);
        }
        let marked = matches!(
            expression.kind,
            ExpressionKind::Unary {
                operator: UnaryOperator::Mut | UnaryOperator::Move,
                ..
            }
        );
        match self.types.elaborations.get(&key).copied() {
            Some(Elaboration::Borrow { mutable }) => {
                if let ExpressionKind::Unary { operator, .. } = &mut expression.kind {
                    if marked {
                        *operator = if mutable {
                            UnaryOperator::BorrowMutable
                        } else {
                            UnaryOperator::BorrowShared
                        };
                        return;
                    }
                }
                let ty =
                    self.types
                        .lent_types
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| Type::Reference {
                            mutable,
                            target: Box::new(self.type_of(key)),
                        });
                self.wrap(
                    expression,
                    if mutable {
                        UnaryOperator::BorrowMutable
                    } else {
                        UnaryOperator::BorrowShared
                    },
                    ty,
                );
            }
            Some(Elaboration::BorrowThrough { mutable }) => {
                let value = match self.type_of(key) {
                    Type::Named(_, arguments) if !arguments.is_empty() => arguments[0].clone(),
                    other => other,
                };
                self.wrap(expression, UnaryOperator::Dereference, value.clone());
                self.wrap(
                    expression,
                    if mutable {
                        UnaryOperator::BorrowMutable
                    } else {
                        UnaryOperator::BorrowShared
                    },
                    Type::Reference {
                        mutable,
                        target: Box::new(value),
                    },
                );
            }
            Some(Elaboration::Reborrow { mutable, through }) => {
                let reference = self.type_of(key);
                let mut target = match &reference {
                    Type::Reference { target, .. } => (**target).clone(),
                    other => other.clone(),
                };
                if marked {
                    self.unmark(expression);
                }
                if through {
                    self.wrap(expression, UnaryOperator::Dereference, target.clone());
                    target = match target {
                        Type::Named(_, arguments) if !arguments.is_empty() => arguments[0].clone(),
                        other => other,
                    };
                }
                let operator = if mutable {
                    UnaryOperator::BorrowMutable
                } else {
                    UnaryOperator::BorrowShared
                };
                self.wrap(expression, UnaryOperator::Dereference, target.clone());
                self.wrap(
                    expression,
                    operator,
                    Type::Reference {
                        mutable,
                        target: Box::new(target),
                    },
                );
            }
            Some(Elaboration::Read) => {
                let ty = match self.type_of(key) {
                    Type::Reference { target, .. } => *target,
                    Type::Named(name, mut arguments)
                        if super::read_through(&name).is_some() && !arguments.is_empty() =>
                    {
                        arguments.swap_remove(0)
                    }
                    other => other,
                };
                self.wrap(expression, UnaryOperator::Dereference, ty);
            }
            Some(Elaboration::ReadThrough(depth)) => {
                let mut ty = self.type_of(key);
                for _ in 0..depth {
                    ty = match ty {
                        Type::Reference { target, .. } => *target,
                        Type::Named(name, mut arguments)
                            if super::read_through(&name).is_some() && !arguments.is_empty() =>
                        {
                            arguments.swap_remove(0)
                        }
                        other => other,
                    };
                    self.wrap(expression, UnaryOperator::Dereference, ty.clone());
                }
            }
            _ if marked => self.unmark(expression),
            _ => {}
        }
    }

    /// A short stage written as the call the checker found: `v |> sum`
    /// becomes `v |> Vec.sum()` (06 §15.08 "Pipeline-directed names").
    fn qualify_stage(&mut self, stage: &mut Expression) {
        let callee_id = match &stage.kind {
            ExpressionKind::Call { callee, .. } => callee.id,
            _ => stage.id,
        };
        let Some(entry) = self.types.pipeline_names.get(&self.key(callee_id)).cloned() else {
            return;
        };
        let qualify = |callee: &mut Expression| {
            let ExpressionKind::Name(name) = &mut callee.kind else {
                return;
            };
            let name = std::mem::take(name);
            callee.kind = ExpressionKind::Field {
                value: Box::new(Expression {
                    id: entry.qualifier,
                    kind: ExpressionKind::Name(entry.owner.name.clone()),
                    span: callee.span,
                }),
                name,
            };
        };
        match (&mut stage.kind, entry.call) {
            (ExpressionKind::Call { callee, .. }, _) => qualify(callee),
            (_, Some(call)) => {
                let span = stage.span;
                let mut callee = std::mem::replace(
                    stage,
                    Expression {
                        id: call,
                        kind: ExpressionKind::Placeholder,
                        span,
                    },
                );
                qualify(&mut callee);
                stage.kind = ExpressionKind::Call {
                    callee: Box::new(callee),
                    arguments: Vec::new(),
                };
            }
            (_, None) => return,
        }
        self.qualifiers.push((
            self.key(entry.qualifier),
            ReferenceTarget::Global(entry.owner),
        ));
    }

    /// A cheap variant written as the qualified form (01 §05.03 "Cheap
    /// variants"): `.None` becomes `Option.None`, and `.Some(n)` or
    /// `Option.Some(n)` becomes `Option.Some { value: n }`.
    fn write_variant(&mut self, expression: &mut Expression) {
        let key = self.key(expression.id);
        let Some(written) = self.types.written_variants.get(&key).cloned() else {
            return;
        };
        let Some((owner, name)) = written.variant.split_member() else {
            return;
        };
        let (owner, name) = (owner.to_owned(), name.to_owned());
        if matches!(expression.kind, ExpressionKind::Variant { .. }) {
            if let Some((_, range)) = self.known.get(&key) {
                let start = expression.span.start + 1;
                self.written.push(ResolvedReference {
                    name: written.variant.name.clone(),
                    range: SourceRange {
                        path: range.path.clone(),
                        start_byte: start,
                        end_byte: start + name.len() as u32,
                    },
                    node: key,
                    target: ReferenceTarget::Global(written.variant.clone()),
                });
            }
        }
        let owner_key = SymbolKey {
            module: written.variant.module.clone(),
            name: owner.clone(),
            kind: SymbolKind::Type,
        };
        let kind = std::mem::replace(&mut expression.kind, ExpressionKind::Placeholder);
        let positional = |mut values: Vec<Expression>, field: Option<String>| {
            let value = values.remove(0);
            vec![RecordInitializer::Field {
                name: field.unwrap_or_default(),
                name_span: crate::source::Span { start: 0, end: 0 },
                value,
            }]
        };
        let fields = match kind {
            ExpressionKind::Variant {
                payload: VariantArguments::None,
                ..
            } => {
                let id = crate::ast::NodeId(self.next);
                self.next += 1;
                expression.kind = ExpressionKind::Field {
                    value: Box::new(Expression {
                        id,
                        kind: ExpressionKind::Name(owner),
                        span: expression.span,
                    }),
                    name,
                };
                self.qualifiers
                    .push((self.key(id), ReferenceTarget::Global(owner_key)));
                return;
            }
            ExpressionKind::Variant {
                payload: VariantArguments::Record(fields),
                ..
            } => fields,
            ExpressionKind::Variant {
                payload: VariantArguments::Positional(values),
                ..
            }
            | ExpressionKind::Call {
                arguments: values, ..
            } => positional(values, written.field),
            other => {
                expression.kind = other;
                return;
            }
        };
        expression.kind = ExpressionKind::Record {
            type_path: Some(vec![owner, name]),
            fields,
        };
        self.qualifiers
            .push((key, ReferenceTarget::Global(written.variant)));
    }

    /// The checked type of `key`.
    fn type_of(&self, key: NodeKey) -> Type {
        self.known
            .get(&key)
            .map_or(Type::Error, |(ty, _)| ty.clone())
    }

    /// A call a nominal type answers (01 §05.07), as the record of one
    /// field the stages after the checker see: `X.from(t)` becomes
    /// `{ base: t }`, `T.from(x)` becomes `x.base`, and `B.view(x)`
    /// becomes `&x.base`. The call's node keeps its type.
    fn nominal_call(&mut self, expression: &mut Expression, call: super::NominalCall) {
        let ExpressionKind::Call { arguments, .. } = &mut expression.kind else {
            return;
        };
        let Some(argument) = arguments.pop() else {
            return;
        };
        let field = |value: Expression| ExpressionKind::Field {
            value: Box::new(value),
            name: super::NOMINAL_FIELD.to_owned(),
        };
        match call {
            super::NominalCall::Wrap => {
                expression.kind = ExpressionKind::Record {
                    type_path: None,
                    fields: vec![RecordInitializer::Field {
                        name: super::NOMINAL_FIELD.to_owned(),
                        name_span: crate::source::Span { start: 0, end: 0 },
                        value: argument,
                    }],
                };
            }
            super::NominalCall::Unwrap => expression.kind = field(argument),
            super::NominalCall::View => {
                let key = self.key(expression.id);
                let base = match self.type_of(key) {
                    Type::Reference { target, .. } => *target,
                    other => other,
                };
                let id = crate::ast::NodeId(self.next);
                self.next += 1;
                let inner = Expression {
                    id,
                    kind: field(argument),
                    span: expression.span,
                };
                let new = self.key(id);
                self.types.elaborated.insert(new);
                if let Some((_, range)) = self.known.get(&key) {
                    self.added.insert(new, range.clone());
                    self.types.expressions.push(TypedExpression {
                        node: new,
                        range: range.clone(),
                        ty: base,
                    });
                }
                expression.kind = ExpressionKind::Unary {
                    operator: UnaryOperator::BorrowShared,
                    operand: Box::new(inner),
                };
            }
        }
    }

    /// Replaces `expression` with `operator expression`, of type `ty`. A
    /// coercion recorded for `expression` applies to the new node.
    fn wrap(&mut self, expression: &mut Expression, operator: UnaryOperator, ty: Type) {
        let id = crate::ast::NodeId(self.next);
        self.next += 1;
        let span = expression.span;
        let inner = std::mem::replace(
            expression,
            Expression {
                id,
                kind: ExpressionKind::Placeholder,
                span,
            },
        );
        let old = self.key(inner.id);
        expression.kind = ExpressionKind::Unary {
            operator,
            operand: Box::new(inner),
        };
        let new = self.key(id);
        self.types.elaborated.insert(new);
        let range = self
            .known
            .get(&old)
            .map(|(_, range)| range.clone())
            .or_else(|| self.added.get(&old).cloned());
        if let Some(range) = range {
            self.added.insert(new, range.clone());
            self.types.expressions.push(TypedExpression {
                node: new,
                range,
                ty,
            });
        }
        self.move_coercions(old, new);
    }

    /// Replaces a mark with its operand. A coercion recorded for the mark
    /// applies to the operand.
    fn unmark(&mut self, expression: &mut Expression) {
        let ExpressionKind::Unary { operand, .. } = &mut expression.kind else {
            return;
        };
        let operand = std::mem::replace(
            operand.as_mut(),
            Expression {
                id: expression.id,
                kind: ExpressionKind::Placeholder,
                span: expression.span,
            },
        );
        let old = self.key(expression.id);
        let new = self.key(operand.id);
        *expression = operand;
        self.move_coercions(old, new);
    }

    fn move_coercions(&mut self, from: NodeKey, to: NodeKey) {
        if self.types.view_coercions.remove(&from) {
            self.types.view_coercions.insert(to);
        }
        for coercion in &mut self.types.dynamic_coercions {
            if coercion.node == from {
                coercion.node = to;
            }
        }
    }

    fn children(&mut self, expression: &mut Expression) {
        match &mut expression.kind {
            ExpressionKind::Name(_) | ExpressionKind::Literal(_) | ExpressionKind::Placeholder => {}
            ExpressionKind::Call { callee, arguments } => {
                self.expression(callee);
                for argument in arguments {
                    self.expression(argument);
                }
            }
            ExpressionKind::Unary { operand, .. } => self.expression(operand),
            ExpressionKind::Field { value, .. } | ExpressionKind::Turbofish { value, .. } => {
                self.expression(value);
            }
            ExpressionKind::Index { value, index } => {
                self.expression(value);
                self.expression(index);
            }
            ExpressionKind::Range { start, end } => {
                self.expression(start);
                self.expression(end);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => {
                self.expression(condition);
                self.expression(then_value);
                self.expression(else_value);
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
                    self.pattern(&mut arm.pattern);
                    if let Some(guard) = &mut arm.guard {
                        self.expression(guard);
                    }
                    self.block(&mut arm.block);
                }
            }
            ExpressionKind::Is { value, pattern } => {
                self.expression(value);
                self.pattern(pattern);
            }
            ExpressionKind::Variant { payload, .. } => match payload {
                VariantArguments::None => {}
                VariantArguments::Positional(values) => {
                    for value in values {
                        self.expression(value);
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
            ExpressionKind::Lambda {
                parameters, body, ..
            } => {
                self.parameters(parameters);
                self.block(body);
            }
        }
    }
}
