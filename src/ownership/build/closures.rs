//! Lambdas and their captures.

use super::super::cfg::{Body, Op, Terminator};
use super::{box_arguments, partial_arguments, without_turbofish, CfgBuilder, LambdaFrame, Sides};
use crate::ast::{Block, Parameter};
use crate::ownership::*;
use crate::resolver::{Capture, CaptureKind};

impl<'c, 'a> CfgBuilder<'c, 'a> {
    pub(super) fn lambda(
        &mut self,
        lambda: &'a Expression,
        parameters: &'a [Parameter],
        body: &'a Block,
        sides: Sides,
    ) {
        let key = self.key(lambda.id);
        let captures = self.captures(key);
        let mut moves = Vec::new();
        for (capture, used) in captures.iter().zip(capture_uses(&captures)) {
            // A capture reads the variable where the lambda is made; a move
            // capture moves it once the body is checked (a `Copy` one
            // copies it).
            let Some(place) = self.local(&used) else {
                continue;
            };
            let range = self.range(&used);
            if capture.kind == CaptureKind::Move {
                let moving =
                    !self.is_copy(&used) && self.may_move_capture(&place, &range, sides.ownership);
                moves.push((place, range, moving));
                continue;
            }
            if sides.ownership {
                self.push(Op::Use {
                    place: place.clone(),
                    range: range.clone(),
                    moving: false,
                });
            }
            if sides.borrow {
                if capture.kind == CaptureKind::BorrowMutable {
                    // A capture the body writes lends the variable mutably.
                    self.push(Op::Access {
                        place,
                        range,
                        access: BorrowAccess::MutableBorrow,
                        through: None,
                    });
                } else {
                    self.borrow_use(place, range, false);
                }
            }
        }
        // The body is its own graph, checked from the state here; its
        // `return`s follow the lambda's parameters.
        let saved = (
            self.body,
            self.block,
            self.exit,
            std::mem::take(&mut self.scopes),
            std::mem::take(&mut self.returnable),
            std::mem::take(&mut self.borrowed_parameters),
            std::mem::take(&mut self.held_to_end),
        );
        let callback = self.callbacks.contains(&key);
        self.lambda_parameters(parameters, callback);
        self.lambdas.push(LambdaFrame {
            captures: captures
                .iter()
                .map(|capture| (capture.declaration, capture.kind))
                .collect(),
            consumes: false,
        });
        self.graph.bodies.push(Body::default());
        let closure = self.graph.bodies.len() - 1;
        self.body = closure;
        self.block = self.new_block();
        self.exit = self.new_block();
        self.block_scope(body);
        self.terminate(Terminator::Goto(self.exit));
        // A scope's threads run until the function that has the scope
        // ends, so the loans the scope keeps last that long (03 §10.01).
        self.block = self.exit;
        for local in std::mem::take(&mut self.held_to_end) {
            self.push(Op::Touch {
                local,
                range: self.range(lambda),
            });
        }
        let frame = self.lambdas.pop().expect("lambda frame exists");
        if frame.consumes {
            self.consuming.insert(key);
        }
        (
            self.body,
            self.block,
            self.exit,
            self.scopes,
            self.returnable,
            self.borrowed_parameters,
            self.held_to_end,
        ) = saved;
        self.push(Op::Closure(closure));
        for (place, range, moving) in moves {
            if sides.ownership {
                self.push(Op::Use {
                    place: place.clone(),
                    range: range.clone(),
                    moving,
                });
            }
            if sides.borrow {
                self.borrow_use(place, range, moving);
            }
        }
    }

    /// The functions passed to a standard collection operation (`Slice.map`,
    /// `Vec.retain`, `Table.sortBy`, …) get references valid only for the
    /// call (02 §07.03 "Callbacks"): a lambda may not return one, and a named
    /// function whose result borrows from its parameters is O0005.
    pub(super) fn mark_callbacks(
        &mut self,
        callee: &Expression,
        arguments: &[&'a Expression],
        sides: Sides,
    ) {
        let ExpressionKind::Field { value, name } = &without_turbofish(callee).kind else {
            return;
        };
        let ExpressionKind::Name(namespace) = &value.kind else {
            return;
        };
        if !crate::project::known(namespace, name).is_some_and(|known| known.calls_back) {
            return;
        }
        // The first argument is the collection; the callback follows.
        for argument in arguments.iter().skip(1) {
            if let ExpressionKind::Lambda { .. } = argument.kind {
                self.callbacks.insert(self.key(argument.id));
                continue;
            }
            let returns_argument = matches!(
                self.ty(argument),
                Some(Type::Function(parameters, result))
                    if crate::typecheck::holds_borrow(result)
                        && parameters.iter().any(crate::typecheck::holds_borrow)
            );
            if returns_argument && sides.borrow {
                self.report(
                    "O0005",
                    "this function returns a borrow of its argument, but the reference a collection operation passes it is valid only for that call",
                    self.range(argument),
                );
            }
        }
    }

    /// A lambda may return a borrow of its single borrowed parameter, as a
    /// function without `from` may (02 §06.01, rule 1); a callback may not.
    pub(super) fn lambda_parameters(&mut self, parameters: &[Parameter], callback: bool) {
        let borrowed: Vec<&Parameter> = parameters
            .iter()
            .filter(|parameter| match &parameter.ty {
                Some(ty) => !ty.references.is_empty(),
                // With no type written, the bound it meets says whether it
                // reads (02 §06.01.06 "Modes").
                None => matches!(
                    self.context.types.local_types.get(&self.key(parameter.id)),
                    Some(Type::Reference { .. })
                ),
            })
            .collect();
        for parameter in &borrowed {
            let key = self.key(parameter.id);
            self.references.insert(
                key,
                Place {
                    declaration: key,
                    declared_at: (self.path.to_owned(), parameter.span.start),
                    name: parameter.name.clone(),
                    projections: Vec::new(),
                },
            );
        }
        // A view the body returns views its one read parameter; a `mut`
        // one beside it (a state the caller lends) does not compete
        // (03 §09.04.03).
        let read: Vec<&Parameter> = borrowed
            .iter()
            .copied()
            .filter(|parameter| {
                !matches!(
                    self.context.types.local_types.get(&self.key(parameter.id)),
                    Some(Type::Reference { mutable: true, .. })
                )
            })
            .collect();
        let candidates = if read.len() == 1 { read } else { borrowed };
        if let ([parameter], false) = (&candidates[..], callback) {
            let index = parameters
                .iter()
                .position(|candidate| candidate.id == parameter.id)
                .unwrap_or_default();
            self.returnable.insert(self.key(parameter.id), index as u32);
        }
    }

    /// Whether the body being lowered may move `place`. A `move` lambda
    /// may move what it captures, once: calling it then moves the closure.
    /// Any other lambda only borrows its captures (O0010).
    pub(super) fn may_move_capture(
        &mut self,
        place: &Place,
        range: &SourceRange,
        report: bool,
    ) -> bool {
        let Some(frame) = self.lambdas.last_mut() else {
            return true;
        };
        match frame.captures.get(&place.declaration) {
            None => true,
            Some(CaptureKind::Move) => {
                frame.consumes = true;
                true
            }
            Some(_) => {
                if report {
                    self.error(
                        "O0010",
                        format!(
                            "a closure that is not `move` cannot move its capture `{}`",
                            place.name
                        ),
                        range.clone(),
                    );
                }
                false
            }
        }
    }

    /// Whether `callee` is a closure that can be called only once.
    pub(super) fn is_consuming_closure(&self, callee: &Expression) -> bool {
        matches!(
            self.ty(callee),
            Some(Type::Closure { lambda, .. }) if self.consuming.contains(lambda)
        )
    }

    /// A returned closure must not borrow: its borrows would outlive the
    /// body that returns it (O0005). That covers a lambda's borrowed
    /// captures, a partial application's borrowed arguments, and the loans
    /// a closure local holds.
    pub(super) fn returned_closure(&mut self, value: &Expression) {
        let borrowed = self.closure_borrows(value);
        if !borrowed.is_empty() {
            self.report(
                "O0005",
                &format!(
                    "a returned closure cannot keep {}; capture by `move` instead",
                    borrowed.join(", ")
                ),
                self.range(value),
            );
        }
    }

    /// A closure passed to an operation that runs it on another thread
    /// (`Thread.spawn`) must not borrow: the thread may outlive this
    /// function (O0005, 03 §10.01).
    pub(super) fn closure_for_a_thread(&mut self, value: &Expression) {
        let borrowed = self.closure_borrows(value);
        // A capture of a parameter the function only borrows can't move
        // in (03 §09.02 "How a closure captures").
        let lent: Vec<String> = match self.ty(value) {
            Some(Type::Closure { lambda, .. }) => self
                .captures(*lambda)
                .iter()
                .filter(|capture| !capture.owned)
                .map(|capture| format!("`{}`", capture.name))
                .filter(|name| borrowed.contains(name))
                .collect(),
            _ => Vec::new(),
        };
        if !lent.is_empty() && lent.len() == borrowed.len() {
            self.report(
                "O0005",
                &format!(
                    "a closure that runs on another thread cannot keep {}: the function only borrows it; take it as a `move` parameter",
                    lent.join(", ")
                ),
                self.range(value),
            );
        } else if !borrowed.is_empty() {
            self.report(
                "O0005",
                &format!(
                    "a closure that runs on another thread cannot keep {}; capture by `move` instead",
                    borrowed.join(", ")
                ),
                self.range(value),
            );
        }
    }

    /// What the closure `value` keeps that borrows: its borrowed captures,
    /// a partial application's borrowed arguments, or the loans a closure
    /// local holds.
    fn closure_borrows(&self, value: &Expression) -> Vec<String> {
        let Some(Type::Closure { lambda, .. }) = self.ty(value) else {
            return Vec::new();
        };
        let captures = self.captures(*lambda);
        let mut borrowed: Vec<String> = captures
            .iter()
            .zip(capture_uses(&captures))
            .filter(|(capture, used)| {
                matches!(
                    capture.kind,
                    CaptureKind::Borrow | CaptureKind::BorrowMutable
                ) || self.reference_local(used).is_some()
            })
            .map(|(capture, _)| format!("`{}`", capture.name))
            .collect();
        if let Some(arguments) = partial_arguments(value) {
            if self.borrowed_receiver(value).is_some() {
                borrowed.push("its borrowed receiver".to_owned());
            }
            borrowed.extend(
                arguments
                    .iter()
                    .filter(|argument| {
                        borrow_operand(argument).is_some() || self.is_reference(argument)
                    })
                    .map(|_| "a borrowed argument".to_owned()),
            );
        }
        if borrowed.is_empty() {
            let holds_loans = self
                .closure_local(value)
                .and_then(|local| self.loans_of.get(&local))
                .is_some_and(|loans| !loans.is_empty());
            if holds_loans {
                borrowed.push("a borrow it holds".to_owned());
            }
        }
        borrowed
    }

    /// Whether `expression` is a boxed callable, `Box<dyn Fn(..)>` or a
    /// box of a closure or function.
    pub(super) fn is_boxed_callable(&self, expression: &Expression) -> bool {
        self.ty(expression)
            .and_then(box_arguments)
            .is_some_and(|arguments| {
                matches!(
                    arguments.first(),
                    Some(Type::Closure { .. } | Type::DynamicFunction { .. } | Type::Function(..))
                )
            })
    }

    /// The captures of the lambda `lambda`, with the type checker's kinds.
    pub(super) fn captures(&self, lambda: NodeKey) -> Vec<Capture> {
        self.context
            .types
            .captures
            .get(&lambda)
            .or_else(|| self.context.project.captures.get(&lambda))
            .cloned()
            .unwrap_or_default()
    }

    /// A closure bound to `owner` holds a loan on each place it borrows,
    /// so the borrow lasts while the closure is used (02 §06.01 rule 5).
    /// What a lambda borrowed for one call lends it: a loan for each
    /// borrowed capture, issued with the call's other loans, and the loans
    /// of each captured reference, kept live until the call.
    pub(super) fn lend_captures(
        &mut self,
        lambda: &Expression,
        pending: &mut Vec<(Place, bool, SourceRange, Option<NodeKey>)>,
        lent: &mut Vec<NodeKey>,
    ) {
        let captures = self.captures(self.key(lambda.id));
        for (capture, used) in captures.iter().zip(capture_uses(&captures)) {
            if let Some(source) = self.reference_local(&used) {
                lent.push(source);
                // Through a `&mut`, the lambda reaches its target the way
                // the capture does, like an argument the call reborrows.
                if let Some(mutable) = self.captured_reborrow(capture, &used) {
                    if let Some((place, through)) = self.target_place(&used) {
                        pending.push((place, mutable, self.range(lambda), through));
                    }
                }
                continue;
            }
            let mutable = match capture.kind {
                CaptureKind::Borrow => false,
                CaptureKind::BorrowMutable => true,
                CaptureKind::Copy | CaptureKind::Move => continue,
            };
            if let Some((place, through)) = self.borrow_place(&used) {
                lent.extend(through);
                pending.push((place, mutable, self.range(lambda), through));
            }
        }
    }

    /// Whether a lambda reborrows the target of a captured `&mut`
    /// reference, and mutably: `None` for a shared reference or a capture
    /// that copies or moves it.
    pub(super) fn captured_reborrow(
        &self,
        capture: &crate::resolver::Capture,
        used: &Expression,
    ) -> Option<bool> {
        if !self.is_mutable_reference(used) {
            return None;
        }
        match capture.kind {
            CaptureKind::Borrow => Some(false),
            CaptureKind::BorrowMutable => Some(true),
            CaptureKind::Copy | CaptureKind::Move => None,
        }
    }

    pub(super) fn hold_captures(&mut self, owner: NodeKey, lambda: &Expression) {
        let captures = self.captures(self.key(lambda.id));
        for (capture, used) in captures.iter().zip(capture_uses(&captures)) {
            if let Some(parameter) = self.borrowed_parameter(&used) {
                self.captured_parameters
                    .entry(owner)
                    .or_default()
                    .insert(parameter);
            }
            if let Some(source) = self.reference_local(&used) {
                // A captured reference, copied, moved or borrowed, lends its
                // own loans (and its parameter, for a returned box). Through a
                // `&mut`, the closure also holds its
                // target the way the capture reaches it.
                self.alias(owner, source);
                if let Some(mutable) = self.captured_reborrow(capture, &used) {
                    if let Some((place, through)) = self.target_place(&used) {
                        self.bind_loan(owner, place, mutable, self.range(&used), through);
                    }
                }
                continue;
            }
            let mutable = match capture.kind {
                CaptureKind::Borrow => false,
                CaptureKind::BorrowMutable => true,
                CaptureKind::Copy | CaptureKind::Move => continue,
            };
            if let Some((place, through)) = self.borrow_place(&used) {
                self.bind_loan(owner, place, mutable, self.range(&used), through);
            }
        }
    }
}
