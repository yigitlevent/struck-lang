//! What a method call lends (02 §06.01.08): for each method with a `this`
//! or `mut this` receiver, the fields of `this` its body reads and the
//! fields it writes, with the methods it calls on `this` folded in. A call
//! lends only those fields of its receiver, unless the method uses the
//! whole record.
//!
//! The lists are inferred from the bodies of the package's methods
//! together, until none grows. A method declared in another package (the
//! prelude) has no list: a call to it lends the whole record, so a
//! dependency's body never changes what a caller may do.

use std::collections::{BTreeMap, BTreeSet};

use super::{named_type_key, Context};
use crate::ast::{
    DeclarationKind, Expression, ExpressionKind, Function, ReceiverMode, Statement, UnaryOperator,
    Visitor,
};
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::source::SourceRange;

/// Where a method uses a field: the use in its own body, or in the body of
/// a method it calls on `this`, named by `through` (`Fleet.tally`).
#[derive(Clone, Debug, PartialEq)]
pub struct Reach {
    pub range: SourceRange,
    pub through: Option<String>,
}

/// The fields of `this` a method's body uses, or why a call lends all of
/// the receiver.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldUse {
    /// Fields only read.
    pub reads: BTreeMap<String, Reach>,
    /// Fields written or lent `mut`.
    pub writes: BTreeMap<String, Reach>,
    /// Why a call lends the whole receiver, if it does.
    pub whole: Option<String>,
}

impl FieldUse {
    fn read(&mut self, field: &str, range: SourceRange) {
        if !self.writes.contains_key(field) {
            self.reads.entry(field.to_owned()).or_insert(Reach {
                range,
                through: None,
            });
        }
    }

    fn write(&mut self, field: &str, range: SourceRange) {
        self.reads.remove(field);
        self.writes.entry(field.to_owned()).or_insert(Reach {
            range,
            through: None,
        });
    }

    fn whole(&mut self, reason: String) {
        if self.whole.is_none() {
            self.whole = Some(reason);
        }
    }

    /// Adds what `callee` uses, reached through it. Returns whether `self`
    /// grew.
    fn absorb(&mut self, callee: &FieldUse, name: &str) -> bool {
        let before = self.clone();
        if callee.whole.is_some() {
            self.whole(format!("it calls `{name}`, which uses all of `this`"));
        }
        let through = |reach: &Reach| Reach {
            range: reach.range.clone(),
            through: Some(reach.through.clone().unwrap_or_else(|| name.to_owned())),
        };
        for (field, reach) in &callee.writes {
            self.reads.remove(field);
            self.writes
                .entry(field.clone())
                .or_insert_with(|| through(reach));
        }
        for (field, reach) in &callee.reads {
            if !self.writes.contains_key(field) {
                self.reads
                    .entry(field.clone())
                    .or_insert_with(|| through(reach));
            }
        }
        *self != before
    }
}

/// A method's own uses, and the methods it calls on `this`.
struct Direct {
    uses: FieldUse,
    calls: Vec<SymbolKey>,
}

/// The field lists of every method of the package with a receiver, keyed
/// by the method's member key.
pub(crate) fn method_fields(context: &Context) -> BTreeMap<SymbolKey, FieldUse> {
    let project = context.project;
    let mut direct: BTreeMap<SymbolKey, Direct> = BTreeMap::new();
    for module in &project.modules {
        if module.module_path == [crate::project::PRELUDE_MODULE]
            || context.types.broken.file(&module.source_path)
        {
            continue;
        }
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let Some(ReferenceTarget::Global(target)) = context
                .references
                .get(&module.key(implementation.target.id))
            else {
                continue;
            };
            for method in &implementation.methods {
                let Some(mode) = method.declared_receiver() else {
                    continue;
                };
                if method.body.is_none() {
                    continue;
                }
                let key = target.member(&method.name, SymbolKind::Method);
                direct.insert(key, own_uses(context, module, target, method, mode));
            }
        }
    }
    let mut lists: BTreeMap<SymbolKey, FieldUse> = direct
        .iter()
        .map(|(key, found)| (key.clone(), found.uses.clone()))
        .collect();
    loop {
        let mut grew = false;
        for (key, found) in &direct {
            for callee in &found.calls {
                let name = callee.name.clone();
                let Some(callee_uses) = lists.get(callee).cloned() else {
                    let list = lists.get_mut(key).expect("every method has a list");
                    if list.whole.is_none() {
                        list.whole(format!(
                            "it calls `{name}`, whose body is not in this package"
                        ));
                        grew = true;
                    }
                    continue;
                };
                let list = lists.get_mut(key).expect("every method has a list");
                grew |= list.absorb(&callee_uses, &name);
            }
        }
        if !grew {
            break;
        }
    }
    lists
}

/// What `method`'s own body uses of `this`.
fn own_uses(
    context: &Context,
    module: &ResolvedModule,
    target: &SymbolKey,
    method: &Function,
    mode: ReceiverMode,
) -> Direct {
    let mut walk = Walk {
        context,
        module,
        target,
        this: method.parameters.first().map(|this| module.key(this.id)),
        uses: FieldUse::default(),
        calls: Vec::new(),
        lambdas: 0,
    };
    if mode == ReceiverMode::Consume {
        walk.uses.whole("it takes `move this`".to_owned());
    } else if context
        .method_sources
        .get(&(target.clone(), method.name.clone()))
        .is_some_and(|sources| sources.contains(&0))
    {
        walk.uses.whole("it returns a view of `this`".to_owned());
    } else if !context.record_fields.contains_key(target) {
        walk.uses.whole("its receiver is not a record".to_owned());
    }
    if let Some(body) = &method.body {
        walk.visit_block(body);
    }
    Direct {
        uses: walk.uses,
        calls: walk.calls,
    }
}

/// What an expression is, as a use of `this`.
enum Rooted {
    /// `this` itself.
    This,
    /// A place inside the field `this.f`.
    Field(String),
    /// Anything else.
    Other,
}

struct Walk<'w, 'a> {
    context: &'w Context<'a>,
    module: &'w ResolvedModule,
    target: &'w SymbolKey,
    /// The receiver's declaration.
    this: Option<NodeKey>,
    uses: FieldUse,
    calls: Vec<SymbolKey>,
    lambdas: usize,
}

impl<'w, 'a> Walk<'w, 'a> {
    fn range(&self, expression: &Expression) -> SourceRange {
        self.module.source.range(expression.span)
    }

    fn is_this(&self, expression: &Expression) -> bool {
        matches!(expression.kind, ExpressionKind::Name(_))
            && self.this.is_some_and(|this| {
                matches!(
                    self.context.references.get(&self.module.key(expression.id)),
                    Some(ReferenceTarget::Local { node, .. }) if *node == this
                )
            })
    }

    /// Which use of `this` a place expression is.
    fn rooted(&self, expression: &Expression) -> Rooted {
        let mut step = expression;
        let mut field = None;
        loop {
            match &step.kind {
                ExpressionKind::Field { value, name } => {
                    field = Some(name.clone());
                    step = value;
                }
                ExpressionKind::Index { value, .. } => step = value,
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => step = operand,
                _ => break,
            }
        }
        if !self.is_this(step) {
            return Rooted::Other;
        }
        match field {
            Some(name) => Rooted::Field(name),
            None => Rooted::This,
        }
    }

    /// Records a write of the place `target`; `this` itself written uses
    /// all of it.
    fn wrote(&mut self, target: &Expression, how: &str) {
        match self.rooted(target) {
            Rooted::Field(field) if self.lambdas == 0 => {
                self.uses.write(&field, self.range(target))
            }
            Rooted::Other => {}
            _ => self.uses.whole(format!("it {how} `this`")),
        }
    }

    /// Visits the indexes inside a place, which are read on their own.
    fn place_indexes(&mut self, mut place: &'w Expression) {
        loop {
            match &place.kind {
                ExpressionKind::Field { value, .. } => place = value,
                ExpressionKind::Index { value, index } => {
                    self.visit_expression(index);
                    place = value;
                }
                ExpressionKind::Unary {
                    operator: UnaryOperator::Dereference,
                    operand,
                } => place = operand,
                _ => return,
            }
        }
    }

    /// Whether `name` is a method of the receiver's type, not a field that
    /// holds a function.
    fn is_method(&self, owner: Option<&SymbolKey>, name: &str) -> bool {
        owner.is_some_and(|owner| {
            self.context
                .receiver_modes
                .contains_key(&(owner.clone(), name.to_owned()))
        })
    }

    /// A call `receiver.name(…)`, where the receiver is `this` or a place
    /// inside one of its fields.
    fn method_call(&mut self, receiver: &'w Expression, name: &str, range: SourceRange) -> bool {
        match self.rooted(receiver) {
            Rooted::This if self.lambdas == 0 => {
                if self.is_method(Some(self.target), name) {
                    self.calls
                        .push(self.target.member(name, SymbolKind::Method));
                } else {
                    // A field that holds a function: `(this.run)()`.
                    self.uses.read(name, range);
                }
                true
            }
            Rooted::Field(field) if self.lambdas == 0 => {
                let owner = named_type_key(self.context.expression_type(self.module.id, receiver));
                let mode = owner.and_then(|owner| {
                    self.context
                        .receiver_modes
                        .get(&(owner.clone(), name.to_owned()))
                        .copied()
                });
                match mode {
                    Some(ReceiverMode::Shared) => self.uses.read(&field, range),
                    // A field holding a function is read; an unknown
                    // callee may write.
                    None if !self.is_method(owner, name) && owner.is_some() => {
                        self.uses.read(&field, range);
                    }
                    _ => self.uses.write(&field, range),
                }
                self.place_indexes(receiver);
                true
            }
            _ => false,
        }
    }
}

impl<'w, 'a> Visitor<'w> for Walk<'w, 'a> {
    fn visit_statement(&mut self, statement: &'w Statement) {
        match statement {
            Statement::Assignment { target, .. } => {
                self.wrote(target, "assigns");
                crate::ast::walk_statement(self, statement);
            }
            Statement::CompoundAssignment { target, .. } => {
                self.wrote(target, "assigns");
                crate::ast::walk_statement(self, statement);
            }
            Statement::ForEach {
                mutable: true,
                iterable,
                ..
            } => {
                self.wrote(iterable, "writes");
                crate::ast::walk_statement(self, statement);
            }
            // `let mut name = this.f;` is a view that may write the field;
            // a move out of a borrowed receiver is refused anyway.
            Statement::Binding(binding) if binding.mutable => {
                self.wrote(&binding.value, "lends");
                crate::ast::walk_statement(self, statement);
            }
            Statement::Destructure { value, .. } => {
                self.wrote(value, "destructures");
                crate::ast::walk_statement(self, statement);
            }
            // A nested function can't reach `this`.
            Statement::Function(_) => {}
            _ => crate::ast::walk_statement(self, statement),
        }
    }

    fn visit_expression(&mut self, expression: &'w Expression) {
        match &expression.kind {
            ExpressionKind::Name(_) if self.is_this(expression) => {
                let reason = if self.lambdas > 0 {
                    "it captures `this` in a lambda"
                } else {
                    "it uses `this` as a value"
                };
                self.uses.whole(reason.to_owned());
            }
            ExpressionKind::Field { .. } | ExpressionKind::Index { .. } => {
                match self.rooted(expression) {
                    // A method of `this` taken as a value.
                    Rooted::Field(field)
                        if matches!(&expression.kind, ExpressionKind::Field { value, .. } if self.is_this(value))
                            && self.is_method(Some(self.target), &field) =>
                    {
                        self.uses.whole("it uses `this` as a value".to_owned());
                    }
                    Rooted::Field(field) if self.lambdas == 0 => {
                        self.uses.read(&field, self.range(expression));
                        self.place_indexes(expression);
                    }
                    _ => crate::ast::walk_expression(self, expression),
                }
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::BorrowMutable,
                operand,
            } => {
                self.wrote(operand, "lends `mut`");
                self.visit_expression(operand);
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Move,
                operand,
            } => {
                self.wrote(operand, "moves");
                self.visit_expression(operand);
            }
            ExpressionKind::Call { callee, arguments } => {
                let handled = match &callee.kind {
                    ExpressionKind::Field { value, name } => {
                        self.method_call(value, name, self.range(callee))
                    }
                    _ => false,
                };
                if handled {
                    for argument in arguments {
                        self.visit_expression(argument);
                    }
                } else {
                    crate::ast::walk_expression(self, expression);
                }
            }
            ExpressionKind::Match { scrutinee, .. } => {
                // An arm may bind a writable part of the field.
                self.wrote(scrutinee, "matches");
                crate::ast::walk_expression(self, expression);
            }
            ExpressionKind::Lambda { .. } => {
                self.lambdas += 1;
                crate::ast::walk_expression(self, expression);
                self.lambdas -= 1;
            }
            _ => crate::ast::walk_expression(self, expression),
        }
    }
}

/// The fields a call lends of its receiver, each with whether it is lent
/// `mut` and where the method uses it, or `None` when the call lends the
/// whole receiver.
pub(crate) fn lent_fields(uses: &FieldUse) -> Option<Vec<(String, bool, Reach)>> {
    if uses.whole.is_some() {
        return None;
    }
    let mut fields: Vec<(String, bool, Reach)> = uses
        .writes
        .iter()
        .map(|(field, reach)| (field.clone(), true, reach.clone()))
        .collect();
    fields.extend(
        uses.reads
            .iter()
            .map(|(field, reach)| (field.clone(), false, reach.clone())),
    );
    Some(fields)
}

/// The fields of `uses`, for `symbol.inspect`: read only, then written.
pub(crate) fn field_names(uses: &FieldUse) -> (BTreeSet<String>, BTreeSet<String>) {
    (
        uses.reads.keys().cloned().collect(),
        uses.writes.keys().cloned().collect(),
    )
}
