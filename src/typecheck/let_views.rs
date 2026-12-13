//! Decides whether a `let` from an owned place views the place or moves out
//! of it (02 §06.01.04 "A `let` from a place"). The binding views the place
//! when doing so changes nothing a program can observe: every use of the
//! binding only reads it through a borrow, the place's root is only read
//! through a borrow after the `let`, and nothing in the value's type has a
//! `drop`. A viewed binding becomes `let ref`, and its uses lose the borrow
//! the type checker added for them.

use crate::ast::{
    Block, DeclarationKind, Expression, ExpressionKind, Function, RecordInitializer, Statement,
    UnaryOperator, VariantArguments,
};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedProject, SymbolKey};
use crate::source::{SourceRange, Span};

use super::{Elaboration, Type, TypeCheckOutput, TypedExpression};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Turns each `let` in `types.owned_lets` that can view its place into a
/// view: records `ViewBinding` for it, drops the borrows of its uses, and
/// gives the binding and its uses the type `&T`.
///
/// A `let name = move place;` in `types.stated_moves` is decided the same
/// way and never becomes a view: its W0004 is reported when the `let`
/// would move without `move` (02 §06.01.04 "A `let` from a place", rule 5).
pub(super) fn decide(project: &ResolvedProject, types: &mut TypeCheckOutput) {
    if types.owned_lets.is_empty() && types.stated_moves.is_empty() {
        return;
    }
    let destructors = crate::resolver::destructor_map(project);
    let stated = std::mem::take(&mut types.stated_moves);
    let candidates: BTreeMap<NodeKey, NodeKey> = types
        .owned_lets
        .iter()
        .chain(stated.iter().map(|(binding, (root, _))| (binding, root)))
        .filter(|(binding, _)| {
            types
                .local_types
                .get(binding)
                .is_some_and(|ty| !has_destructor(ty, &destructors))
        })
        .map(|(binding, root)| (*binding, *root))
        .collect();
    // A stated move whose value has a `drop` would move without `move`.
    for (binding, (_, diagnostic)) in &stated {
        if !candidates.contains_key(binding) {
            types.diagnostics.push(diagnostic.clone());
        }
    }
    let with_drop: Vec<NodeKey> = types
        .owned_lets
        .keys()
        .filter(|binding| !candidates.contains_key(binding))
        .copied()
        .collect();
    for binding in &with_drop {
        explain_move(
            types,
            binding,
            "its value holds a type with a `drop`".to_owned(),
        );
    }
    if candidates.is_empty() {
        return;
    }
    let roots: BTreeSet<NodeKey> = candidates.values().copied().collect();
    let modules: BTreeSet<ModuleId> = candidates.keys().map(|key| key.module).collect();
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
    let mut uses = Uses::default();
    for module in &project.modules {
        if !modules.contains(&module.id) {
            continue;
        }
        let mut walker = UseWalker {
            module: module.id,
            project,
            types,
            known: &known,
            candidates: &candidates,
            roots: &roots,
            in_lambda: false,
            loop_start: None,
            via: None,
            uses: &mut uses,
        };
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) => walker.function(function),
                DeclarationKind::Impl(declaration) => {
                    for method in &declaration.methods {
                        walker.function(method);
                    }
                }
                DeclarationKind::Trait(declaration) => {
                    for method in &declaration.methods {
                        walker.function(method);
                    }
                }
                DeclarationKind::Binding(_)
                | DeclarationKind::Type(_)
                | DeclarationKind::Import(_)
                | DeclarationKind::Extern(_) => {}
            }
        }
    }
    // The `let`s are decided together: another candidate `let`'s value
    // takes the root only when that `let` moves, so start from every `let`
    // a view and move one at a time until no choice changes.
    let mut moving: BTreeSet<NodeKey> = candidates
        .keys()
        .filter(|binding| stated.contains_key(binding) || !uses.lets.contains_key(binding))
        .copied()
        .collect();
    let mut decided: BTreeMap<NodeKey, bool> = BTreeMap::new();
    let mut reasons: BTreeMap<NodeKey, Moved> = BTreeMap::new();
    loop {
        let mut changed = false;
        for (binding, root) in &candidates {
            let Some(span) = uses.lets.get(binding) else {
                continue;
            };
            let last_use = uses.last_uses.get(binding).copied().unwrap_or(span.end);
            // After the binding's last use its loan has ended, unless a loop
            // the `let` is outside of runs the use again.
            let disturbs = |mention: &RootMention| {
                mention.root == *root
                    && !mention.read
                    && mention.via.is_none_or(|other| moving.contains(&other))
                    && mention.start >= span.end
                    && (mention.start < last_use
                        || mention.loop_start.is_some_and(|start| start > span.start))
            };
            let reason = if uses.spoiled.contains(binding) {
                Some(Moved::Taken)
            } else if uses.captured_roots.contains(root) {
                Some(Moved::Captured)
            } else if uses.root_mentions.iter().any(disturbs) {
                Some(Moved::RootUsed)
            } else {
                None
            };
            let moves = reason.is_some();
            if let Some(reason) = reason {
                reasons.insert(*binding, reason);
            }
            decided.insert(*binding, moves);
            if moves && moving.insert(*binding) {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for (binding, reason) in &reasons {
        if stated.contains_key(binding) {
            continue;
        }
        let Some(choice) = types.let_choices.get(binding) else {
            continue;
        };
        // The place as written starts with its root: `book` in `book.title`.
        let root = choice.place.split('.').next().unwrap_or("the place");
        let because = match reason {
            Moved::Taken => format!("a use of `{}` needs its own value", choice.name),
            Moved::Captured => format!("a closure uses `{root}`"),
            Moved::RootUsed => format!("`{root}` is used while `{}` is", choice.name),
        };
        explain_move(types, binding, because);
    }
    for (binding, moves) in decided {
        if let Some((_, diagnostic)) = stated.get(&binding) {
            if moves {
                types.diagnostics.push(diagnostic.clone());
            }
            continue;
        }
        if moves || moving.contains(&binding) {
            continue;
        }
        let binding = &binding;
        let Some(target) = types.local_types.get(binding).cloned() else {
            continue;
        };
        let view = Type::Reference {
            mutable: false,
            target: Box::new(target),
        };
        types
            .elaborations
            .insert(*binding, Elaboration::ViewBinding);
        types.local_types.insert(*binding, view.clone());
        for (node, borrowed) in uses.binding_uses.get(binding).into_iter().flatten() {
            if *borrowed {
                types.elaborations.remove(node);
            }
            if let Some((_, range)) = known.get(node) {
                types.expressions.push(TypedExpression {
                    node: *node,
                    range: range.clone(),
                    ty: view.clone(),
                });
            }
        }
    }
}

/// Why a `let` from an owned place moves it (02 §06.01.04 "A `let` from a
/// place" rules 1 and 2).
#[derive(Clone, Copy)]
enum Moved {
    /// A use of the binding needs ownership.
    Taken,
    /// A closure uses the place's root.
    Captured,
    /// The root is used other than by a read while the binding is.
    RootUsed,
}

/// Records why the `let` at `binding` moves, for the errors that follow
/// from it (rule 6).
fn explain_move(types: &mut TypeCheckOutput, binding: &NodeKey, because: String) {
    if let Some(choice) = types.let_choices.get_mut(binding) {
        choice.moves_because = Some(because);
    }
}

/// Whether a type in `ty` has a `drop`.
fn has_destructor(ty: &Type, destructors: &BTreeMap<SymbolKey, SourceRange>) -> bool {
    match ty {
        Type::Named(key, arguments) => {
            destructors.contains_key(key)
                || arguments
                    .iter()
                    .any(|argument| has_destructor(argument, destructors))
        }
        Type::Tuple(elements) => elements
            .iter()
            .any(|element| has_destructor(element, destructors)),
        _ => false,
    }
}

#[derive(Default)]
struct Uses {
    /// The span of each candidate `let`.
    lets: BTreeMap<NodeKey, Span>,
    /// Where the last use of each candidate binding ends.
    last_uses: BTreeMap<NodeKey, u32>,
    /// Each use of a candidate binding, and whether the type checker
    /// borrowed it.
    binding_uses: BTreeMap<NodeKey, Vec<(NodeKey, bool)>>,
    /// The candidates with a use that does more than read through a borrow.
    spoiled: BTreeSet<NodeKey>,
    /// Each mention of a root outside a lambda.
    root_mentions: Vec<RootMention>,
    /// The roots a lambda or nested function mentions.
    captured_roots: BTreeSet<NodeKey>,
}

struct RootMention {
    root: NodeKey,
    start: u32,
    /// Whether the mention only reads through a borrow.
    read: bool,
    /// Where the innermost loop around the mention starts.
    loop_start: Option<u32>,
    /// The candidate `let` whose value the mention is, which takes the
    /// root only if that `let` moves.
    via: Option<NodeKey>,
}

/// How the value of an expression is used.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    /// Moved or copied out.
    Read,
    /// Written or borrowed mutably.
    Write,
    /// Borrowed for reading.
    Shared,
    /// The base of a field that is only read through a borrow, or copied.
    Base,
}

struct UseWalker<'w> {
    module: ModuleId,
    project: &'w ResolvedProject,
    types: &'w TypeCheckOutput,
    known: &'w HashMap<NodeKey, (Type, SourceRange)>,
    candidates: &'w BTreeMap<NodeKey, NodeKey>,
    roots: &'w BTreeSet<NodeKey>,
    in_lambda: bool,
    /// Where the innermost loop around the walk starts.
    loop_start: Option<u32>,
    /// The candidate `let` whose value is being walked.
    via: Option<NodeKey>,
    uses: &'w mut Uses,
}

impl UseWalker<'_> {
    fn key(&self, node: crate::ast::NodeId) -> NodeKey {
        NodeKey {
            module: self.module,
            node,
        }
    }

    fn function(&mut self, function: &Function) {
        if let Some(body) = &function.body {
            self.block(body);
        }
    }

    fn block(&mut self, block: &Block) {
        for statement in &block.statements {
            self.statement(statement);
        }
        if let Some(tail) = &block.tail {
            self.expression(tail, Context::Read);
        }
    }

    fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::Binding(binding) => {
                let key = self.key(binding.id);
                if self.candidates.contains_key(&key) {
                    if self.in_lambda {
                        self.uses.spoiled.insert(key);
                    }
                    self.uses.lets.insert(key, binding.span);
                    let outer = self.via.replace(key);
                    self.expression(&binding.value, Context::Read);
                    self.via = outer;
                } else {
                    self.expression(&binding.value, Context::Read);
                }
            }
            Statement::Destructure { value, .. } => self.expression(value, Context::Read),
            Statement::Function(function) => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                self.function(function);
                self.in_lambda = outer;
            }
            Statement::Return { value, .. } => {
                if let Some(value) = value {
                    self.expression(value, Context::Read);
                }
            }
            Statement::Assignment { target, value, .. }
            | Statement::CompoundAssignment { target, value, .. } => {
                self.expression(target, Context::Write);
                self.expression(value, Context::Read);
            }
            Statement::Expression { expression, .. } => {
                self.expression(expression, Context::Read);
            }
            Statement::Unsafe { block, .. } => self.block(block),
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                self.expression(condition, Context::Read);
                self.block(then_block);
                if let Some(else_block) = else_block {
                    self.block(else_block);
                }
            }
            Statement::ForEach { iterable, body, .. } => {
                self.expression(iterable, Context::Read);
                let outer = self.loop_start.replace(body.span.start);
                self.block(body);
                self.loop_start = outer;
            }
            Statement::ForC(statement) => {
                self.expression(&statement.binding.value, Context::Read);
                let outer = self.loop_start.replace(statement.condition.span.start);
                self.expression(&statement.condition, Context::Read);
                self.expression(&statement.update_target, Context::Write);
                self.expression(&statement.update_value, Context::Read);
                self.block(&statement.body);
                self.loop_start = outer;
            }
            Statement::While {
                condition, body, ..
            } => {
                let outer = self.loop_start.replace(condition.span.start);
                self.expression(condition, Context::Read);
                self.block(body);
                self.loop_start = outer;
            }
        }
    }

    fn expression(&mut self, expression: &Expression, context: Context) {
        let key = self.key(expression.id);
        let elaboration = self.types.elaborations.get(&key).copied();
        let context = match elaboration {
            Some(
                Elaboration::Borrow { mutable: false }
                | Elaboration::BorrowThrough { mutable: false }
                | Elaboration::Reborrow { mutable: false, .. }
                | Elaboration::Read
                | Elaboration::ReadThrough(_),
            ) => Context::Shared,
            Some(
                Elaboration::Borrow { mutable: true }
                | Elaboration::BorrowThrough { mutable: true }
                | Elaboration::Reborrow { mutable: true, .. },
            ) => Context::Write,
            _ => context,
        };
        match &expression.kind {
            ExpressionKind::Name(_) => self.name(key, expression, context, elaboration),
            ExpressionKind::Literal(_) | ExpressionKind::Placeholder => {}
            ExpressionKind::Call { callee, arguments } => {
                // A method's receiver counts as read: its mode belongs to
                // the receiver's type.
                match &callee.kind {
                    ExpressionKind::Field { value, .. } => self.expression(value, Context::Read),
                    _ => self.expression(callee, Context::Read),
                }
                for argument in arguments {
                    self.expression(argument, Context::Read);
                }
            }
            ExpressionKind::Unary { operator, operand } => {
                let inner = match operator {
                    UnaryOperator::BorrowShared => Context::Shared,
                    UnaryOperator::BorrowMutable | UnaryOperator::Mut => Context::Write,
                    _ => Context::Read,
                };
                self.expression(operand, inner);
            }
            ExpressionKind::Field { value, .. } => {
                let base = match context {
                    Context::Write => Context::Write,
                    Context::Shared | Context::Base => Context::Base,
                    Context::Read if self.copies(key) => Context::Base,
                    Context::Read => Context::Read,
                };
                self.expression(value, base);
            }
            ExpressionKind::Index { value, index } => {
                let base = match context {
                    Context::Write => Context::Write,
                    Context::Shared | Context::Base => Context::Shared,
                    Context::Read if self.copies(key) => Context::Shared,
                    Context::Read => Context::Read,
                };
                self.expression(value, base);
                self.expression(index, Context::Read);
            }
            ExpressionKind::Turbofish { value, .. } => self.expression(value, Context::Read),
            ExpressionKind::Range { start, end } => {
                self.expression(start, Context::Read);
                self.expression(end, Context::Read);
            }
            ExpressionKind::Binary { left, right, .. } => {
                self.expression(left, Context::Read);
                self.expression(right, Context::Read);
            }
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => {
                self.expression(condition, Context::Read);
                self.expression(then_value, Context::Read);
                self.expression(else_value, Context::Read);
            }
            ExpressionKind::Tuple(elements) | ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    self.expression(element, Context::Read);
                }
            }
            ExpressionKind::Record { fields, .. } => {
                for field in fields {
                    match field {
                        RecordInitializer::Field { value, .. }
                        | RecordInitializer::Update(value) => {
                            self.expression(value, Context::Read);
                        }
                    }
                }
            }
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition, Context::Read);
                self.block(then_block);
                self.block(else_block);
            }
            ExpressionKind::Match { scrutinee, arms } => {
                self.expression(scrutinee, Context::Read);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.expression(guard, Context::Read);
                    }
                    self.block(&arm.block);
                }
            }
            ExpressionKind::Is { value, .. } => self.expression(value, Context::Read),
            ExpressionKind::Variant { payload, .. } => match payload {
                VariantArguments::None => {}
                VariantArguments::Positional(values) => {
                    for value in values {
                        self.expression(value, Context::Read);
                    }
                }
                VariantArguments::Record(fields) => {
                    for field in fields {
                        match field {
                            RecordInitializer::Field { value, .. }
                            | RecordInitializer::Update(value) => {
                                self.expression(value, Context::Read);
                            }
                        }
                    }
                }
            },
            ExpressionKind::Lambda { body, .. } => {
                let outer = std::mem::replace(&mut self.in_lambda, true);
                self.block(body);
                self.in_lambda = outer;
            }
        }
    }

    /// Records a mention of a candidate binding or of a root.
    fn name(
        &mut self,
        key: NodeKey,
        expression: &Expression,
        context: Context,
        elaboration: Option<Elaboration>,
    ) {
        let Some(ReferenceTarget::Local { node, .. }) = self.project.reference_index.get(&key)
        else {
            return;
        };
        if self.candidates.contains_key(node) {
            let borrowed = elaboration == Some(Elaboration::Borrow { mutable: false });
            if !self.in_lambda && (borrowed || context == Context::Base) {
                self.uses
                    .binding_uses
                    .entry(*node)
                    .or_default()
                    .push((key, borrowed));
                let last = self.uses.last_uses.entry(*node).or_default();
                *last = (*last).max(expression.span.end);
            } else {
                self.uses.spoiled.insert(*node);
            }
        }
        if self.roots.contains(node) {
            if self.in_lambda {
                self.uses.captured_roots.insert(*node);
            } else {
                self.uses.root_mentions.push(RootMention {
                    root: *node,
                    start: expression.span.start,
                    read: matches!(context, Context::Shared | Context::Base),
                    loop_start: self.loop_start,
                    via: self.via,
                });
            }
        }
    }

    /// Whether reading the value of `key` copies it.
    fn copies(&self, key: NodeKey) -> bool {
        self.known
            .get(&key)
            .is_some_and(|(ty, _)| super::closures::is_copy_type(ty, &self.types.copy_types))
    }
}
