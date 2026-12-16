//! A function's body, its `from` clause, and what it returns.

use super::super::cfg::{Body, LoanId, Op, Terminator};
use super::{branch_values, call_parts, CfgBuilder, ReturnedLocal, BOTH};
use crate::ownership::*;

impl<'c, 'a> CfgBuilder<'c, 'a> {
    // ---- functions and blocks ----

    pub(super) fn function(&mut self, function: &'a Function, has_receiver: bool) {
        self.graph.bodies.push(Body::default());
        self.body = self.graph.bodies.len() - 1;
        self.block = self.new_block();
        self.exit = self.new_block();
        let path = self.path;
        let declared_receiver = function.declared_receiver().is_some();
        let receiver_place = Place {
            declaration: self.key(receiver_node(function)),
            declared_at: (path.to_owned(), function.span.start),
            name: "this".to_owned(),
            projections: Vec::new(),
        };
        if has_receiver {
            let operation = match function.declared_receiver() {
                Some(ReceiverMode::Mutable) => SafetyOperation::BorrowMutable,
                Some(ReceiverMode::Consume) => SafetyOperation::Initialize,
                _ => SafetyOperation::BorrowShared,
            };
            let range = span_range(path, function.span);
            self.fact(
                range.clone(),
                Some(&receiver_place),
                operation,
                Some(LifetimeRegion::Parameter { index: 0 }),
                Vec::new(),
            );
            let movable = function.declared_receiver() == Some(ReceiverMode::Consume);
            self.receiver = Some((receiver_place.clone(), range, movable));
        }
        self.borrowed_parameters = (0..function.parameters.len())
            .filter(|index| is_borrowed_parameter(function, *index))
            .map(|index| {
                let parameter = &function.parameters[index];
                (self.key(parameter.id), parameter.name.clone())
            })
            .collect();
        // A parameter's index in the lifetime regions counts an implicit
        // receiver.
        let region = |index: usize| {
            if declared_receiver {
                index as u32
            } else {
                index as u32 + u32::from(has_receiver)
            }
        };
        for index in result_sources(function) {
            let parameter = &function.parameters[index];
            self.returnable
                .insert(self.key(parameter.id), region(index));
        }
        let mut parameters = Vec::new();
        for (index, parameter) in function.parameters.iter().enumerate() {
            // A borrowed parameter's target is the parameter itself; one
            // that only holds views (`Option<View<P>>`) is a value.
            let value = parameter
                .ty
                .as_ref()
                .is_some_and(|ty| ty.references.is_empty());
            if is_borrowed_parameter(function, index) && !value {
                let place = if declared_receiver && index == 0 {
                    receiver_place.clone()
                } else {
                    Place {
                        declaration: self.key(parameter.id),
                        declared_at: (path.to_owned(), parameter.span.start),
                        name: parameter.name.clone(),
                        projections: Vec::new(),
                    }
                };
                self.references.insert(place.declaration, place);
            }
            if declared_receiver && index == 0 {
                parameters.push((receiver_place.clone(), parameter));
                continue;
            }
            let place = Place {
                declaration: self.key(parameter.id),
                declared_at: (path.to_owned(), parameter.span.start),
                name: parameter.name.clone(),
                projections: Vec::new(),
            };
            let lifetime = parameter.ty.as_ref().and_then(|ty| {
                (!ty.references.is_empty()).then_some(LifetimeRegion::Parameter {
                    index: region(index),
                })
            });
            self.fact(
                span_range(path, parameter.span),
                Some(&place),
                SafetyOperation::Initialize,
                lifetime,
                Vec::new(),
            );
            parameters.push((place, parameter));
        }
        if let Some(body) = &function.body {
            self.block_scope(body);
        }
        self.terminate(Terminator::Goto(self.exit));
        // Deterministic teardown: parameters are destroyed in reverse
        // initialization order after the locals of the body are. A consuming
        // receiver is an owned local and is destroyed the same way unless its
        // value was moved into a helper.
        self.block = self.exit;
        for (index, (place, parameter)) in parameters.into_iter().enumerate().rev() {
            let ty = if declared_receiver && index == 0 {
                // The checker's type of `this` carries a generic impl's
                // arguments (`Holder<T>`), so its fields are torn down as `T`.
                (function.declared_receiver() == Some(ReceiverMode::Consume))
                    .then(|| {
                        self.context
                            .types
                            .local_types
                            .get(&self.key(parameter.id))
                            .filter(|ty| matches!(ty, Type::Named(..)))
                            .cloned()
                            .or_else(|| {
                                self.consuming_receiver_type(&function.name)
                                    .map(|key| Type::Named(key, Vec::new()))
                            })
                    })
                    .flatten()
            } else {
                // `Self`, or no type in an `.sr` impl (`let add(this,
                // other)`), is the checker's type, as the `.srd` gives it.
                parameter
                    .ty
                    .as_ref()
                    .and_then(|ty| self.context.written_type(self.module, ty))
                    .or_else(|| {
                        let ty = self.context.types.local_types.get(&self.key(parameter.id));
                        ty.filter(|ty| matches!(ty, Type::Named(..))).cloned()
                    })
            };
            self.push(Op::Drop {
                place,
                range: span_range(path, parameter.span),
                ty,
            });
        }
        self.terminate(Terminator::Return);
    }

    /// The receiver type of a `this: Self` (consuming) method.
    pub(super) fn consuming_receiver_type(&self, method_name: &str) -> Option<SymbolKey> {
        self.context
            .receiver_modes
            .iter()
            .find(|((target, name), mode)| {
                name == method_name
                    && **mode == ReceiverMode::Consume
                    && target.module.as_slice() == self.module_path
            })
            .map(|((target, _), _)| target.clone())
    }

    pub(super) fn return_statement(&mut self, value: Option<&'a Expression>) {
        if let Some(value) = value {
            if self.is_reference(value) {
                self.returned_reference(value);
            } else {
                self.returned_container(value);
            }
            self.returned_closure(value);
            self.returned_sequence_functions(value);
            self.expression(value, true, BOTH);
            self.returned_box(value);
        }
        // Leaving the function ends every enclosing scope.
        for scope in self.scopes.clone().iter().rev() {
            self.exit_scope(scope);
        }
        self.terminate(Terminator::Goto(self.exit));
        // Code after `return` is unreachable: it lowers into a block with no
        // predecessor, which is never checked.
        self.block = self.new_block();
    }

    /// A call of type `never` (`panic(…)`) aborts (03 §09.05): its path ends
    /// there without ending any scope, so no destructor runs. What follows
    /// lowers into a block with no predecessor.
    pub(super) fn diverge(&mut self, call: &Expression) {
        if self.ty(call) == Some(&Type::Never) {
            self.terminate(Terminator::Return);
            self.block = self.new_block();
        }
    }

    /// A path that may leave the function here, as `try` does: it ends every
    /// enclosing scope; the other path continues in a new block.
    pub(super) fn early_return(&mut self) {
        let leave = self.new_block();
        let stay = self.new_block();
        self.terminate(Terminator::Branch(vec![leave, stay]));
        self.block = leave;
        for scope in self.scopes.clone().iter().rev() {
            self.exit_scope(scope);
        }
        self.terminate(Terminator::Goto(self.exit));
        self.block = stay;
    }

    /// A returned borrow must come from a parameter the result is declared
    /// `from` (or the single borrowed parameter): the parameter itself, or a
    /// borrow of something reached through it, such as `&t.health`
    /// (02 §06.01, rules 1, 2 and 4).
    pub(super) fn returned_reference(&mut self, value: &Expression) {
        // An `if` or a `match` returns one of its branches:
        // each must qualify, but one that never ends (`panic`) gives none.
        if let Some(branches) = branch_values(value) {
            for branch in branches {
                if !self.never_ends(branch) {
                    self.returned_reference(branch);
                }
            }
            return;
        }
        // `Keyword.toText(k)` returns static text (06 §15.05.01 "Text").
        if self.is_static_text(value) {
            return;
        }
        // A call's result is returnable when everything it borrows from is
        // (02 §06.01): the arguments its `from` clause names, its receiver,
        // or, for a callee without one, its single borrowed argument.
        if let Some((callee, arguments)) = call_parts(value) {
            let (receiver, mode, sources) = self.call_sources(callee);
            // A callee whose returns view none of its parameters returns
            // static text (02 §06.01.01 rule 1).
            if sources.as_ref().is_some_and(Vec::is_empty) {
                return;
            }
            let lenders: Vec<&Expression> = match sources {
                Some(sources) => {
                    let offset = usize::from(mode.is_some());
                    sources
                        .into_iter()
                        .filter_map(|index| {
                            if index < offset {
                                receiver
                            } else {
                                arguments.get(index - offset).copied()
                            }
                        })
                        .collect()
                }
                None => match (receiver, mode) {
                    (Some(receiver), Some(ReceiverMode::Shared | ReceiverMode::Mutable)) => {
                        vec![receiver]
                    }
                    _ => arguments
                        .iter()
                        .copied()
                        .filter(|argument| self.is_reference(argument))
                        .collect(),
                },
            };
            if lenders.is_empty() {
                self.report("O0005", RETURNED_VIEW, self.range(value));
            }
            for lender in lenders {
                self.returned_reference(lender);
            }
            return;
        }
        // A string literal borrows static text: nothing local (02 §07.03).
        if self.is_static_text(value)
            || self
                .local(value)
                .is_some_and(|place| self.static_text.contains(&place.declaration))
        {
            return;
        }
        // A view of a global holds no loan: the global lives for the whole
        // run (01 §04.01).
        let viewed = borrow_operand(value).map_or(value, |(operand, _)| operand);
        if self.is_global_value(viewed) {
            return;
        }
        let reached = match borrow_operand(value) {
            Some((operand, _)) => self.borrow_place(operand),
            None => self.borrow_place(value),
        };
        // The local a borrow of `entry.name` is rooted at: a `for` item or
        // another local view, whose loans say what it views (02 §06.01.01
        // rule 1).
        let root = reached
            .as_ref()
            .map(|(place, via)| via.unwrap_or(place.declaration));
        let returned = reached.and_then(|(place, via)| {
            // A borrow through a parameter is rooted at the parameter.
            let source = via.unwrap_or(place.declaration);
            (source == place.declaration)
                .then(|| self.returnable.get(&source).map(|index| (place, *index)))
                .flatten()
        });
        // `return r;` of a local reference (`let r = a;`, `Some { value:
        // r }` of a parameter): what `r` may hold is known only once
        // the whole function is lowered, loops included.
        if returned.is_none() {
            if let Some(local) = self
                .local(value)
                .map(|place| place.declaration)
                .or(root)
                .filter(|local| !self.borrowed_parameters.contains_key(local))
            {
                self.defer_returned_local(local, value, true);
                return;
            }
        }
        if let Some((place, _)) = &returned {
            self.used_sources.insert(place.declaration);
        }
        let Some((place, index)) = returned else {
            self.report("O0005", RETURNED_VIEW, self.range(value));
            return;
        };
        let state = match self.ty(value) {
            Some(Type::Reference { mutable: true, .. }) => OwnershipState::BorrowedMutable,
            _ => OwnershipState::BorrowedShared,
        };
        let declared_at = SourceRange {
            path: self.path.to_owned(),
            start_byte: place.declared_at.1,
            end_byte: place.declared_at.1,
        };
        self.push(Op::Fact(fact(
            self.range(value),
            Some(&place),
            SafetyOperation::ReturnBorrow,
            state,
            // A returned view lives as long as the parameter it views.
            Some(LifetimeRegion::Parameter { index }),
            vec![declared_at],
        )));
    }

    /// Whether `value` never gives a value: a `never` call such as
    /// `panic(…)`, whose own type may be the branch type it unified with.
    pub(super) fn never_ends(&self, value: &Expression) -> bool {
        self.ty(value) == Some(&Type::Never)
            || call_parts(value).is_some_and(|(callee, _)| {
                matches!(self.ty(callee), Some(Type::Function(_, result)) if **result == Type::Never)
            })
    }

    /// Records a returned local, checked by `check_returned_locals` once
    /// the function is lowered, against the parameters it may return here.
    pub(super) fn defer_returned_local(
        &mut self,
        local: NodeKey,
        value: &Expression,
        reference: bool,
    ) {
        self.returned_locals.push(ReturnedLocal {
            local,
            range: self.range(value),
            returnable: self.returnable.keys().copied().collect(),
            reference,
        });
    }

    /// A returned local may hold only borrows of parameters its result may
    /// return (02 §06.01): each loan is rooted at one, and each borrowed
    /// parameter it took a borrow from (`let r = a;`, `Some { value: r }`
    /// of `o`) is one. A local reference must hold at least one. Checked
    /// after `close_aliases`, so a re-point later in a loop counts.
    pub(super) fn check_returned_locals(&mut self) {
        for returned in std::mem::take(&mut self.returned_locals) {
            let returnable = |key: &NodeKey| returned.returnable.contains(key);
            let loans = self
                .loans_of
                .get(&returned.local)
                .cloned()
                .unwrap_or_default();
            let captured = self
                .captured_parameters
                .get(&returned.local)
                .cloned()
                .unwrap_or_default();
            let parameter = self.borrowed_parameters.contains_key(&returned.local)
                && !returnable(&returned.local);
            let mut roots = BTreeSet::new();
            let mut seen = BTreeSet::new();
            let foreign_loan = loans
                .iter()
                .any(|loan| !self.loan_roots(*loan, &returnable, &mut roots, &mut seen));
            let undeclared = captured.iter().any(|held| !returnable(held));
            // What the returned local views, for the inferred source.
            self.used_sources
                .extend(roots.into_iter().filter(|root| returnable(root)));
            self.used_sources
                .extend(captured.iter().copied().filter(|held| returnable(held)));
            if returnable(&returned.local) {
                self.used_sources.insert(returned.local);
            }
            let unknown = returned.reference && loans.is_empty() && captured.is_empty();
            if !(parameter || foreign_loan || undeclared || unknown) {
                continue;
            }
            let message = if returned.reference {
                RETURNED_VIEW
            } else {
                "a returned container may hold only views of the function's parameters"
            };
            self.report("O0005", message, returned.range);
        }
    }

    /// Whether `loan` is rooted at returnable parameters, adding each one
    /// it reaches to `roots`. A loan taken of a local view (`let kind:
    /// View<K> = node.kind;`, then a binding of `kind`) is rooted where
    /// that view's own loans are (02 §06.01.01 rule 1).
    fn loan_roots(
        &self,
        loan: LoanId,
        returnable: &dyn Fn(&NodeKey) -> bool,
        roots: &mut BTreeSet<NodeKey>,
        seen: &mut BTreeSet<LoanId>,
    ) -> bool {
        if !seen.insert(loan) {
            return true;
        }
        let data = &self.graph.loans[loan];
        let root = data.through.unwrap_or(data.place.declaration);
        if returnable(&root) {
            roots.insert(root);
            return true;
        }
        if self.borrowed_parameters.contains_key(&root) {
            return false;
        }
        // A local holding a call's result views the parameters it was
        // borrowed from (02 §06.01).
        let captured = self
            .captured_parameters
            .get(&root)
            .cloned()
            .unwrap_or_default();
        let held = self.loans_of.get(&root).cloned().unwrap_or_default();
        if held.is_empty() && captured.is_empty() {
            return false;
        }
        if !captured.iter().all(returnable) {
            return false;
        }
        roots.extend(captured);
        held.into_iter()
            .all(|inner| self.loan_roots(inner, returnable, roots, seen))
    }
}

/// O0005 for a returned view of something other than a parameter.
const RETURNED_VIEW: &str = "a returned view must view a parameter, not a value the function owns";
