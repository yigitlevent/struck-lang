//! The borrows a value holds: containers and callables that keep loans,
//! and the sources of a reference a call returns.

use super::super::cfg::{LoanId, Op};
use super::{
    box_arguments, branch_values, call_parts, holds_arena, partial_arguments, type_holds_reference,
    without_turbofish, CfgBuilder, BOTH, OWNERSHIP,
};
use crate::ast::{RecordInitializer, UnaryOperator};
use crate::ownership::*;
use crate::resolver::CaptureKind;
use std::collections::BTreeSet;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    /// `o = Option.Some { value: &p }`: a container
    /// local holds what the value lends; one reached through a reference
    /// can't take a borrow (O0005), as `store_into_container`.
    pub(super) fn assigned_container(&mut self, target: &'a Expression, value: &'a Expression) {
        if !self.lends(value) {
            return;
        }
        match self.container_root(target) {
            Some(owner) if self.outlives_this_body(owner, value) => {
                self.report_captured_container(value);
            }
            Some(owner) => self.hold_callable(owner, value),
            None => self.report(
                "O0005",
                "a view cannot be stored into a container reached through a view or a `mut` parameter: the container outlives the function's views",
                self.range(value),
            ),
        }
    }

    /// Whether `owner`, a container local, is a closure's capture that
    /// `value` would hold a view into this body through: a view of the
    /// closure's parameter or local ends when the call returns, and the
    /// captured container outlives it (02 §06.01). A view of a place the
    /// closure captured too, or of nothing in reach, stays checked where
    /// it is stored.
    fn outlives_this_body(&self, owner: NodeKey, value: &'a Expression) -> bool {
        let Some(frame) = self.lambdas.last() else {
            return false;
        };
        let captured = |declaration: NodeKey| frame.captures.contains_key(&declaration);
        if !captured(owner) {
            return false;
        }
        let root = borrow_operand(value).map_or(value, |(operand, _)| operand);
        match self.borrow_place(root) {
            Some((place, _)) => !captured(place.declaration),
            // A call or other value that lends: what it lends isn't
            // traced, so the closure may not keep it past the call.
            None => true,
        }
    }

    fn report_captured_container(&mut self, value: &'a Expression) {
        self.report(
            "O0005",
            "a closure cannot store a view of its parameter or local into a container it captured: the view ends when the call returns",
            self.range(value),
        );
    }

    /// The local that owns the place `target` writes without going through
    /// a reference: `o`, `v[i]` of a local `Vec`, `*b` of a local `Box`.
    /// `None` for a place reached through a reference.
    pub(super) fn container_root(&self, target: &Expression) -> Option<NodeKey> {
        match &target.kind {
            ExpressionKind::Name(_) if !self.is_reference(target) => {
                self.local(target).map(|place| place.declaration)
            }
            ExpressionKind::Index { value, .. } => self.container_root(value),
            ExpressionKind::Field { value, .. } if !self.is_reference(value) => {
                self.container_root(value)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if self.is_box_value(operand) => self.container_root(operand),
            _ => None,
        }
    }

    /// Whether `value` may lend a borrow: a borrow or reference, something
    /// built from one, a call or place holding one. `Option.None` and a
    /// string literal lend nothing.
    pub(super) fn lends(&self, value: &Expression) -> bool {
        if self.is_static_text(value) {
            return false;
        }
        if borrow_operand(value).is_some() || self.is_reference(value) {
            return true;
        }
        if let Some(branches) = branch_values(value) {
            return branches.iter().any(|branch| self.lends(branch));
        }
        match &value.kind {
            ExpressionKind::Tuple(elements) => elements.iter().any(|element| self.lends(element)),
            ExpressionKind::Record { fields, .. } => fields.iter().any(|field| {
                let (RecordInitializer::Field { value, .. } | RecordInitializer::Update(value)) =
                    field;
                self.lends(value)
            }),
            // `Option.None`: a unit variant named through its type.
            ExpressionKind::Field { value: owner, .. }
                if matches!(
                    self.context.references.get(&self.key(owner.id)),
                    Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type
                ) =>
            {
                false
            }
            _ => self.holds_reference(value),
        }
    }

    /// Whether the local `owner`'s type keeps loans, as `keeps_loans`.
    pub(super) fn local_keeps_loans(&self, owner: NodeKey) -> bool {
        self.context
            .types
            .local_types
            .get(&owner)
            .is_some_and(|ty| {
                crate::typecheck::holds_borrow(ty)
                    || holds_arena(ty)
                    || box_arguments(ty).is_some_and(|arguments| {
                        matches!(
                            arguments.first(),
                            Some(
                                Type::Closure { .. }
                                    | Type::DynamicFunction { .. }
                                    | Type::Function(..)
                            )
                        )
                    })
            })
    }

    /// `r = value` on a `let mut` reference local: `r`
    /// now holds what `value` lends, as `let r = value;` would, and the
    /// loans it held before end here unless `value` keeps them (`r =
    /// &r.inner`) or another live reference still holds them. What `r` may
    /// hold stays the union over every path, so a later alias or `return r`
    /// is checked against all of it.
    pub(super) fn reassign_reference(&mut self, target: &'a Expression, value: &'a Expression) {
        let local = match &target.kind {
            ExpressionKind::Name(_) => self.local(target),
            // Assigning through a `Box<View<P>>` local re-points it.
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } if self.is_box_value(operand) => self.local(operand),
            _ => None,
        };
        let Some(owner) = local.map(|place| place.declaration) else {
            if matches!(
                target.kind,
                ExpressionKind::Index { .. }
                    | ExpressionKind::Unary {
                        operator: UnaryOperator::Dereference,
                        ..
                    }
            ) {
                // `v[0] = &p`, `**b = &p`: a reference stored into a
                // container element.
                self.expression(value, true, BOTH);
                self.old_value(target);
                self.write(target);
                self.assigned_container(target, value);
                return;
            }
            self.report(
                "O0004",
                "only a reference local can be pointed elsewhere",
                self.range(target),
            );
            self.expression(value, true, BOTH);
            return;
        };
        if !matches!(self.declared_in.get(&owner), Some(&(body, _)) if body == self.body) {
            self.report(
                "O0004",
                "a closure cannot point a captured reference elsewhere",
                self.range(target),
            );
            self.expression(value, true, BOTH);
            return;
        }
        let borrowed = borrow_operand(value).and_then(|(operand, mutable)| {
            self.borrow_place(operand).map(|(p, via)| (p, mutable, via))
        });
        let call = call_parts(value).is_some();
        if call {
            self.expression(value, true, BOTH);
        } else if borrowed.is_some() {
            self.expression(value, true, OWNERSHIP);
        } else {
            self.expression(value, true, BOTH);
        }
        let (body, block) = (self.body, self.block);
        let at = self.graph.bodies[body].blocks[block].ops.len();
        // The value is evaluated first (reading `r` if it uses it), then the
        // old loans end and the write to `r` is checked: the check comes
        // after `Rebind`, so it is not a use of the old value. Then the new
        // loans are issued.
        self.push(Op::Rebind {
            local: owner,
            keep: Vec::new(),
        });
        self.write(target);
        let first_new = self.graph.loans.len();
        self.rebinding = Some((owner, Vec::new()));
        if call {
            self.viewed_temporary = None;
            self.borrow_from_call_result(value, owner);
            self.report_viewed_temporary(value);
        } else if let Some((place, mutable, via)) = borrowed {
            if via.is_some() {
                self.reborrow_fact(self.range(value), &place, mutable, via);
            }
            self.bind_loan(owner, place, mutable, self.range(value), via);
        } else if let Some(source) = self.reference_local(value) {
            self.alias(owner, source);
        } else {
            self.report(
                "O0004",
                "only a borrow, a reference local or a call may be assigned to a reference local",
                self.range(value),
            );
        }
        // Keep only the older loans the new value inherits (`r = &mut *r`,
        // `r = s`): a loan this statement issues is the same one on every
        // loop iteration, and the previous iteration's must end here.
        let held: Vec<LoanId> = self
            .rebinding
            .take()
            .map(|(_, held)| held)
            .unwrap_or_default()
            .into_iter()
            .filter(|loan| *loan < first_new)
            .collect();
        if let Op::Rebind { keep, .. } = &mut self.graph.bodies[body].blocks[block].ops[at] {
            *keep = held;
        }
    }

    /// `owner` holds what the callable `value` borrows: a lambda's
    /// captures, a partial application's borrowed arguments, a closure or
    /// reference local's loans, a boxed callable's, and those a call
    /// returning a `Box<dyn Fn>` keeps from its `from` arguments.
    pub(super) fn hold_callable(&mut self, owner: NodeKey, value: &'a Expression) {
        if let Some(boxed) = self.box_new_argument(value) {
            self.hold_callable(owner, boxed);
        } else if let Some((boxed, allocator)) = self.box_in_arguments(value) {
            // A box in an arena holds the arena's borrow (02 §06.03).
            self.borrow_from_argument(owner, allocator);
            if let Some(boxed) = boxed {
                self.hold_callable(owner, boxed);
            }
        } else if call_parts(value).is_some()
            && (self.is_borrowing_box(value) || self.holds_reference(value))
        {
            self.borrow_from_call_result(value, owner);
        } else if borrow_operand(value).is_some() {
            // `(&p, 1)`, `Option.Some { value: &p }`: an element lends.
            self.borrow_from_argument(owner, value);
        } else if let ExpressionKind::Tuple(elements) = &value.kind {
            for element in elements {
                self.hold_callable(owner, element);
            }
        } else if let ExpressionKind::Record { fields, .. } = &value.kind {
            if self.keeps_loans(value) {
                for field in fields {
                    let (RecordInitializer::Field { value, .. } | RecordInitializer::Update(value)) =
                        field;
                    self.hold_callable(owner, value);
                }
            }
        } else if let ExpressionKind::Lambda { .. } = value.kind {
            self.hold_captures(owner, value);
        } else if let ExpressionKind::Unary {
            operator: UnaryOperator::Try,
            operand,
        } = &value.kind
        {
            // `o |> try` is the view `o` holds (03 §09.05).
            self.hold_callable(owner, operand);
        } else if let Some(branches) = branch_values(value) {
            // Either branch may be the value: it holds what each lends.
            for branch in branches {
                self.hold_callable(owner, branch);
            }
        } else if let Some(arguments) = partial_arguments(value) {
            // A partial application keeps its arguments and its
            // receiver: it holds what each borrowed one lends.
            if let Some((receiver, mode)) = self.borrowed_receiver(value) {
                self.borrow_from_receiver(owner, receiver, Some(mode));
            }
            for argument in arguments {
                self.borrow_from_argument(owner, argument);
            }
        } else if let Some(source) = self
            .reference_local(value)
            .or_else(|| self.closure_local(value))
            .or_else(|| self.container_local(value))
        {
            self.alias(owner, source);
        }
    }

    /// Whether `expression`'s value keeps loans: it
    /// holds a borrow, as `View<P>`, `Option<View<P>>` or a closure do, or it is a
    /// box that may keep borrows.
    pub(super) fn keeps_loans(&self, expression: &Expression) -> bool {
        self.ty(expression)
            .is_some_and(crate::typecheck::holds_borrow)
            || self.is_borrowing_box(expression)
    }

    /// Whether `expression`'s value is or holds a view, as `View<P>`,
    /// `Option<View<P>>` or `(View<P>, i32)` do.
    pub(super) fn holds_reference(&self, expression: &Expression) -> bool {
        self.ty(expression).is_some_and(type_holds_reference)
    }

    /// The container local `expression` names: one holding a reference
    /// without being one, as an `Option<View<P>>` or a `Vec<View<P>>` local does.
    pub(super) fn container_local(&self, expression: &Expression) -> Option<NodeKey> {
        (self.holds_reference(expression) && !self.is_reference(expression))
            .then(|| self.local(expression))
            .flatten()
            .map(|place| place.declaration)
    }

    /// A standard container's operation storing a value that keeps loans
    /// (`Vec.push(mut v, p)` into a `Vec<View<P>>`): the container local holds them while it
    /// lives. A container reached through a reference
    /// can't take a borrow: it outlives this function's loans (O0005).
    pub(super) fn store_into_container(
        &mut self,
        callee: &'a Expression,
        arguments: &[&'a Expression],
    ) {
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return;
        };
        let (target, stored) = match self.context.references.get(&self.key(value.id)) {
            Some(ReferenceTarget::Global(key))
                if key.module == [crate::project::PRELUDE_MODULE] =>
            {
                let Some((first, rest)) = arguments.split_first() else {
                    return;
                };
                let target = match borrow_operand(first) {
                    Some((operand, true)) => operand,
                    _ if self.is_mutable_reference(first) => *first,
                    _ => return,
                };
                (target, rest)
            }
            Some(ReferenceTarget::Global(_)) => return,
            _ if named_type_key(self.ty(value))
                .is_some_and(|key| key.module == [crate::project::PRELUDE_MODULE])
                && self.receiver_mode(value, name) == Some(ReceiverMode::Mutable) =>
            {
                (&**value, arguments)
            }
            _ => return,
        };
        // Only a container of views (`Vec<View<P>>`) can keep one.
        let mut container = self.ty(target);
        while let Some(Type::Reference { target, .. }) = container {
            container = Some(&**target);
        }
        if !container.is_some_and(type_holds_reference) {
            return;
        }
        let stored: Vec<&'a Expression> = stored
            .iter()
            .copied()
            .filter(|argument| self.lends(argument))
            .collect();
        let Some(first) = stored.first() else {
            return;
        };
        match self.borrow_place(target) {
            Some((place, None)) if !self.is_reference(target) => {
                for argument in stored {
                    if self.outlives_this_body(place.declaration, argument) {
                        self.report_captured_container(argument);
                    } else {
                        self.hold_callable(place.declaration, argument);
                    }
                }
            }
            _ => self.report(
                "O0005",
                "a view cannot be stored into a container reached through a view or a `mut` parameter: the container outlives the function's views",
                self.range(first),
            ),
        }
    }

    /// `s.spawn(f)` keeps `f` in the scope `s` (03 §10.01): `s` holds the
    /// closure's loans until the function that has `s` ends, when the
    /// scope joins the thread. So the closure may borrow only what
    /// outlives that function: what the lambda passed to `Thread.scope`
    /// captured. A local of that lambda ends first (O0005).
    pub(super) fn store_into_receiver(
        &mut self,
        callee: &'a Expression,
        arguments: &[&'a Expression],
    ) {
        if !self
            .known_callee(callee)
            .is_some_and(|known| known.stores_into_receiver)
        {
            return;
        }
        let ExpressionKind::Field { value, .. } = &callee.kind else {
            return;
        };
        let (receiver, stored) = match self.context.references.get(&self.key(value.id)) {
            Some(ReferenceTarget::Global(_)) => match arguments.split_first() {
                Some((first, rest)) => (*first, rest),
                None => return,
            },
            _ => (&**value, arguments),
        };
        let Some(owner) = self.local(receiver).map(|place| place.declaration) else {
            return;
        };
        for argument in stored {
            let ending = self.borrows_ending_in_scope(argument);
            if !ending.is_empty() {
                self.report(
                    "O0005",
                    &format!(
                        "a scoped thread cannot borrow {}: it ends before `Thread.scope` joins the thread",
                        ending.join(", ")
                    ),
                    self.range(argument),
                );
                continue;
            }
            self.hold_callable(owner, argument);
        }
        if !self.held_to_end.contains(&owner) {
            self.held_to_end.push(owner);
        }
    }

    /// What `value`, a closure kept in a scope, borrows that the lambda
    /// passed to `Thread.scope` didn't borrow, by name: a lambda's
    /// captures that borrow or hold a borrow, or any closure value that
    /// isn't a lambda written there. A value that lambda moved in is its
    /// own, and may go when it returns, before the join.
    fn borrows_ending_in_scope(&self, value: &'a Expression) -> Vec<String> {
        let ExpressionKind::Lambda { .. } = value.kind else {
            return if self.lends(value) {
                vec!["a closure made elsewhere; write the lambda at `spawn`".to_owned()]
            } else {
                Vec::new()
            };
        };
        let outer = self.lambdas.last().map(|frame| &frame.captures);
        self.captures(self.key(value.id))
            .into_iter()
            .filter(|capture| {
                let borrows = match capture.kind {
                    CaptureKind::Borrow | CaptureKind::BorrowMutable => true,
                    CaptureKind::Copy | CaptureKind::Move => self
                        .context
                        .types
                        .local_types
                        .get(&capture.declaration)
                        .is_some_and(crate::typecheck::holds_borrow),
                };
                let outlives = outer
                    .and_then(|captured| captured.get(&capture.declaration))
                    .is_some_and(|kind| *kind != CaptureKind::Move);
                borrows && !outlives
            })
            .map(|capture| format!("`{}`", capture.name))
            .collect()
    }

    /// A returned container may hold only borrows its result may
    /// return: each reference it is built from, or the borrows
    /// a container local holds, comes from a parameter the result is
    /// `from` (or the single borrowed parameter).
    pub(super) fn returned_container(&mut self, value: &Expression) {
        if !self.holds_reference(value) {
            return;
        }
        if self.is_reference(value) {
            self.returned_reference(value);
            return;
        }
        if let Some(branches) = branch_values(value) {
            for branch in branches {
                self.returned_container(branch);
            }
            return;
        }
        match &value.kind {
            ExpressionKind::Tuple(elements) => {
                for element in elements {
                    self.returned_container(element);
                }
            }
            ExpressionKind::Record { fields, .. } => {
                for field in fields {
                    let (RecordInitializer::Field { value, .. } | RecordInitializer::Update(value)) =
                        field;
                    self.returned_container(value);
                }
            }
            _ if call_parts(value).is_some() => self.returned_reference(value),
            _ => {
                let Some(local) = self.container_local(value) else {
                    return;
                };
                if self.returnable.contains_key(&local) {
                    return;
                }
                self.defer_returned_local(local, value, false);
            }
        }
    }

    /// A local reference initialized from a call borrows from the
    /// arguments the callee's result comes from: those its `from` clause
    /// names, or its single borrowed parameter (02 §06.01, rules 1 and 2).
    /// A borrowed argument issues a loan the local holds; a reference name
    /// passed through shares its loans, as `let y = x;` does.
    pub(super) fn borrow_from_call_result(&mut self, call: &Expression, owner: NodeKey) {
        let Some((callee, arguments)) = call_parts(call) else {
            return;
        };
        // `Keyword.toText(k)` borrows nothing (06 §15.05.01 "Text").
        if self.is_static_text(call) {
            return;
        }
        let (receiver, mode, sources) = self.call_sources(callee);
        let Some(sources) = sources else {
            // A callee with no body to read (a function value) views every
            // argument that can be viewed (02 §06.01.01 rule 2).
            for argument in arguments.iter().copied() {
                if self.is_reference(argument) {
                    self.borrow_from_argument(owner, argument);
                }
            }
            return;
        };
        // A method that declares a receiver counts it as parameter 0.
        let offset = usize::from(mode.is_some());
        for index in sources {
            if index < offset {
                if let Some(receiver) = receiver {
                    self.borrow_from_receiver(owner, receiver, mode);
                }
            } else if let Some(argument) = arguments.get(index - offset) {
                self.borrow_from_argument(owner, argument);
            }
        }
        // A sequence keeps each step's function until it is consumed, so
        // it holds what the function borrows.
        if self.is_sequence(call) {
            for argument in arguments {
                if let ExpressionKind::Lambda { .. } = argument.kind {
                    self.hold_captures(owner, argument);
                } else if let Some(source) = self.closure_local(argument) {
                    self.alias(owner, source);
                }
            }
        }
    }

    /// A returned sequence keeps its steps' functions, so each is checked
    /// as a returned closure: none may borrow a local.
    pub(super) fn returned_sequence_functions(&mut self, value: &Expression) {
        if !self.is_sequence(value) {
            return;
        }
        let Some((_, arguments)) = call_parts(value) else {
            return;
        };
        for argument in arguments {
            if self.is_sequence(argument) {
                self.returned_sequence_functions(argument);
            } else {
                self.returned_closure(argument);
            }
        }
    }

    /// Whether `expression` is a `Sequence` value.
    pub(super) fn is_sequence(&self, expression: &Expression) -> bool {
        matches!(
            self.ty(expression),
            Some(Type::Named(key, _)) if crate::typecheck::is_prelude_type(key, "Sequence")
        )
    }

    /// What a call's result borrows from: the receiver, if the callee is a
    /// method, its receiver mode, and the indices of the parameters the
    /// result comes from (a method's declared receiver is index 0). `None`
    /// sources for an unknown callee.
    pub(super) fn call_sources<'e>(
        &self,
        callee: &'e Expression,
    ) -> (
        Option<&'e Expression>,
        Option<ReceiverMode>,
        Option<Vec<usize>>,
    ) {
        let (receiver, mode, sources) = match &callee.kind {
            ExpressionKind::Field { value, name } => {
                let mode = self.receiver_mode(value, name);
                let sources = self
                    .method_owner_of(value)
                    .and_then(|key| self.context.method_sources.get(&(key, name.clone())));
                (Some(&**value), mode, sources)
            }
            _ => (None, None, self.function_sources(callee)),
        };
        let sources = match (sources, self.generic_result_sources(callee)) {
            (Some(declared), Some(generic)) => {
                let mut all: BTreeSet<usize> = declared.iter().copied().collect();
                all.extend(generic);
                Some(all.into_iter().collect::<Vec<_>>())
            }
            (declared, generic) => declared.cloned().or(generic),
        };
        (receiver, mode, sources)
    }

    /// 02 §06.01 rule 3: a call of a generic function whose result mentions a
    /// type parameter instantiated with a borrow (`T = ViewMut<P>`) returns a
    /// borrow of every parameter whose type mentions that type parameter.
    /// `None` for a callee that isn't a generic function.
    pub(super) fn generic_result_sources(&self, callee: &Expression) -> Option<Vec<usize>> {
        let callee = without_turbofish(callee);
        let ReferenceTarget::Global(key) = self.context.references.get(&self.key(callee.id))?
        else {
            return None;
        };
        let signature = self
            .context
            .generic_signatures
            .get(&(key.module.clone(), key.name.clone()))?;
        let arguments = self
            .context
            .types
            .type_arguments
            .get(&self.key(callee.id))?;
        let mut lending: BTreeSet<usize> = signature
            .result
            .iter()
            .copied()
            .filter(|position| {
                arguments
                    .get(*position)
                    .is_some_and(|(_, ty)| crate::typecheck::holds_borrow(ty))
            })
            .collect();
        // A callback whose result gives such a view can view what it is
        // given: `step(source, …)` returns a view of `source`.
        let given: Vec<usize> = signature
            .callbacks
            .iter()
            .filter(|(result, _)| !result.is_disjoint(&lending))
            .flat_map(|(_, given)| given.iter().copied())
            .collect();
        lending.extend(given);
        Some(
            signature
                .parameters
                .iter()
                .enumerate()
                .filter(|(_, mentioned)| !mentioned.is_disjoint(&lending))
                .map(|(index, _)| index)
                .collect(),
        )
    }

    /// The result sources of the function `callee` names.
    pub(super) fn function_sources(&self, callee: &Expression) -> Option<&'c Vec<usize>> {
        let callee = without_turbofish(callee);
        let ReferenceTarget::Global(key) = self.context.references.get(&self.key(callee.id))?
        else {
            return None;
        };
        self.context
            .function_sources
            .get(&(key.module.clone(), key.name.clone()))
    }

    /// `owner` borrows what `argument` lends: `&x` or `&mut x` lends `x`; a
    /// `&mut` reference name is reborrowed, as `&mut *r` would be, so it
    /// stays borrowed while `owner` lives (02 §06.01, reborrowing); a shared
    /// reference name lends its own loans.
    pub(super) fn borrow_from_argument(&mut self, owner: NodeKey, argument: &Expression) {
        if let Some((operand, mutable)) = borrow_operand(argument) {
            if let Some((place, through)) = self.borrow_place(operand) {
                self.bind_loan(owner, place, mutable, self.range(argument), through);
            } else if super::calls::is_temporary(operand)
                && !self.is_global_value(operand)
                && !self.is_static_text_through(operand)
            {
                // A scalar is viewed only by a view of its own type.
                let scalar = self.ty(operand).filter(|ty| is_scalar(ty)).cloned();
                let range = self.range(argument);
                self.viewed_temporary.get_or_insert((range, scalar));
            }
        } else if let Some((place, Some(through))) = self
            .is_mutable_reference(argument)
            .then(|| self.target_place(argument))
            .flatten()
        {
            self.bind_loan(owner, place, true, self.range(argument), Some(through));
        } else if let Some(source) = self.reference_local(argument) {
            self.alias(owner, source);
        } else if let Some(source) = self.view_local(argument) {
            // A named sequence passed to a step lends what it borrows.
            self.alias(owner, source);
        } else if call_parts(argument).is_some()
            && (self.is_reference(argument) || self.is_row_view(argument))
        {
            // `pass(pass(p))`: what the inner result borrows; a view such
            // as a sequence passes its source's borrow on.
            self.borrow_from_call_result(argument, owner);
        }
    }

    /// `owner` borrows a method's receiver: a place is borrowed as the
    /// method takes it; a reference lends its own loans.
    pub(super) fn borrow_from_receiver(
        &mut self,
        owner: NodeKey,
        receiver: &Expression,
        mode: Option<ReceiverMode>,
    ) {
        if let Some(source) = self.reference_local(receiver) {
            self.alias(owner, source);
        } else if let Some((place, through)) = self.borrow_place(receiver) {
            let mutable = mode == Some(ReceiverMode::Mutable);
            self.bind_loan(owner, place, mutable, self.range(receiver), through);
        }
    }

    /// Reports a value made for a call that a kept result views, and
    /// forgets one a temporary result views (02 §06.05 rule 3).
    pub(super) fn report_viewed_temporary(&mut self, call: &Expression) {
        let Some((range, scalar)) = self.viewed_temporary.take() else {
            return;
        };
        let mut viewed = self.ty(call);
        while let Some(Type::Reference { target, .. }) = viewed {
            viewed = Some(target);
        }
        if scalar.is_none() || viewed == scalar.as_ref() {
            self.report(
                "O0004",
                "this value is made for the call and destroyed at the end of the statement, while the result kept here still views it: give it a name first",
                range,
            );
        }
    }

    /// Whether `expression` is static text: a string literal, a string
    /// literal union's `toText` (06 §15.05.01 "Text"), or an `if` or
    /// `match` whose every value is static text; a `str` that borrows
    /// nothing a function owns (02 §07.03).
    pub(super) fn is_static_text(&self, expression: &Expression) -> bool {
        let call = match &expression.kind {
            ExpressionKind::Literal(crate::ast::Literal::String(_)) => return true,
            ExpressionKind::Call { .. } => expression,
            ExpressionKind::Binary {
                operator: crate::ast::BinaryOperator::Pipeline,
                right,
                ..
            } if matches!(right.kind, ExpressionKind::Call { .. }) => right,
            // A choice is static text when each of its values is.
            _ => {
                return super::branch_values(expression).is_some_and(|values| {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|value| self.is_static_text_through(value))
                });
            }
        };
        self.context.types.text_calls.contains(&self.key(call.id))
    }

    /// Static text, under any marks the checker added around it.
    fn is_static_text_through(&self, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Unary { operand, .. } => self.is_static_text_through(operand),
            _ => self.is_static_text(expression),
        }
    }
}

fn is_scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Bool
            | Type::Char
            | Type::Integer { .. }
            | Type::Float { .. }
            | Type::Isize
            | Type::Usize
    )
}
