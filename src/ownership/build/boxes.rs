//! Boxes: constructors, the borrows a box holds, and boxes that escape.

use super::{
    branch_values, call_parts, holds_arena, partial_arguments, without_turbofish, CfgBuilder,
};
use crate::ownership::*;
use crate::resolver::CaptureKind;
use std::collections::BTreeSet;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    /// The argument of a `Box.new(value)` call.
    pub(super) fn box_new_argument<'e>(
        &self,
        expression: &'e Expression,
    ) -> Option<&'e Expression> {
        match self.box_constructor(expression)? {
            ("new" | "tryNew", arguments) if arguments.len() == 1 => Some(arguments[0]),
            _ => None,
        }
    }

    /// A call of a box constructor (`new`, `newIn`, `tryNew`, `tryNewIn`):
    /// its name and arguments.
    pub(super) fn box_constructor<'e>(
        &self,
        expression: &'e Expression,
    ) -> Option<(&'e str, Vec<&'e Expression>)> {
        let (callee, arguments) = call_parts(expression)?;
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return None;
        };
        let names_box = matches!(
            self.context.references.get(&self.key(value.id)),
            Some(ReferenceTarget::Global(key)) if crate::typecheck::is_box(key)
        );
        (names_box && crate::typecheck::is_box_constructor_name(name))
            .then_some((name.as_str(), arguments))
    }

    /// The value and the allocator of a `Box.newIn(value, &arena)` or
    /// `Box.tryNewIn` call, or the allocator of a `Vec.newIn(&arena)`,
    /// `String.newIn(&arena)` or `Table.newIn(&arena)`: the result borrows
    /// the allocator (02 §06.03).
    pub(super) fn box_in_arguments<'e>(
        &self,
        expression: &'e Expression,
    ) -> Option<(Option<&'e Expression>, &'e Expression)> {
        if let Some(("newIn" | "tryNewIn", arguments)) = self.box_constructor(expression) {
            return (arguments.len() == 2).then(|| (Some(arguments[0]), arguments[1]));
        }
        let (callee, arguments) = call_parts(expression)?;
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return None;
        };
        let names_collection = matches!(
            self.context.references.get(&self.key(value.id)),
            Some(ReferenceTarget::Global(key))
                if ["Vec", "String", "Table"]
                    .iter()
                    .any(|name| crate::typecheck::is_prelude_type(key, name))
        );
        match arguments.as_slice() {
            [allocator] if names_collection && name == "newIn" => Some((None, allocator)),
            _ => None,
        }
    }

    /// Whether `expression` is a box in an `Arena`, or the `Result` that
    /// `Box.tryNewIn` gives: it keeps the borrow of its arena.
    pub(super) fn is_arena_box(&self, expression: &Expression) -> bool {
        self.ty(expression).is_some_and(holds_arena)
    }

    /// Whether `expression` is a box that may keep borrows: a boxed
    /// callable, or a box in an `Arena`.
    pub(super) fn is_borrowing_box(&self, expression: &Expression) -> bool {
        self.is_boxed_callable(expression) || self.is_arena_box(expression)
    }

    /// How a message names the borrowing box `value`, and what to do instead.
    pub(super) fn box_words(&self, value: &Expression) -> (&'static str, &'static str) {
        match self.ty(value) {
            _ if self.is_boxed_callable(value) => ("`Box<dyn Fn>`", "; capture by `move` instead"),
            Some(Type::Named(key, _)) if crate::typecheck::is_prelude_type(key, "Vec") => {
                ("`Vec` in an `Arena`", "")
            }
            Some(Type::Named(key, _)) if crate::typecheck::is_prelude_type(key, "String") => {
                ("`String` in an `Arena`", "")
            }
            _ => ("box in an `Arena`", ""),
        }
    }

    /// A returned `Box<dyn Fn>` may keep borrows only of parameters (02
    /// §06.01 rule 5): a borrowed local is O0005.
    pub(super) fn returned_box(&mut self, value: &Expression) {
        if !self.is_borrowing_box(value) {
            return;
        }
        let (locals, parameters) = self.box_borrows(value);
        if !locals.is_empty() {
            let (kind, instead) = self.box_words(value);
            self.report(
                "O0005",
                &format!(
                    "a returned {kind} cannot keep {}{instead}",
                    locals.join(", ")
                ),
                self.range(value),
            );
        }
        self.used_sources.extend(
            parameters
                .iter()
                .copied()
                .filter(|parameter| self.returnable.contains_key(parameter)),
        );
    }

    /// A `Box<dyn Fn>` that keeps a borrow may be bound, called, borrowed
    /// or returned `from` its sources, but not stored in a record or
    /// passed by value, where nothing tracks the borrow (02 §06.01 rule 5).
    pub(super) fn escaping_box(&mut self, value: &Expression, into: &str) {
        if !self.is_borrowing_box(value) {
            return;
        }
        let (mut kept, parameters) = self.box_borrows(value);
        kept.extend(
            parameters
                .iter()
                .filter_map(|parameter| self.borrowed_parameters.get(parameter))
                .map(|name| format!("`{name}`")),
        );
        if !kept.is_empty() {
            let (kind, instead) = self.box_words(value);
            self.report(
                "O0005",
                &format!(
                    "a {kind} that keeps {} cannot be {into}{instead}",
                    kept.join(", ")
                ),
                self.range(value),
            );
        }
    }

    /// What a boxed callable keeps: descriptions of the borrows of locals,
    /// and the borrowed parameters it captures.
    pub(super) fn box_borrows(&self, value: &Expression) -> (Vec<String>, BTreeSet<NodeKey>) {
        let mut locals: Vec<String> = Vec::new();
        let mut parameters: BTreeSet<NodeKey> = BTreeSet::new();
        self.collect_box_borrows(value, &mut locals, &mut parameters);
        locals.dedup();
        (locals, parameters)
    }

    pub(super) fn collect_box_borrows(
        &self,
        value: &Expression,
        locals: &mut Vec<String>,
        parameters: &mut BTreeSet<NodeKey>,
    ) {
        // A borrow `lender` passes on: a borrowed parameter, or a borrow
        // of something else.
        let mut lent =
            |lender: &Expression, locals: &mut Vec<String>| match self.reference_local(lender) {
                Some(source) if self.borrowed_parameters.contains_key(&source) => {
                    parameters.insert(source);
                }
                _ if borrow_operand(lender).is_some() || self.is_reference(lender) => {
                    locals.push("a borrowed argument".to_owned());
                }
                _ => {}
            };
        if let Some(argument) = self.box_new_argument(value) {
            self.collect_box_borrows(argument, locals, parameters);
            return;
        }
        if let Some((boxed, allocator)) = self.box_in_arguments(value) {
            // `&arena` of a local names it; a reference passed on is lent.
            match borrow_operand(allocator).and_then(|(operand, _)| self.place(operand)) {
                Some(place) if !self.borrowed_parameters.contains_key(&place.declaration) => {
                    locals.push(format!("a borrow of `{}`", place.name));
                }
                _ => lent(allocator, locals),
            }
            if let Some(boxed) = boxed {
                self.collect_box_borrows(boxed, locals, parameters);
            }
            return;
        }
        // Either branch may be the value.
        if let Some(branches) = branch_values(value) {
            for branch in branches {
                self.collect_box_borrows(branch, locals, parameters);
            }
            return;
        }
        match &value.kind {
            ExpressionKind::Lambda { .. } => {
                let captures = self.captures(self.key(value.id));
                for (capture, used) in captures.iter().zip(capture_uses(&captures)) {
                    // `this` reads as its target, not as a reference.
                    let parameter = self
                        .borrowed_parameter(&used)
                        .or_else(|| self.reference_local(&used));
                    match parameter {
                        Some(source) if self.borrowed_parameters.contains_key(&source) => {
                            parameters.insert(source);
                        }
                        Some(_) => locals.push(format!("`{}`", capture.name)),
                        None if matches!(
                            capture.kind,
                            CaptureKind::Borrow | CaptureKind::BorrowMutable
                        ) =>
                        {
                            locals.push(format!("`{}`", capture.name));
                        }
                        // A closure or box moved or copied in keeps what
                        // it holds.
                        None => self.collect_box_borrows(&used, locals, parameters),
                    }
                }
            }
            _ if partial_arguments(value).is_some() => {
                if self.borrowed_receiver(value).is_some() {
                    locals.push("its borrowed receiver".to_owned());
                }
                for argument in partial_arguments(value).unwrap_or_default() {
                    lent(argument, locals);
                }
            }
            // A call returning a box keeps what its result is declared
            // `from`; an unknown callee may keep any borrowed argument.
            _ if call_parts(value).is_some() && self.is_borrowing_box(value) => {
                let (callee, arguments) = call_parts(value).unwrap_or((value, Vec::new()));
                let callee = without_turbofish(callee);
                let (receiver, mode, sources) = self.call_sources(callee);
                let offset = usize::from(mode.is_some());
                let lenders: Vec<&Expression> = match sources {
                    Some(sources) => sources
                        .into_iter()
                        .filter_map(|index| {
                            if index >= offset {
                                return arguments.get(index - offset).copied();
                            }
                            // A receiver that isn't a reference is a
                            // place the method borrows.
                            let receiver = receiver?;
                            if self.is_reference(receiver) {
                                Some(receiver)
                            } else {
                                locals.push("its borrowed receiver".to_owned());
                                None
                            }
                        })
                        .collect(),
                    None => arguments,
                };
                for lender in lenders {
                    lent(lender, locals);
                }
            }
            _ => {
                if let Some(local) = self.closure_local(value) {
                    if let Some(held) = self.captured_parameters.get(&local) {
                        parameters.extend(held.iter().copied());
                    }
                    // A loan on a borrowed parameter's target, or taken
                    // through it, is that parameter's borrow, counted above.
                    let holds_local = self.loans_of.get(&local).is_some_and(|loans| {
                        loans.iter().any(|loan| {
                            let loan = &self.graph.loans[*loan];
                            !self
                                .borrowed_parameters
                                .contains_key(&loan.place.declaration)
                                && !loan.through.is_some_and(|through| {
                                    self.borrowed_parameters.contains_key(&through)
                                })
                        })
                    });
                    if holds_local {
                        locals.push("a borrow it holds".to_owned());
                    }
                }
            }
        }
    }
}
