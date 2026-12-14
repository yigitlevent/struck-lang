//! Calls: arguments, receivers and callees.

use super::super::cfg::{LoanId, Op};
use super::{call_parts, without_turbofish, CfgBuilder, Sides, BORROW, OWNERSHIP};
use crate::ast::{DeclarationKind, UnaryOperator};
use crate::ownership::*;

/// What a call holds while its arguments are lowered.
#[derive(Default)]
struct CallLoans {
    /// The call's own loans, ended after it.
    loans: Vec<LoanId>,
    /// Its mutable loans, activated at the call.
    two_phase: Vec<LoanId>,
    /// The references the call reborrows through: used at the call.
    lent: Vec<NodeKey>,
    /// The arguments' loans, issued together after every operand is read.
    pending: Vec<(Place, bool, SourceRange, Option<NodeKey>)>,
}

impl<'c, 'a> CfgBuilder<'c, 'a> {
    /// Lowers a call. Every `&mut` argument and a `&mut` receiver is a
    /// two-phase borrow (02 §06.01, rule 8): reserved while the arguments are
    /// evaluated, activated at the call. A `&mut` reference passed as an
    /// argument or receiver is reborrowed for the call, not moved.
    pub(super) fn call(
        &mut self,
        call: &'a Expression,
        callee: &'a Expression,
        arguments: &[&'a Expression],
        sides: Sides,
    ) {
        // `f::<T>(x)` calls what `f(x)` calls.
        let callee = without_turbofish(callee);
        if self.partial_is_called_once(callee, arguments) {
            self.consuming.insert(self.key(call.id));
        }
        if sides.ownership {
            self.call_fact(call, callee);
        }
        let mut held = CallLoans::default();
        self.callee(callee, sides, &mut held);
        // Borrowed arguments, and `&mut` references lent to the call: their
        // operands are read against the loans from before the call, then all
        // of the call's loans are issued together.
        let lowered = self.borrowed_arguments(arguments, sides, &mut held);
        for (place, mutable, range, through) in std::mem::take(&mut held.pending) {
            self.reserve(&mut held, place, mutable, range, through);
        }
        self.owned_arguments(callee, arguments, &lowered, sides);
        if sides.ownership {
            self.fn_bound_closures(callee, arguments);
        }
        self.end_call(call, arguments, held);
        if sides.borrow {
            self.store_into_container(callee, arguments);
            self.store_into_receiver(callee, arguments);
            // An argument that runs on another thread (03 §09.02 "Closures
            // that leave their scope").
            for argument in arguments {
                if self
                    .context
                    .types
                    .thread_arguments
                    .contains(&self.key(argument.id))
                {
                    self.closure_for_a_thread(argument);
                }
            }
        }
    }

    /// What `project::KNOWN` lists of the prelude operation `callee`
    /// names (`Thread.spawn`).
    pub(super) fn known_callee(
        &self,
        callee: &Expression,
    ) -> Option<&'static crate::project::Known> {
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return None;
        };
        let prelude = |key: &SymbolKey| key.module == [crate::project::PRELUDE_MODULE];
        match self.context.references.get(&self.key(value.id)) {
            Some(ReferenceTarget::Global(key)) if prelude(key) => {
                crate::project::known(&key.name, name)
            }
            Some(ReferenceTarget::Global(_)) => None,
            // `s.spawn(f)`: the method of the receiver's type.
            _ => {
                let mut ty = self.ty(value);
                while let Some(Type::Reference { target, .. }) = ty {
                    ty = Some(&**target);
                }
                match ty {
                    Some(Type::Named(key, _)) if prelude(key) => {
                        crate::project::known(&key.name, name)
                    }
                    _ => None,
                }
            }
        }
    }

    /// Boxing allocates and a `dyn Fn` call dispatches at run time: two
    /// facts, never implied by each other (03 §09.01).
    fn call_fact(&mut self, call: &'a Expression, callee: &'a Expression) {
        let operation = if self.box_constructor(call).is_some() {
            Some(SafetyOperation::Allocate)
        } else if self.is_dynamic_callee(callee) {
            Some(SafetyOperation::DynamicCall)
        } else {
            None
        };
        if let Some(operation) = operation {
            self.fact(self.range(call), None, operation, None, Vec::new());
        }
    }

    /// Lowers the callee: a method's receiver, a closure or a function.
    fn callee(&mut self, callee: &'a Expression, sides: Sides, held: &mut CallLoans) {
        match &callee.kind {
            ExpressionKind::Field { value, name } => {
                self.receiver(callee, value, name, sides, held)
            }
            // Calling a closure that moves a capture moves the closure.
            ExpressionKind::Name(_) if self.is_consuming_closure(callee) => {
                self.expression(callee, true, sides);
            }
            ExpressionKind::Name(_) => self.expression(
                callee,
                false,
                Sides {
                    ownership: false,
                    ..sides
                },
            ),
            _ => self.expression(callee, false, sides),
        }
    }

    /// Lowers a method call's receiver `value` as the method takes it:
    /// moved, or borrowed for the call.
    fn receiver(
        &mut self,
        callee: &'a Expression,
        value: &'a Expression,
        name: &str,
        sides: Sides,
        held: &mut CallLoans,
    ) {
        let mut mode = self.receiver_mode(value, name);
        // A view of a `Copy` value given to a method that takes `this` by
        // value gives a copy of the value, as an operator does (02 §06.01.06).
        if mode == Some(ReceiverMode::Consume) && self.views_copy(value) {
            mode = Some(ReceiverMode::Shared);
        }
        if sides.ownership {
            self.expression(value, mode == Some(ReceiverMode::Consume), OWNERSHIP);
            if mode != Some(ReceiverMode::Consume) {
                self.temporary(value);
            }
        }
        if sides.borrow {
            self.expression(callee, false, BORROW);
            if let Some((place, through)) = self.target_place(value) {
                if mode == Some(ReceiverMode::Consume) {
                    // The ownership side moves the receiver; the
                    // move must not conflict with a live loan.
                    self.push(Op::Access {
                        place,
                        range: self.range(value),
                        access: BorrowAccess::Move,
                        through,
                    });
                } else if let Some(fields) = self.lent_fields(value, name) {
                    // Only the fields the method uses (02 §06.01.08).
                    let shown = self.context.project.modules[self.module.0 as usize]
                        .source
                        .slice(callee.span)
                        .unwrap_or(name)
                        .to_owned();
                    for (field, mutable, reach) in fields {
                        let verb = if mutable { "writes" } else { "reads" };
                        let through_note = reach
                            .through
                            .as_ref()
                            .map(|method| format!(" (through `{method}`)"))
                            .unwrap_or_default();
                        let note = (
                            format!(
                                "`{shown}` {verb} `{field}`{through_note}, which is borrowed here"
                            ),
                            crate::diagnostic::RelatedLocation {
                                message: format!(
                                    "`{field}` is {} here",
                                    if mutable { "written" } else { "read" }
                                ),
                                range: reach.range,
                            },
                        );
                        let mut part = place.clone();
                        part.projections.push(Projection::Field(field));
                        if through.is_some() {
                            self.reborrow_fact(self.range(value), &part, mutable, through);
                        }
                        self.reserve(held, part, mutable, self.range(value), through);
                        if let Some(loan) = held.loans.last() {
                            self.graph.loans[*loan].note = Some(note);
                        }
                    }
                } else {
                    let mutable = mode == Some(ReceiverMode::Mutable);
                    if through.is_some() {
                        self.reborrow_fact(self.range(value), &place, mutable, through);
                    }
                    self.reserve(held, place, mutable, self.range(value), through);
                }
                held.lent.extend(through);
            } else if call_parts(value).is_some() && self.is_reference(value) {
                // `pass(mut b).take(b)`: the receiver's result
                // keeps its loans until the call, as an argument's.
                let temporary = self.key(value.id);
                self.push(Op::Bind(temporary));
                self.borrow_from_call_result(value, temporary);
                held.lent.push(temporary);
            }
        }
    }

    /// The fields of the receiver `value` a call of its method `name` lends,
    /// each with whether it is lent `mut`; `None` when the call lends the
    /// whole receiver: a method called through a bound or a `dyn` value,
    /// one of another package, one whose list says so, or one whose result
    /// views `this` (02 §06.01.08).
    fn lent_fields(
        &self,
        value: &Expression,
        name: &str,
    ) -> Option<Vec<(String, bool, super::super::method_fields::Reach)>> {
        if self
            .context
            .types
            .bound_receivers
            .contains_key(&self.key(value.id))
        {
            return None;
        }
        let owner = named_type_key(self.ty(value))?;
        let uses = self
            .context
            .method_fields
            .get(&owner.member(name, SymbolKind::Method))?;
        super::super::method_fields::lent_fields(uses)
    }

    /// Reserves a loan of `place` for the call: issued now, and a mutable
    /// one activated at the call (02 §06.01, rule 8).
    fn reserve(
        &mut self,
        held: &mut CallLoans,
        place: Place,
        mutable: bool,
        range: SourceRange,
        through: Option<NodeKey>,
    ) {
        let loan = self.new_loan(place, mutable, range, through);
        self.graph.loans[loan].two_phase = mutable;
        self.push(Op::Borrow(loan));
        held.loans.push(loan);
        if mutable {
            held.two_phase.push(loan);
        }
    }

    /// Lowers the arguments the call borrows or is lent, and leaves their
    /// loans pending. Gives which arguments it lowered.
    fn borrowed_arguments(
        &mut self,
        arguments: &[&'a Expression],
        sides: Sides,
        held: &mut CallLoans,
    ) -> Vec<bool> {
        let mut lowered = vec![false; arguments.len()];
        for (index, &argument) in arguments.iter().enumerate() {
            if sides.ownership {
                self.escaping_box(argument, "passed by value");
            }
            // `&(x) => { … }`: the lambda is made for the call, and the call
            // holds what it borrows, like a borrowed argument.
            if let Some((
                lambda @ Expression {
                    kind: ExpressionKind::Lambda { .. },
                    ..
                },
                _,
            )) = borrow_operand(argument)
            {
                lowered[index] = true;
                self.expression(lambda, false, sides);
                if sides.borrow {
                    self.lend_captures(lambda, &mut held.pending, &mut held.lent);
                }
                continue;
            }
            // A call or stage returning a reference (`touch(pass(p))`): a
            // temporary holds what its result borrows, and the call is lent
            // it, so those loans live until the call, as a reference name's.
            if call_parts(argument).is_some() && self.is_reference(argument) {
                lowered[index] = true;
                self.expression(argument, true, sides);
                if sides.borrow {
                    // The temporary is new each time the call runs: without
                    // its declaration, a loop's next round would keep the
                    // loans of this one alive.
                    let temporary = self.key(argument.id);
                    self.push(Op::Bind(temporary));
                    self.borrow_from_call_result(argument, temporary);
                    held.lent.push(temporary);
                }
                continue;
            }
            let (operand, mutable) = if let Some(borrowed) = borrow_operand(argument) {
                borrowed
            } else if self.is_mutable_reference(argument)
                && matches!(argument.kind, ExpressionKind::Name(_))
            {
                (argument, true)
            } else {
                continue;
            };
            lowered[index] = true;
            let lent_reference = std::ptr::eq(operand, argument);
            if sides.ownership {
                // A lent reference is read, not moved.
                self.expression(argument, !lent_reference, OWNERSHIP);
            }
            if !sides.borrow {
                continue;
            }
            let reached = if lent_reference {
                self.target_place(argument)
            } else {
                self.borrow_place(operand)
            };
            match reached {
                Some((place, through)) => {
                    if !lent_reference {
                        self.expression(operand, false, BORROW);
                    }
                    if through.is_some() {
                        self.reborrow_fact(self.range(argument), &place, mutable, through);
                    }
                    held.lent.extend(through);
                    held.pending
                        .push((place, mutable, self.range(argument), through));
                }
                // A module-level `let` lives for the whole run and is never
                // written: its borrow holds no loan (01 §04.01).
                None if !mutable && self.is_global_value(operand) => {}
                // A value made for the call (`area(Shape.Square { side: 2 })`
                // given to a read parameter) is lent to it alone: no other
                // name reaches it (02 §06.01.06 "Modes").
                None if !mutable && (is_temporary(operand) || self.names_a_variant(operand)) => {
                    self.expression(operand, false, BORROW);
                }
                None => {
                    self.report(
                        "O0004",
                        "borrow target is not a supported local place",
                        self.range(argument),
                    );
                    self.expression(operand, false, BORROW);
                }
            }
        }
        lowered
    }

    /// Lowers the arguments passed by value, after the call's loans are
    /// issued.
    fn owned_arguments(
        &mut self,
        callee: &Expression,
        arguments: &[&'a Expression],
        lowered: &[bool],
        sides: Sides,
    ) {
        for (index, (&argument, lowered)) in
            arguments.iter().zip(lowered.iter().copied()).enumerate()
        {
            if lowered {
                continue;
            }
            if sides.borrow
                && matches!(argument.kind, ExpressionKind::Placeholder)
                && self.is_reference(argument)
            {
                self.placeholder_reference(callee, arguments.len(), index, argument);
                continue;
            }
            // An element of a container of read views (`parts[1]` of a
            // `Slice<str>`) is a read view, copied as a name's is
            // (02 §06.01.07).
            let read_view_place = matches!(
                argument.kind,
                ExpressionKind::Index { .. } | ExpressionKind::Field { .. }
            ) && !self.is_mutable_reference(argument);
            if sides.borrow
                && self.is_reference(argument)
                && !matches!(argument.kind, ExpressionKind::Name(_))
                && !read_view_place
                && !self.is_static_text(argument)
            {
                self.report(
                    "O0004",
                    "reference arguments must be direct borrows or reference names",
                    self.range(argument),
                );
            }
            self.expression(argument, true, sides);
        }
    }

    /// A `$` can't stand for a view parameter: the partial
    /// application would hold the view it is called with. A lambda
    /// borrows it for each call instead (06 §15.04).
    fn placeholder_reference(
        &mut self,
        callee: &Expression,
        count: usize,
        index: usize,
        placeholder: &Expression,
    ) {
        let name = self
            .parameter_name(callee, count, index)
            .unwrap_or_else(|| "value".to_owned());
        // The lambda's parameter is written with its mode (02 §06.01.06).
        let source = |ty: &Type| crate::typecheck::source_type(ty).unwrap_or_default();
        let parameter = match self.ty(placeholder) {
            Some(Type::Reference {
                mutable: true,
                target,
            }) => format!("mut {name}: {}", source(target)),
            Some(ty @ Type::Reference { target, .. }) => {
                let written = source(ty);
                if written.starts_with("View<") {
                    format!("{name}: {}", source(target))
                } else {
                    format!("{name}: {written}")
                }
            }
            Some(ty) => format!("{name}: {}", source(ty)),
            None => name.clone(),
        };
        self.error(
            "O0022",
            format!(
                "`$` can't stand for the view parameter `{name}`; write a lambda: `({parameter}) => {{ … }}`"
            ),
            self.range(placeholder),
        );
    }

    /// The name of parameter `index` of the function or method `callee`
    /// names, when it is called with all `count` of its parameters.
    fn parameter_name(&self, callee: &Expression, count: usize, index: usize) -> Option<String> {
        let ReferenceTarget::Global(key) = self.context.references.get(&self.key(callee.id))?
        else {
            return None;
        };
        let project = self.context.project;
        let mut candidates = Vec::new();
        for module in project
            .modules
            .iter()
            .filter(|m| m.module_path == key.module)
        {
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Function(function) if function.name == key.name => {
                        candidates.push(function);
                    }
                    DeclarationKind::Impl(implementation) => {
                        let Some((owner, member)) = key.split_member() else {
                            continue;
                        };
                        let target = self
                            .context
                            .references
                            .get(&module.key(implementation.target.id));
                        let owns = matches!(
                            target,
                            Some(ReferenceTarget::Global(target)) if target.name == owner
                        );
                        if owns {
                            candidates
                                .extend(implementation.methods.iter().filter(|m| m.name == member));
                        }
                    }
                    _ => {}
                }
            }
        }
        candidates
            .into_iter()
            .find(|function| function.parameters.len() == count)
            .map(|function| function.parameters[index].name.clone())
    }

    /// A generic body may call an `Fn`-bounded value again and again, so
    /// a closure that can be called once can't be passed for one, unless
    /// the operation calls it once (`Thread.spawn`).
    fn fn_bound_closures(&mut self, callee: &Expression, arguments: &[&'a Expression]) {
        if self
            .known_callee(callee)
            .is_some_and(|known| known.calls_once)
        {
            return;
        }
        for argument in arguments {
            if self
                .context
                .types
                .fn_bound_arguments
                .contains(&self.key(argument.id))
                && self.is_consuming_closure(argument)
            {
                self.error(
                    "O0013",
                    "this closure moves a capture, so it can be called only once; an `Fn` bound may call it again",
                    self.range(argument),
                );
            }
        }
    }

    /// The call itself: it uses its reference arguments and the references
    /// it reborrows through, so their loans live until here; then its
    /// two-phase loans become mutable and its own loans end.
    fn end_call(&mut self, call: &'a Expression, arguments: &[&'a Expression], held: CallLoans) {
        let CallLoans {
            loans: call_loans,
            two_phase,
            mut lent,
            ..
        } = held;
        for argument in arguments {
            if let Some(reference) = self.reference_local(argument) {
                lent.push(reference);
            }
            // `&read` lends a closure to the call, and the closure's own
            // loans with it: they live until the call too.
            if let Some((closure, _)) = borrow_operand(argument)
                .and_then(|(operand, mutable)| Some((self.closure_local(operand)?, mutable)))
            {
                lent.push(closure);
            }
        }
        lent.sort();
        lent.dedup();
        // Activate first: a lent reference is still live when the call's
        // mutable borrows start, so `run(r, mut b)` with `r` a view of `b` conflicts.
        if !two_phase.is_empty() {
            self.push(Op::Activate(two_phase));
        }
        for reference in lent {
            self.push(Op::Touch {
                local: reference,
                range: self.range(call),
            });
        }
        if !call_loans.is_empty() {
            self.push(Op::EndLoans {
                loans: call_loans,
                range: self.range(call),
                scope: false,
            });
        }
    }

    /// The receiver of the method call `call` and how the method takes
    /// it, when it borrows it (`this: &Self` or `this: &mut Self`).
    pub(super) fn borrowed_receiver<'e>(
        &self,
        call: &'e Expression,
    ) -> Option<(&'e Expression, ReceiverMode)> {
        let (callee, _) = call_parts(call)?;
        let ExpressionKind::Field { value, name } = &callee.kind else {
            return None;
        };
        match self.receiver_mode(value, name)? {
            mode @ (ReceiverMode::Shared | ReceiverMode::Mutable) => Some((value, mode)),
            ReceiverMode::Consume => None,
        }
    }

    /// Whether the call is a partial application that holds an owned
    /// value: an argument, or a consuming receiver, that is neither `Copy`
    /// nor a reference. Its call passes that value on, so it is called
    /// once and the call moves it (03 §09.01).
    pub(super) fn partial_is_called_once(
        &self,
        callee: &Expression,
        arguments: &[&Expression],
    ) -> bool {
        let placeholder =
            |argument: &&Expression| matches!(argument.kind, ExpressionKind::Placeholder);
        if !arguments.iter().any(placeholder) {
            return false;
        }
        let owned = |value: &Expression| !self.is_copy(value) && !self.is_reference(value);
        let receiver = match &callee.kind {
            ExpressionKind::Field { value, name } => {
                matches!(self.receiver_mode(value, name), Some(ReceiverMode::Consume))
                    && owned(value)
            }
            _ => false,
        };
        receiver
            || arguments
                .iter()
                .any(|argument| !placeholder(argument) && owned(argument))
    }

    /// Whether calling `callee` goes through a `dyn Fn`, a `&dyn Fn` or a
    /// `Box<dyn Fn>`, or is a method of a `dyn Trait`.
    pub(super) fn is_dynamic_callee(&self, callee: &Expression) -> bool {
        if let ExpressionKind::Field { value, .. } = &callee.kind {
            let mut receiver = self.ty(value);
            while let Some(Type::Reference { target, .. }) = receiver {
                receiver = Some(&**target);
            }
            let receiver = match receiver {
                Some(Type::Named(key, arguments))
                    if crate::typecheck::is_box(key) && !arguments.is_empty() =>
                {
                    arguments.first()
                }
                other => other,
            };
            if matches!(receiver, Some(Type::DynamicTrait { .. })) {
                return true;
            }
        }
        let mut ty = self.ty(callee);
        if let Some(Type::Reference { target, .. }) = ty {
            ty = Some(target);
        }
        match ty {
            Some(Type::DynamicFunction { .. }) => true,
            Some(Type::Named(key, arguments)) if crate::typecheck::is_box(key) => {
                matches!(arguments.first(), Some(Type::DynamicFunction { .. }))
            }
            _ => false,
        }
    }

    /// The borrowed parameter `expression` names, if any.
    pub(super) fn borrowed_parameter(&self, expression: &Expression) -> Option<NodeKey> {
        let declaration = self.local(expression)?.declaration;
        self.borrowed_parameters
            .contains_key(&declaration)
            .then_some(declaration)
    }
}

/// A value made by the expression itself, not a place that names one: a
/// literal, a call, or an operator's result (`-x`, `a + b`).
pub(super) fn is_temporary(expression: &Expression) -> bool {
    match &expression.kind {
        // `-x`, `+x` and `!x` make a new value (02 §06.01.06 "Lending at a
        // call").
        ExpressionKind::Unary {
            operator: UnaryOperator::Negative | UnaryOperator::Positive | UnaryOperator::Not,
            ..
        } => true,
        ExpressionKind::Name(_)
        | ExpressionKind::Field { .. }
        | ExpressionKind::Index { .. }
        | ExpressionKind::Unary { .. }
        | ExpressionKind::Placeholder => false,
        _ => true,
    }
}
