use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::resolver::{ReferenceTarget, ResolvedModule};

use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn is_mutable_place(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> bool {
        self.place_write_problem(module, expression).is_none()
    }

    /// Why `expression` can't be written through, or `None` if it can.
    ///
    /// A place is writable if it is a mutable binding, or if a step
    /// dereferences a `&mut` reference (explicitly or automatically) and no
    /// later step goes through a `&` reference. Steps are checked from the
    /// outermost inward, so the first reference met is the latest one.
    pub(crate) fn place_write_problem(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Name(name) => {
                let mutable = match self.references.get(&module.key(expression.id)) {
                    Some(ReferenceTarget::Local { node, .. }) => self
                        .state
                        .local_mutability
                        .get(node)
                        .copied()
                        .unwrap_or(false),
                    Some(ReferenceTarget::Global(key)) => self
                        .declarations
                        .global_mutability
                        .get(key)
                        .copied()
                        .unwrap_or(false),
                    Some(ReferenceTarget::GlobalVariant(_, _)) | None => false,
                };
                (!mutable).then(|| format!("`{name}` is not declared `mut`"))
            }
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                let field = match &expression.kind {
                    ExpressionKind::Field { name, .. } => Some(name.as_str()),
                    _ => None,
                };
                // `g[i] = v` calls `IndexMut.indexMut` on a user type.
                if matches!(expression.kind, ExpressionKind::Index { .. }) {
                    let problem = self
                        .output
                        .expression_types
                        .get(&module.key(value.id))
                        .and_then(|ty| self.index_write_problem(ty));
                    if problem.is_some() {
                        return problem;
                    }
                }
                match self.pointer_mutability(module, value, field) {
                    Some(true) => None,
                    Some(false) => Some(self.shared_reference(module, value)),
                    None => self.place_write_problem(module, value),
                }
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } => match self.reference_mutability(module, operand) {
                Some(true) => None,
                Some(false) => Some(self.shared_reference(module, operand)),
                // A box's value is writable when the box is; an `Rc`'s
                // is shared (02 §06.04).
                None => match self.read_through_expression(module, operand) {
                    Some(true) => self.place_write_problem(module, operand),
                    Some(false) => Some(self.shared_reference(module, operand)),
                    None => Some("only a reference can be dereferenced".to_owned()),
                },
            },
            _ => Some("the target is not a place".to_owned()),
        }
    }

    /// How the impl method `name` of `receiver`'s type takes `this`.
    pub(crate) fn impl_receiver_mode(&self, receiver: &Type, name: &str) -> Option<ReceiverMode> {
        let owner = method_owner_for(receiver, name, &|key, name| self.has_method(key, name))?;
        self.declarations
            .method_receivers
            .get(&owner.into_member(name, crate::resolver::SymbolKind::Method))
            .copied()
    }

    /// Whether `receiver.name(…)` on a `String` runs the `this` method
    /// `name` of `str`: `String` has no `this` method of that name, and
    /// the `String` is read as its text (02 §07.06.15).
    pub(crate) fn reaches_text_method(&self, receiver: &Type, name: &str) -> bool {
        matches!(receiver, Type::Named(key, _) if is_prelude_type(key, "String"))
            && self.impl_receiver_mode(receiver, name).is_none()
            && self.impl_receiver_mode(&Type::Str, name).is_some()
    }

    /// Reports `r.unit()` where `unit` takes no `this` (T0099, 06 §15.06
    /// "The declaration decides the call form"); the repair writes the type in place of the
    /// receiver, proven when dropping the receiver drops nothing it runs.
    pub(crate) fn check_receiver_taken(
        &mut self,
        module_index: usize,
        value: &Expression,
        receiver: &Type,
        name: &str,
    ) {
        if self.impl_receiver_mode(receiver, name).is_some() {
            return;
        }
        let Type::Named(key, _) = receiver else {
            return;
        };
        let module = &self.project.modules[module_index];
        let range = module.source.range(value.span);
        let mut diagnostic = Diagnostic::error(
            "T0099",
            format!(
                "`{name}` takes no `this`: call it through its type, `{}.{name}(…)`",
                key.name
            ),
            range.clone(),
        );
        let certainty = if matches!(value.kind, ExpressionKind::Name(_)) {
            RepairCertainty::Proven
        } else {
            RepairCertainty::Suggested
        };
        diagnostic.repairs.push(Repair {
            label: format!("write `{}.{name}`", key.name),
            certainty,
            edits: vec![TextEdit {
                range,
                replacement: key.name.clone(),
            }],
        });
        self.output.diagnostics.push(diagnostic);
    }

    /// Reports a `mut this` call on a receiver that can't be written.
    /// A temporary (a call's result) may be borrowed mutably; a place must
    /// be a `mut` binding or reached through a `&mut` reference.
    pub(crate) fn check_mutable_receiver(
        &mut self,
        module_index: usize,
        value: &Expression,
        name: &str,
    ) {
        if self.report_key_column_write(module_index, value) {
            return;
        }
        let facts = self.receiver_facts(module_index, value);
        self.report_mutable_receiver(&facts, name);
    }

    /// What [`Self::report_mutable_receiver`] needs about `value`, taken
    /// while the expression is at hand; its type may be fixed later.
    pub(crate) fn receiver_facts(&self, module_index: usize, value: &Expression) -> ReceiverFacts {
        let module = &self.project.modules[module_index];
        let place_problem = match value.kind {
            ExpressionKind::Name(_)
            | ExpressionKind::Field { .. }
            | ExpressionKind::Index { .. }
            | ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                ..
            } => self.place_write_problem(module, value),
            _ => None,
        };
        ReceiverFacts {
            node: module.key(value.id),
            range: module.source.range(value.span),
            shared: self.shared_reference(module, value),
            place_problem,
        }
    }

    /// T0073 when a `mut this` method's receiver can't be borrowed
    /// mutably: a shared reference, or a place that can't be written.
    pub(crate) fn report_mutable_receiver(&mut self, facts: &ReceiverFacts, name: &str) {
        // A direct `drop` call is already O0009.
        if name == "drop" {
            return;
        }
        let reference = self
            .output
            .expression_types
            .get(&facts.node)
            .and_then(|ty| {
                reference_through_boxes(self.resolve_type(ty), &|key| self.has_method(key, name))
            });
        let problem = match reference {
            Some(true) => None,
            Some(false) => Some(facts.shared.clone()),
            None => facts.place_problem.clone(),
        };
        if let Some(problem) = problem {
            self.error(
                "T0073",
                format!("`{name}` takes `mut this`, but {problem}"),
                facts.range.clone(),
            );
        }
    }

    /// `Some(mutable)` if `expression` has a reference type.
    fn reference_mutability(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> Option<bool> {
        let ty = self
            .output
            .expression_types
            .get(&module.key(expression.id))?;
        match self.resolve_type(ty) {
            Type::Reference { mutable, .. } => Some(mutable),
            _ => None,
        }
    }

    /// `Some(mutable)` if `expression` reaches its target through a
    /// reference: its own type, or one held in a box it is followed through.
    /// A type that has the field `field` itself keeps it.
    fn pointer_mutability(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
        field: Option<&str>,
    ) -> Option<bool> {
        let ty = self
            .output
            .expression_types
            .get(&module.key(expression.id))?;
        let keeps = |key: &SymbolKey| field.is_some_and(|name| self.has_field(key, name));
        reference_through_boxes(self.resolve_type(ty), &keeps)
    }

    fn shared_reference(&self, module: &ResolvedModule, expression: &Expression) -> String {
        let text = module.source.slice(expression.span).unwrap_or("the value");
        let ty = self
            .output
            .expression_types
            .get(&module.key(expression.id))
            .map(|ty| self.resolve_type(ty));
        if ty.is_some_and(|ty| shares(unwrap_reference_type(ty), &|_| false)) {
            return format!(
                "`{text}` shares its value with its other owners; use `Rc.getMut` or a `RefCell` to change it"
            );
        }
        format!("`{text}` is a shared reference")
    }

    /// Whether `expression` is a place in a module-level `let` that is not
    /// `mut`: `greeting`, `config.name`. A shared borrow may take it (01
    /// §04.01); a `let mut` global is read and written by threads, so it
    /// isn't one.
    /// Whether `expression` is a place in a global, and whether that global
    /// is `let mut`: `None` for any other expression.
    pub(crate) fn global_place_mutability(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> Option<bool> {
        match &expression.kind {
            ExpressionKind::Name(_) => match self.references.get(&module.key(expression.id)) {
                Some(ReferenceTarget::Global(key)) => {
                    self.declarations.global_mutability.get(key).copied()
                }
                _ => None,
            },
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                self.global_place_mutability(module, value)
            }
            _ => None,
        }
    }

    pub(crate) fn is_immutable_global_place(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> bool {
        match &expression.kind {
            ExpressionKind::Name(_) => match self.references.get(&module.key(expression.id)) {
                Some(ReferenceTarget::Global(key)) => self
                    .declarations
                    .global_mutability
                    .get(key)
                    .is_some_and(|mutable| !mutable),
                _ => false,
            },
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                self.is_immutable_global_place(module, value)
            }
            _ => false,
        }
    }

    pub(crate) fn is_local_place(&self, module: &ResolvedModule, expression: &Expression) -> bool {
        match &expression.kind {
            ExpressionKind::Name(_) => matches!(
                self.references.get(&module.key(expression.id)),
                Some(ReferenceTarget::Local { .. })
            ),
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                self.is_local_place(module, value)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Dereference,
                operand,
            } => self.is_local_place(module, operand),
            _ => false,
        }
    }
}

impl ReceiverFacts {
    pub(crate) fn node(&self) -> NodeKey {
        self.node
    }
}

/// A method receiver's facts for the `mut this` check.
pub(crate) struct ReceiverFacts {
    node: NodeKey,
    range: SourceRange,
    /// The message for a receiver that is a shared reference.
    shared: String,
    /// Why the receiver can't be written, if it is a place.
    place_problem: Option<String>,
}

impl TypeChecker<'_> {
    /// `Some(writable)` when `expression` is a type that reads through to
    /// its value, a `Box` or an `Rc` (02 §06.04).
    pub(crate) fn read_through_expression(
        &self,
        module: &ResolvedModule,
        expression: &Expression,
    ) -> Option<bool> {
        let ty = self
            .output
            .expression_types
            .get(&module.key(expression.id))?;
        match self.resolve_type(ty) {
            Type::Named(key, _) => read_through(&key),
            _ => None,
        }
    }
}

/// The mutability of the reference `ty` is, or that the boxes `ty` is
/// followed through hold (02 §06.02): `None` when no reference is reached.
/// A type `keeps` names has the member itself, so it isn't followed.
fn reference_through_boxes(mut ty: Type, keeps: &dyn Fn(&SymbolKey) -> bool) -> Option<bool> {
    loop {
        match ty {
            Type::Reference { mutable, target } => {
                return Some(mutable && !shares(*target, keeps));
            }
            // A row view reaches its fields as a reference would (02 §07.02).
            Type::Named(key, _) if is_prelude_type(&key, "Row") => return Some(false),
            Type::Named(key, _) if is_prelude_type(&key, "RowMut") => return Some(true),
            Type::Named(key, mut arguments) if !arguments.is_empty() && !keeps(&key) => {
                match read_through(&key) {
                    Some(true) => ty = arguments.swap_remove(0),
                    // An `Rc`'s value is shared, as through `&T` (02 §06.04).
                    Some(false) => return Some(false),
                    None => return None,
                }
            }
            _ => return None,
        }
    }
}

/// Whether `ty`, followed through its boxes, is an `Rc`, whose value is
/// shared (02 §06.04).
fn shares(mut ty: Type, keeps: &dyn Fn(&SymbolKey) -> bool) -> bool {
    loop {
        match ty {
            Type::Named(key, mut arguments) if !arguments.is_empty() && !keeps(&key) => {
                match read_through(&key) {
                    Some(true) => ty = arguments.swap_remove(0),
                    Some(false) => return true,
                    None => return false,
                }
            }
            _ => return false,
        }
    }
}
