//! Statements, `let` and `for` bindings, and the bindings of patterns.

use super::super::cfg::Op;
use super::{
    call_parts, collect_bindings, BindingKind, CfgBuilder, PatternBinding, Scope, Sides, BORROW,
    BOTH, OWNERSHIP,
};
use crate::ast::{Binding, BindingMode, Block, Expression, Pattern, Statement, UnaryOperator};
use crate::ownership::*;
use crate::typecheck::is_copy_type;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    pub(super) fn statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Binding(binding) => self.binding(binding),
            Statement::Destructure { pattern, value, .. } => self.destructure(pattern, value),
            Statement::Function(function) => self.nested.push(function),
            Statement::Return { value, .. } => self.return_statement(value.as_deref()),
            Statement::Assignment { target, value, .. } if self.is_reference(target) => {
                self.reassign_reference(target, value);
            }
            Statement::Assignment { target, value, .. } => {
                self.escaping_box(value, "assigned");
                self.expression(value, true, BOTH);
                self.old_value(target);
                self.write(target);
                self.assigned_container(target, value);
            }
            Statement::CompoundAssignment { target, value, .. } => {
                // `target op= value` reads the target, then writes it.
                self.expression(target, false, OWNERSHIP);
                self.place_indexes(target, BORROW);
                if let Some((place, through)) = self.borrow_place(target) {
                    for access in [BorrowAccess::Read, BorrowAccess::Write] {
                        self.push(Op::Access {
                            place: place.clone(),
                            range: self.range(target),
                            access,
                            through,
                        });
                    }
                }
                self.expression(value, true, BOTH);
                self.private_field_write(target);
                self.reinitialize(target);
                let place = Place {
                    declaration: self.key(target.id),
                    declared_at: (self.path.to_owned(), target.span.start),
                    name: match &target.kind {
                        ExpressionKind::Name(name) => name.clone(),
                        _ => target.span.start.to_string(),
                    },
                    projections: Vec::new(),
                };
                self.fact(
                    self.range(target),
                    Some(&place),
                    SafetyOperation::Initialize,
                    None,
                    Vec::new(),
                );
            }
            Statement::Expression { expression, .. } => {
                self.expression(expression, true, BOTH);
                self.temporary(expression);
                // A record temporary that is not a place (and therefore not
                // moved into a binding or call) is destroyed at the end of its
                // statement.
                if self.place(expression).is_none() {
                    if let Some(key) = self.type_key(expression) {
                        if self.context.record_fields.contains_key(&key) {
                            let drop_range = self
                                .context
                                .destructors
                                .get(&key)
                                .cloned()
                                .into_iter()
                                .collect();
                            self.fact(
                                self.range(expression),
                                None,
                                SafetyOperation::Destroy,
                                None,
                                drop_range,
                            );
                        }
                    }
                }
            }
            Statement::Unsafe { block, .. } => self.block_scope(block),
            Statement::If {
                condition,
                then_block,
                else_block,
                span,
            } => {
                self.condition_scope(condition, *span, |builder| {
                    builder.expression(condition, false, BOTH);
                    let arms: Vec<Option<&'a Block>> =
                        vec![Some(then_block), else_block.as_deref()];
                    builder.branch(&arms, |builder, arm| {
                        if let Some(block) = arm {
                            builder.block_scope(block);
                        }
                    });
                });
            }
            Statement::ForEach { .. } => self.for_each(statement),
            Statement::While {
                condition, body, ..
            } => {
                self.repeat(
                    |builder| builder.expression(condition, false, BOTH),
                    |builder| builder.block_scope(body),
                );
            }
            Statement::ForC(statement) => {
                let binding = &statement.binding;
                self.expression(&binding.value, true, BOTH);
                self.declare(binding);
                self.repeat(
                    |builder| builder.expression(&statement.condition, false, BOTH),
                    |builder| {
                        builder.block_scope(&statement.body);
                        let target = &statement.update_target;
                        let compound = statement.update_operator.is_some();
                        if compound {
                            // A compound step reads its target first.
                            builder.expression(target, false, OWNERSHIP);
                        }
                        builder.expression(&statement.update_value, true, BOTH);
                        if compound {
                            if let Some((place, through)) = builder.borrow_place(target) {
                                builder.push(Op::Access {
                                    place,
                                    range: builder.range(target),
                                    access: BorrowAccess::Read,
                                    through,
                                });
                            }
                        }
                        builder.write(target);
                    },
                );
            }
        }
    }

    /// Declares a binding's local: it is initialized here, and an owned
    /// value is destroyed when its scope ends.
    pub(super) fn declare(&mut self, binding: &Binding) {
        let (place, range) = self.declare_local(self.key(binding.id), &binding.name, binding.span);
        if binding.mode == BindingMode::Value {
            // A reference local drops nothing; a closure or a type
            // parameter's value keeps its type for the effect analysis.
            let ty = self
                .ty(&binding.value)
                .filter(|ty| !matches!(ty, Type::Reference { .. }))
                .cloned();
            if let Some(scope) = self.scopes.last_mut() {
                scope.locals.push((place, range, ty));
            }
        }
    }

    /// Initializes the local `owner` here, in the innermost scope.
    pub(super) fn declare_local(
        &mut self,
        owner: NodeKey,
        name: &str,
        span: Span,
    ) -> (Place, SourceRange) {
        let place = Place {
            declaration: owner,
            declared_at: (self.path.to_owned(), span.start),
            name: name.to_owned(),
            projections: Vec::new(),
        };
        self.push(Op::Bind(owner));
        self.declared_in
            .insert(owner, (self.body, self.scopes.len().saturating_sub(1)));
        let range = span_range(self.path, span);
        self.fact(
            range.clone(),
            Some(&place),
            SafetyOperation::Initialize,
            None,
            Vec::new(),
        );
        (place, range)
    }

    /// `for (let x in e)` (02 §07.04): `x` holds a borrow of what `e` names
    /// for the whole loop, shared for a place read and exclusive for one
    /// written; a range `a..b` borrows nothing.
    pub(super) fn for_each(&mut self, statement: &'a Statement) {
        let Statement::ForEach {
            binding_id,
            binding,
            binding_span,
            iterable,
            body,
            span,
            ..
        } = statement
        else {
            return;
        };
        let owner = self.key(*binding_id);
        self.scopes.push(Scope {
            range: span_range(self.path, *span),
            locals: Vec::new(),
            loans: Vec::new(),
        });
        let range = self.range(iterable);
        // A step's result is the chain's elements, bound by value one per
        // pass (03 §09.04): the loop owns the result, and each pass binds and
        // then destroys an element.
        let mut element = None;
        if matches!(iterable.kind, ExpressionKind::Range { .. }) {
            self.expression(iterable, false, BOTH);
            self.declare_local(owner, binding, *binding_span);
        } else if crate::typecheck::chains::stage(iterable).is_some_and(|stage| stage.is_step()) {
            self.expression(iterable, true, BOTH);
            let (place, declared) = self.declare_local(owner, binding, *binding_span);
            if self.local_keeps_loans(owner) {
                self.hold_callable(owner, iterable);
            }
            let ty = self
                .context
                .types
                .local_types
                .get(&owner)
                .filter(|ty| !matches!(ty, Type::Reference { .. }))
                .cloned();
            element = Some((place, declared, ty));
        } else if self.is_sequence(iterable) {
            // A sequence is consumed: the loop takes it,
            // and the element local holds what it borrows, kept live to the
            // end of every pass, so the source can't change in the body.
            self.expression(iterable, true, BOTH);
            self.declare_local(owner, binding, *binding_span);
            if let Some(source) = self.view_local(iterable) {
                self.alias(owner, source);
            } else if call_parts(iterable).is_some() {
                self.borrow_from_call_result(iterable, owner);
            }
        } else if let Some(source) = self.reference_local(iterable) {
            // A reference names the container: the loop reborrows its
            // target, as `&mut *r` does, so `r` can't change it meanwhile.
            self.expression(iterable, false, BOTH);
            self.declare_local(owner, binding, *binding_span);
            match self.references.get(&source).cloned() {
                Some(place) => {
                    let mutable = matches!(
                        self.ty(iterable),
                        Some(Type::Reference { mutable: true, .. })
                    );
                    self.reborrow_fact(range.clone(), &place, mutable, Some(source));
                    self.bind_loan(owner, place, mutable, range.clone(), Some(source));
                }
                None => self.alias(owner, source),
            }
        } else if call_parts(iterable).is_some() && self.is_reference(iterable) {
            // `for (let x in view(&v))`: `x` borrows what the result is
            // `from`, as a `let` of the call does.
            self.expression(iterable, false, BOTH);
            self.declare_local(owner, binding, *binding_span);
            self.borrow_from_call_result(iterable, owner);
        } else {
            let borrowed = match borrow_operand(iterable) {
                Some((operand, mutable)) => self
                    .borrow_place(operand)
                    .map(|(place, via)| (place, mutable, via)),
                None => self
                    .borrow_place(iterable)
                    .map(|(place, via)| (place, false, via)),
            };
            self.expression(iterable, false, OWNERSHIP);
            self.declare_local(owner, binding, *binding_span);
            if let Some((place, mutable, via)) = borrowed {
                if via.is_some() {
                    self.reborrow_fact(range.clone(), &place, mutable, via);
                }
                self.bind_loan(owner, place, mutable, range.clone(), via);
            }
        }
        self.repeat(
            |_| {},
            |builder| {
                match element.clone() {
                    Some((place, declared, ty)) => builder.block_scope_with(body, |builder| {
                        builder.push(Op::Bind(owner));
                        if let Some(scope) = builder.scopes.last_mut() {
                            scope.locals.push((place, declared, ty));
                        }
                    }),
                    // Each pass binds a new element, so moving one out
                    // (`let (g, k) = p;`) leaves the next pass's whole.
                    None => builder.block_scope_with(body, |builder| {
                        builder.push(Op::Bind(owner));
                    }),
                }
                // The loop's borrow lasts to the end of every pass.
                builder.push(Op::Touch {
                    local: owner,
                    range: range.clone(),
                });
            },
        );
        let scope = self.scopes.pop().expect("scope pushed above");
        self.exit_scope(&scope);
    }

    /// Whether `binding` takes a shared borrow of a module-level `let`:
    /// `let r = &greeting;`.
    fn borrows_a_global(&self, binding: &Binding, value: &Expression) -> bool {
        let operand = match binding.mode {
            BindingMode::SharedBorrow => Some(value),
            BindingMode::MutableBorrow => None,
            BindingMode::Value => match borrow_operand(value) {
                Some((operand, false)) => Some(operand),
                _ => None,
            },
        };
        operand.is_some_and(|operand| self.is_global_value(operand))
    }

    pub(super) fn binding(&mut self, binding: &'a Binding) {
        let owner = self.key(binding.id);
        let value = &binding.value;
        let by_value = binding.mode == BindingMode::Value;
        if by_value && !binding.mutable && self.is_static_text(value) {
            self.static_text.insert(owner);
        }
        if by_value && call_parts(value).is_some() && self.is_reference(value) {
            self.expression(value, true, BOTH);
            self.declare(binding);
            self.viewed_temporary = None;
            self.borrow_from_call_result(value, owner);
            self.report_viewed_temporary(value);
            return;
        }
        if by_value
            && self.is_reference(value)
            && borrow_operand(value).is_none()
            && !matches!(
                value.kind,
                ExpressionKind::Name(_)
                    | ExpressionKind::Unary {
                        operator: UnaryOperator::Try,
                        ..
                    }
            )
            && !self.is_static_text(value)
        {
            self.report(
                "O0004",
                "only direct borrows and reference names may initialize a local reference",
                self.range(value),
            );
        }
        let borrowed = match binding.mode {
            BindingMode::SharedBorrow => self.borrow_place(value).map(|(p, via)| (p, false, via)),
            BindingMode::MutableBorrow => self.borrow_place(value).map(|(p, via)| (p, true, via)),
            BindingMode::Value => borrow_operand(value).and_then(|(operand, mutable)| {
                self.borrow_place(operand).map(|(p, via)| (p, mutable, via))
            }),
        };
        match borrowed {
            Some((place, mutable, via)) => {
                self.expression(value, by_value, OWNERSHIP);
                self.declare(binding);
                if via.is_some() {
                    self.reborrow_fact(self.range(value), &place, mutable, via);
                }
                self.bind_loan(owner, place, mutable, self.range(value), via);
            }
            // A module-level `let` lives for the whole run and is never
            // written: its borrow holds no loan (01 §04.01).
            None if self.borrows_a_global(binding, value) => {
                self.expression(value, by_value, OWNERSHIP);
                self.declare(binding);
            }
            None if !by_value || borrow_operand(value).is_some() => {
                self.expression(value, by_value, OWNERSHIP);
                self.declare(binding);
                self.report(
                    "O0004",
                    "borrow target is not a supported local place",
                    self.range(value),
                );
            }
            None => {
                self.expression(value, true, BOTH);
                self.declare(binding);
                // `let y = r;` copies or moves a reference, and `let h = g;`
                // a closure: `y` holds the loans.
                self.hold_callable(owner, value);
            }
        }
    }

    /// `let (a, (b, _)) = value;`: the value moves into
    /// the pattern, and each name owns its element until its scope ends.
    pub(super) fn destructure(&mut self, pattern: &'a Pattern, value: &'a Expression) {
        self.expression(value, true, BOTH);
        let mut bindings = Vec::new();
        collect_bindings(pattern, None, false, &mut bindings);
        // The first name holding a borrow takes what the value lends; the
        // others share those loans, so `let (a, b) = Slice.splitAtMut(v,
        // 1);` borrows `v` once, not once per half.
        let mut holder = None;
        for binding in &bindings {
            let owner = self.key(binding.node);
            let (place, range) = self.declare_local(owner, &binding.name, binding.span);
            let ty = self
                .context
                .types
                .local_types
                .get(&owner)
                .filter(|ty| !matches!(ty, Type::Reference { .. }))
                .cloned();
            if let Some(scope) = self.scopes.last_mut() {
                scope.locals.push((place, range, ty));
            }
            // `let (r, _) = t;`: a name holding a borrow holds what the
            // value lends.
            if self.local_keeps_loans(owner) {
                match holder {
                    Some(first) => self.alias(owner, first),
                    None => {
                        self.hold_callable(owner, value);
                        holder = Some(owner);
                    }
                }
                let group = self.graph.parts.len();
                let group = holder
                    .and_then(|first| self.graph.parts.get(&first).copied())
                    .unwrap_or(group);
                self.graph.parts.insert(owner, group);
            }
        }
    }

    /// Declares an arm's bindings. A by-value binding of a non-`Copy` value
    /// moves the field it binds out of the scrutinee, then owns it until its
    /// scope ends. A `ref` or `ref mut` binding borrows the matched place
    /// until its last use, after the moves, so its loan is checked against
    /// them. A binding nested in record or payload fields reaches only that
    /// field; one in a tuple reaches the whole scrutinee.
    /// Runs `lower` in a scope of its own when `condition` tests a pattern
    /// with `is`: its bindings, and the loans they hold, end with the `if`
    /// (01 §05.03 "`is` expressions").
    pub(super) fn condition_scope(
        &mut self,
        condition: &Expression,
        span: crate::source::Span,
        lower: impl FnOnce(&mut Self),
    ) {
        if !condition.tests_pattern() {
            lower(self);
            return;
        }
        self.scopes.push(Scope {
            range: span_range(self.path, span),
            locals: Vec::new(),
            loans: Vec::new(),
        });
        lower(self);
        let scope = self.scopes.pop().expect("scope pushed above");
        self.exit_scope(&scope);
    }

    /// `value is pattern`: reads which case the value holds and binds views
    /// of its parts.
    pub(super) fn is_test(&mut self, value: &'a Expression, pattern: &Pattern, sides: Sides) {
        self.inspect_scrutinee(value, sides);
        self.pattern_bindings(value, pattern, sides);
    }

    /// Evaluates a match's or an `is` test's scrutinee. It doesn't move: a
    /// temporary one is dropped like a local one, and a place is read for
    /// which case it holds, so a place whose payload an earlier arm moved
    /// out can be matched again.
    pub(super) fn inspect_scrutinee(&mut self, scrutinee: &'a Expression, sides: Sides) {
        if sides.ownership {
            self.temporary(scrutinee);
        }
        match self.place(scrutinee) {
            Some(place) if sides.ownership && !place.projections.contains(&Projection::Index) => {
                self.push(Op::Inspect {
                    place,
                    range: self.range(scrutinee),
                });
                let borrow = Sides {
                    ownership: false,
                    ..sides
                };
                self.expression(scrutinee, false, borrow);
            }
            _ => self.expression(scrutinee, false, sides),
        }
    }

    pub(super) fn pattern_bindings(
        &mut self,
        scrutinee: &'a Expression,
        pattern: &Pattern,
        sides: Sides,
    ) -> Vec<NodeKey> {
        let mut bindings = Vec::new();
        collect_bindings(pattern, Some(Vec::new()), false, &mut bindings);
        let values = bindings
            .iter()
            .filter(|binding| binding.mode == BindingKind::Value)
            .map(|binding| self.key(binding.node))
            .collect();
        let mut moved_whole = false;
        for binding in &bindings {
            let owner = self.key(binding.node);
            let range = span_range(self.path, binding.span);
            let ty = self.context.types.local_types.get(&owner).cloned();
            // An unknown type moves: a lost move would be unsound.
            let moving = ty
                .as_ref()
                .is_none_or(|ty| !is_copy_type(ty, &self.context.types.copy_types));
            match binding.mode {
                BindingKind::Value => {}
                BindingKind::Copied => {
                    if moving && ty.is_some() && sides.ownership {
                        self.error(
                            "O0007",
                            format!(
                                "`copy {}` needs a `Copy` value; bind it without `copy` to move it",
                                binding.name
                            ),
                            range,
                        );
                    }
                    continue;
                }
                BindingKind::Ref { .. } => continue,
            }
            // Bindings in a tuple each reach the whole scrutinee: move it once.
            if moving && !(binding.path.is_none() && moved_whole) {
                moved_whole |= binding.path.is_none();
                self.move_out_of(scrutinee, binding, range.clone(), sides);
            }
            let place = Place {
                declaration: owner,
                declared_at: (self.path.to_owned(), binding.span.start),
                name: binding.name.clone(),
                projections: Vec::new(),
            };
            self.push(Op::Bind(owner));
            self.fact(
                range.clone(),
                Some(&place),
                SafetyOperation::Initialize,
                None,
                Vec::new(),
            );
            // A reference drops nothing.
            let ty = ty.filter(|ty| !matches!(ty, Type::Reference { .. }));
            if let Some(scope) = self.scopes.last_mut() {
                scope.locals.push((place, range, ty));
            }
            // `Some { value: r }` of an `Option<View<P>>`: `r` holds what the
            // scrutinee lends.
            if sides.borrow && self.local_keeps_loans(owner) {
                self.hold_callable(owner, scrutinee);
            }
        }
        for binding in &bindings {
            let BindingKind::Ref { mutable } = binding.mode else {
                continue;
            };
            let owner = self.key(binding.node);
            self.push(Op::Bind(owner));
            let range = span_range(self.path, binding.span);
            let Some((mut place, through)) = self.borrow_place(scrutinee) else {
                continue;
            };
            place.projections.extend(
                binding
                    .path
                    .iter()
                    .flatten()
                    .cloned()
                    .map(Projection::Field),
            );
            if through.is_some() {
                self.reborrow_fact(range.clone(), &place, mutable, through);
            }
            self.bind_loan(owner, place, mutable, range, through);
        }
        values
    }

    /// Moves the field `binding` binds out of `scrutinee`, as a use of
    /// `scrutinee.field` would. A temporary scrutinee has no place to move
    /// out of; one in module-level storage or behind a reference can't be
    /// moved out of (`O0003`, `O0010`).
    pub(super) fn move_out_of(
        &mut self,
        scrutinee: &Expression,
        binding: &PatternBinding,
        range: SourceRange,
        sides: Sides,
    ) {
        if self.is_global_value(scrutinee) || self.is_behind_reference(scrutinee) {
            if sides.ownership {
                let (code, message) = if self.is_global_value(scrutinee) {
                    (
                        "O0003",
                        "cannot move a non-Copy value out of module-level storage",
                    )
                } else {
                    (
                        "O0010",
                        "cannot move a non-Copy value out of a view: give a copy with `.clone()`",
                    )
                };
                self.error(code, message, range);
            }
            return;
        }
        let Some(mut place) = self.place(scrutinee) else {
            return;
        };
        place.projections.extend(
            binding
                .path
                .iter()
                .flatten()
                .cloned()
                .map(Projection::Field),
        );
        if !self.may_move_capture(&place, &range, sides.ownership) {
            return;
        }
        if sides.ownership {
            self.push(Op::Use {
                place: place.clone(),
                range: range.clone(),
                moving: true,
            });
        }
        if sides.borrow {
            self.borrow_use(place, range, true);
        }
    }

    /// The borrow side of a use of `place`: a move out of a borrowed method
    /// receiver is an error; anything else is checked against the loans.
    pub(super) fn borrow_use(&mut self, place: Place, range: SourceRange, moving: bool) {
        if moving {
            if let Some((receiver, receiver_range, false)) = &self.receiver {
                if receiver.declaration == place.declaration {
                    let receiver_range = receiver_range.clone();
                    self.push(Op::Fact(fact(
                        range.clone(),
                        Some(&place),
                        SafetyOperation::Move,
                        OwnershipState::Conflicted,
                        None,
                        vec![receiver_range.clone()],
                    )));
                    self.diagnostics.push(borrow_diagnostic(
                        "O0004",
                        "cannot move out of the shared or mutable method receiver",
                        range,
                        Some(RelatedLocation {
                            message: "the receiver borrow begins here".to_owned(),
                            range: receiver_range,
                        }),
                    ));
                    return;
                }
            }
        }
        self.push(Op::Access {
            place,
            range,
            access: if moving {
                BorrowAccess::Move
            } else {
                BorrowAccess::Read
            },
            through: None,
        });
    }
}
