//! Argument marks, the borrow at a call and the read through a reference
//! (02 §06.01.06). The checker records each decision in
//! `elaborations`; [`super::elaborate`] changes the tree after the check.

use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};

impl<'a> TypeChecker<'a> {
    /// Where a mark on `left`, the piped value of `stage`, is written: on
    /// the stage's `$`, or with a `$` of its own as the first argument
    /// (02 §06.01.06 "Marks at a call", rule 5).
    pub(crate) fn piped_mark(
        &self,
        module_index: usize,
        left: &Expression,
        stage: &Expression,
    ) -> Option<(NodeKey, u32, &'static str)> {
        let module = &self.project.modules[module_index];
        let key = module.key(left.id);
        let ExpressionKind::Call { callee, arguments } = &stage.kind else {
            return Some((key, stage.span.end, "({mark} $)"));
        };
        if let Some(slot) = arguments
            .iter()
            .find(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
        {
            return Some((key, slot.span.start, "{mark} "));
        }
        let text = module.source.slice(Span {
            start: callee.span.end,
            end: stage.span.end,
        })?;
        let at = callee.span.end + u32::try_from(text.find('(')?).ok()? + 1;
        let template = if arguments.is_empty() {
            "{mark} $"
        } else {
            "{mark} $, "
        };
        Some((key, at, template))
    }

    /// The type of a parameter written `written` under `mode`: a read
    /// parameter's type may be unsized, as it is read through `&`.
    pub(crate) fn mode_parameter_type(
        &mut self,
        module: &crate::resolver::ResolvedModule,
        mode: ParameterMode,
        written: &TypeExpression,
    ) -> Type {
        let reads = mode == ParameterMode::Read && written.references.is_empty();
        let outer = std::mem::replace(&mut self.state.names_unsized, reads);
        let ty = self.type_from_expression(module, written);
        self.state.names_unsized = outer;
        self.parameter_type_in_mode(mode, written, ty)
    }

    /// A parameter's type in its mode: `ty` as written, or a read of it
    /// when the parameter has no mode and its type is by value and not
    /// `Copy` (02 §06.01.06 "Modes").
    pub(crate) fn parameter_type_in_mode(
        &self,
        mode: ParameterMode,
        written: &TypeExpression,
        ty: Type,
    ) -> Type {
        let reads = mode == ParameterMode::Read
            && written.references.is_empty()
            && !matches!(ty, Type::Variable(_) | Type::Reference { .. })
            && !closures::is_copy_type(&ty, &self.declarations.copy_types);
        if reads {
            Type::Reference {
                mutable: false,
                target: Box::new(ty),
            }
        } else {
            ty
        }
    }

    /// `mut operand` or `move operand` as a call argument, against the
    /// parameter's type `expected`.
    pub(crate) fn infer_mark(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operator: UnaryOperator,
        operand: &Expression,
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let key = module.key(expression.id);
        let range = module.source.range(expression.span);
        let parameter = expected.map(|ty| self.resolve_type(ty));
        // A `mut` operand is lent to the call, as `&mut` lends it.
        let previous = self.state.borrowed_operand;
        if operator == UnaryOperator::Mut {
            self.state.borrowed_operand = Some(module.key(operand.id));
        }
        // A `move` operand meets a by-value parameter as an unmarked
        // argument does: a view is read through.
        let wanted = match (&parameter, expected) {
            (Some(Type::Reference { .. }), _) => None,
            (_, expected) if operator == UnaryOperator::Move => expected.cloned(),
            _ => None,
        };
        let argument = if wanted.is_some() {
            self.state.argument.replace(module.key(operand.id))
        } else {
            self.state.argument
        };
        let moved = self.state.moved_operand;
        if operator == UnaryOperator::Move {
            self.state.moved_operand = Some(module.key(operand.id));
        }
        let operand_type = self.infer_expression(module_index, operand, wanted);
        self.state.moved_operand = moved;
        self.state.argument = argument;
        self.state.borrowed_operand = previous;
        let resolved = self.resolve_type(&operand_type);
        if operator == UnaryOperator::Move {
            self.output.elaborations.insert(key, Elaboration::Unmark);
            if let Some(Type::Reference { mutable, .. }) = parameter {
                let mode = if mutable { "changes" } else { "reads" };
                self.error(
                    "T0083",
                    format!(
                        "`move` gives the argument away, and this parameter only {mode} it: remove `move`"
                    ),
                    range,
                );
                return expected.cloned().unwrap_or(operand_type);
            }
            return operand_type;
        }
        match parameter {
            Some(Type::Reference { mutable: true, .. })
            | Some(Type::Variable(_) | Type::Error)
            | None => {}
            Some(Type::Reference { .. }) => {
                self.output.elaborations.insert(key, Elaboration::Unmark);
                self.error(
                    "T0083",
                    "`mut` marks an argument the call changes, and this parameter only reads it: remove `mut`",
                    range,
                );
                return expected.cloned().unwrap_or(operand_type);
            }
            Some(_) => {
                self.output.elaborations.insert(key, Elaboration::Unmark);
                self.error(
                    "T0083",
                    "`mut` marks an argument the call changes, and this parameter takes it: write `move`",
                    range,
                );
                return expected.cloned().unwrap_or(operand_type);
            }
        }
        match resolved {
            Type::Error => {
                self.output.elaborations.insert(key, Elaboration::Unmark);
                Type::Error
            }
            // Already a `&mut T`: a place is lent on, anything else is
            // passed as it is.
            Type::Reference {
                mutable: true,
                target: ref held,
            } => {
                // A writable view of a box given for the boxed value lends
                // the value (02 §07.06.02 rule 1).
                if let (Some(Type::Reference { target, .. }), Type::Named(found, arguments)) =
                    (&parameter, self.resolve_type(held))
                {
                    let target = self.resolve_type(target);
                    if super::writes_through(&found)
                        && !arguments.is_empty()
                        && !matches!(&target, Type::Named(wanted, _) if *wanted == found)
                        && !matches!(target, Type::Variable(_))
                        && self.is_local_place(module, operand)
                    {
                        self.output.elaborations.insert(key, Elaboration::Unmark);
                        self.output.elaborations.insert(
                            module.key(operand.id),
                            Elaboration::Reborrow {
                                mutable: true,
                                through: true,
                            },
                        );
                        return Type::Reference {
                            mutable: true,
                            target: Box::new(arguments[0].clone()),
                        };
                    }
                }
                let elaboration = if self.is_local_place(module, operand) {
                    Elaboration::Reborrow {
                        mutable: true,
                        through: false,
                    }
                } else {
                    Elaboration::Unmark
                };
                self.output.elaborations.insert(key, elaboration);
                operand_type
            }
            Type::Reference { mutable: false, .. } => {
                self.output.elaborations.insert(key, Elaboration::Unmark);
                self.error(
                    "T0013",
                    format!(
                        "cannot change `{}`: it is read, not changed, here",
                        module.source.slice(operand.span).unwrap_or("the argument")
                    ),
                    module.source.range(operand.span),
                );
                Type::Error
            }
            _ => {
                self.output.elaborations.insert(key, Elaboration::Unmark);
                if !self.is_local_place(module, operand) {
                    self.error(
                        "T0013",
                        "`mut` marks a place the call changes, and this is a temporary value",
                        module.source.range(operand.span),
                    );
                    return Type::Error;
                }
                if self.report_key_column_write(module_index, operand) {
                    return Type::Error;
                }
                if let Some(problem) = self.place_write_problem(module, operand) {
                    self.error(
                        "T0013",
                        format!("cannot change: {problem}"),
                        module.source.range(operand.span),
                    );
                    return Type::Error;
                }
                // A writable box given for its value lends the value
                // (02 §07.06.02 rule 1).
                if let (Some(Type::Reference { target, .. }), Type::Named(found, arguments)) =
                    (&parameter, &resolved)
                {
                    let target = self.resolve_type(target);
                    if super::writes_through(found)
                        && !arguments.is_empty()
                        && !matches!(&target, Type::Named(wanted, _) if wanted == found)
                        && !matches!(target, Type::Variable(_))
                    {
                        self.output.elaborations.insert(
                            module.key(operand.id),
                            Elaboration::BorrowThrough { mutable: true },
                        );
                        return Type::Reference {
                            mutable: true,
                            target: Box::new(arguments[0].clone()),
                        };
                    }
                }
                self.output
                    .elaborations
                    .insert(key, Elaboration::Borrow { mutable: true });
                Type::Reference {
                    mutable: true,
                    target: Box::new(operand_type),
                }
            }
        }
    }

    /// The type of `expression` met with its `expected` type when a mode
    /// decides it: an unmarked place given to a reference parameter, a
    /// value read through its reference, a value written through a `&mut`
    /// target. `None` when the plain rule (unify) applies. The pair is the
    /// expression's own type and the type it takes in its context.
    /// A `Box<T>` place met where an owned `T` is wanted, by a `move`
    /// parameter or a typed `let`, moves the value out and the box with it
    /// (02 §06.02): the place is read through, as `*b` reads it.
    fn move_out_of_box(
        &mut self,
        module_index: usize,
        expression: &Expression,
        expected: &Type,
        inferred: &Type,
    ) -> Option<(Type, Type)> {
        let Type::Named(found, arguments) = inferred else {
            return None;
        };
        // A guard reads through to its value (02 §06.04.02 rule 4): a
        // `Copy` value is read out of it; only a box moves its value out.
        let guard = !super::is_box(found) && read_through(found).is_some();
        if !(super::is_box(found) || guard) || arguments.is_empty() {
            return None;
        }
        // A number literal whose width a later use fixes is `Copy`.
        let open_literal = self.pending_literal(&arguments[0]).is_some();
        if guard
            && !open_literal
            && !super::closures::is_copy_type(
                &self.resolve_type(&arguments[0]),
                &self.declarations.copy_types,
            )
        {
            return None;
        }
        let wanted = self.resolve_type(expected);
        if matches!(
            wanted,
            Type::Reference { .. } | Type::Variable(_) | Type::Error
        ) || matches!(&wanted, Type::Named(key, _) if key == found)
        {
            return None;
        }
        let module = &self.project.modules[module_index];
        let value = arguments[0].clone();
        // A temporary box gives its value up too: `let v: i32 =
        // Box.new(5)` (02 §06.02), when the value is what is wanted.
        let temporary = matches!(expression.kind, ExpressionKind::Call { .. })
            && match (self.resolve_type(&value), &wanted) {
                (Type::Named(value, _), Type::Named(wanted, _)) => value == *wanted,
                _ if open_literal => is_numeric(&wanted),
                (value, wanted) => value == *wanted,
            };
        if !self.is_local_place(module, expression) && !temporary {
            return None;
        }
        let range = module.source.range(expression.span);
        let ty = self.unify(expected.clone(), value, range, "expression context");
        if matches!(ty, Type::Error) {
            return None;
        }
        let key = module.key(expression.id);
        self.output.elaborations.insert(key, Elaboration::Read);
        Some((inferred.clone(), ty))
    }

    pub(crate) fn meet_by_mode(
        &mut self,
        module_index: usize,
        expression: &Expression,
        expected: &Type,
        inferred: &Type,
    ) -> Option<(Type, Type)> {
        let module = &self.project.modules[module_index];
        let key = module.key(expression.id);
        if let Some(met) = self.move_out_of_box(module_index, expression, expected, inferred) {
            return Some(met);
        }
        // Most expressions are none of these: decided without resolving.
        let candidate = self.state.argument == Some(key)
            || self
                .state
                .write_through
                .is_some_and(|(value, _)| value == key)
            || matches!(inferred, Type::Reference { .. } | Type::Variable(_))
            || matches!(expected, Type::Reference { .. } | Type::Variable(_));
        if !candidate {
            return None;
        }
        let wanted = self.resolve_type(expected);
        let found = self.resolve_type(inferred);
        // A literal's variable is a number, never a reference.
        let literal = matches!(found, Type::Variable(id) if self.deferred.literal_variables.contains_key(&id));
        if matches!(found, Type::Error | Type::Never)
            || (matches!(found, Type::Variable(_)) && !literal)
            || matches!(wanted, Type::Error | Type::Variable(_))
        {
            return None;
        }
        let range = module.source.range(expression.span);
        // `value = v` with `value: &mut T` writes `v` through it.
        if let Some((value, target)) = self.state.write_through {
            if value == key {
                let inner = match &wanted {
                    Type::Reference { target: inner, .. } => {
                        (!matches!(found, Type::Reference { .. })).then(|| inner.clone())
                    }
                    Type::Named(name, arguments)
                        if super::writes_through(name)
                            && !matches!(&found, Type::Named(found, _) if found == name) =>
                    {
                        arguments.first().cloned().map(Box::new)
                    }
                    _ => None,
                };
                if let Some(inner) = inner {
                    // A place written into a `Box<View<T>>` is lent: the
                    // box views it (02 §07.03.04 rule 7).
                    if let Type::Reference { mutable, .. } = self.resolve_type(&inner) {
                        if !matches!(found, Type::Reference { .. })
                            && self.is_local_place(module, expression)
                        {
                            let lent = Type::Reference {
                                mutable,
                                target: Box::new(inferred.clone()),
                            };
                            let ty = self.unify(*inner.clone(), lent, range, "assignment");
                            self.output.elaborations.insert(target, Elaboration::Read);
                            self.output
                                .elaborations
                                .insert(key, Elaboration::Borrow { mutable });
                            return Some((inferred.clone(), ty));
                        }
                    }
                    let ty = self.unify(*inner.clone(), inferred.clone(), range, "assignment");
                    self.output.elaborations.insert(target, Elaboration::Read);
                    return Some((ty.clone(), ty));
                }
            }
        }
        // A view of unsized text or elements given to a read of a type
        // parameter: `T` is sized, so it is the view itself, lent for the
        // call (02 §07.03).
        if let (
            Type::Reference {
                mutable: false,
                target: wanted_target,
            },
            Type::Reference {
                mutable: false,
                target: found_target,
            },
        ) = (&wanted, &found)
        {
            let unsized_found = matches!(self.resolve_type(found_target), Type::Str)
                || super::names::unsized_name(&self.resolve_type(found_target)).is_some();
            if unsized_found
                && matches!(self.resolve_type(wanted_target), Type::Variable(_))
                && self.state.argument == Some(key)
            {
                let ty = self.unify(*wanted_target.clone(), found.clone(), range, "argument");
                self.output
                    .elaborations
                    .insert(key, Elaboration::Borrow { mutable: false });
                return Some((
                    inferred.clone(),
                    Type::Reference {
                        mutable: false,
                        target: Box::new(ty),
                    },
                ));
            }
        }
        let marked = matches!(
            expression.kind,
            ExpressionKind::Unary {
                operator: UnaryOperator::Mut
                    | UnaryOperator::Move
                    | UnaryOperator::BorrowShared
                    | UnaryOperator::BorrowMutable,
                ..
            } | ExpressionKind::Lambda { .. }
        );
        // A place given to a `&T` parameter, or met where any `&T` is
        // wanted (a result that is a place), is borrowed.
        let argument = self.state.argument == Some(key);
        let place = self.is_local_place(module, expression)
            || (matches!(wanted, Type::Reference { mutable: false, .. })
                && self.is_immutable_global_place(module, expression));
        // A temporary given to a read parameter is lent for the call
        // (02 §06.01.06 "Modes"), a temporary `String` as a `str`.
        if let (
            true,
            false,
            Type::Reference {
                mutable: false,
                target,
            },
        ) = (argument, place, &wanted)
        {
            let mark = matches!(expression.kind, ExpressionKind::Unary { .. }) && marked;
            let unsized_target = matches!(self.resolve_type(target), Type::Str);
            let string =
                matches!(&found, Type::Named(name, _) if super::is_prelude_type(name, "String"));
            if !mark && (!unsized_target || string) && !matches!(found, Type::Reference { .. }) {
                let lent = Type::Reference {
                    mutable: false,
                    target: Box::new(inferred.clone()),
                };
                let coerced = self.state.coerced_expression.replace(key);
                let ty = self.unify(expected.clone(), lent, range, "argument");
                self.state.coerced_expression = coerced;
                self.output
                    .elaborations
                    .insert(key, Elaboration::Borrow { mutable: false });
                // A `Vec` lent where a slice is wanted lends its view
                // (02 §07.03).
                if self.output.view_coercions.contains(&key) {
                    self.output.lent_types.insert(key, ty.clone());
                }
                return Some((inferred.clone(), ty));
            }
        }
        // A view given to a read parameter whose type is itself a view
        // (`x: T` with `T` a `View<P>`) is lent as any place is.
        if let (
            true,
            true,
            false,
            Type::Reference {
                mutable: false,
                target,
            },
            Type::Reference { .. },
        ) = (argument, place, marked, &wanted, &found)
        {
            if matches!(self.resolve_type(target), Type::Reference { .. }) {
                let lent = Type::Reference {
                    mutable: false,
                    target: Box::new(inferred.clone()),
                };
                let coerced = self.state.coerced_expression.replace(key);
                let ty = self.unify(expected.clone(), lent, range, "argument");
                self.state.coerced_expression = coerced;
                self.output
                    .elaborations
                    .insert(key, Elaboration::Borrow { mutable: false });
                return Some((inferred.clone(), ty));
            }
        }
        // A `let mut` global can't be viewed, and no global can be viewed
        // writably: threads and `parallel` read and write it (01 §04.01).
        if let (Type::Reference { mutable, .. }, false, false) =
            (&wanted, marked, matches!(found, Type::Reference { .. }))
        {
            if self
                .global_place_mutability(module, expression)
                .is_some_and(|global_mutable| global_mutable || *mutable)
            {
                self.error(
                    "T0073",
                    "a `let mut` global can't be viewed, and no global can be viewed writably: threads and `parallel` read and write it",
                    range,
                );
                return Some((Type::Error, Type::Error));
            }
        }
        if (argument || matches!(wanted, Type::Reference { .. }))
            && !marked
            && !matches!(found, Type::Reference { .. })
            && place
        {
            // A `Box<T>` (or another type read through) given where a
            // `&T` is wanted lends its value (02 §06.01.06).
            if let (Type::Reference { mutable, target }, Type::Named(found_key, arguments)) =
                (&wanted, &found)
            {
                let other = !matches!(self.resolve_type(target), Type::Named(ref key, _) if key == found_key);
                let writable = read_through(found_key);
                if other
                    && !arguments.is_empty()
                    && writable.is_some_and(|writable| writable || !mutable)
                    && (!*mutable
                        || (!argument && self.place_write_problem(module, expression).is_none()))
                    && !matches!(self.resolve_type(target), Type::Variable(_))
                {
                    let lent = Type::Reference {
                        mutable: *mutable,
                        target: Box::new(arguments[0].clone()),
                    };
                    let coerced = self.state.coerced_expression.replace(key);
                    let ty = self.unify(expected.clone(), lent, range, "argument");
                    self.state.coerced_expression = coerced;
                    self.output
                        .elaborations
                        .insert(key, Elaboration::BorrowThrough { mutable: *mutable });
                    return Some((inferred.clone(), ty));
                }
            }
            match wanted {
                Type::Reference { mutable: false, .. } => {
                    let borrowed = Type::Reference {
                        mutable: false,
                        target: Box::new(inferred.clone()),
                    };
                    let coerced = self.state.coerced_expression.replace(key);
                    let ty = self.unify(expected.clone(), borrowed, range, "argument");
                    self.state.coerced_expression = coerced;
                    self.output
                        .elaborations
                        .insert(key, Elaboration::Borrow { mutable: false });
                    if self.output.view_coercions.contains(&key) {
                        self.output.lent_types.insert(key, ty.clone());
                    }
                    return Some((inferred.clone(), ty));
                }
                Type::Reference { mutable: true, .. }
                    if !argument && self.place_write_problem(module, expression).is_none() =>
                {
                    let borrowed = Type::Reference {
                        mutable: true,
                        target: Box::new(inferred.clone()),
                    };
                    let coerced = self.state.coerced_expression.replace(key);
                    let ty = self.unify(expected.clone(), borrowed, range, "expression context");
                    self.state.coerced_expression = coerced;
                    self.output
                        .elaborations
                        .insert(key, Elaboration::Borrow { mutable: true });
                    if self.output.view_coercions.contains(&key) {
                        self.output.lent_types.insert(key, ty.clone());
                    }
                    return Some((inferred.clone(), ty));
                }
                Type::Reference { mutable: true, .. } if argument => {
                    let text = module.source.slice(expression.span).unwrap_or("x");
                    self.error(
                        "T0083",
                        format!("the call changes this argument: write `mut {text}`"),
                        range,
                    );
                    return Some((inferred.clone(), expected.clone()));
                }
                // A named place given away is marked `move`; a `Copy`
                // value is copied and has no mark (02 §06.01.06 "Marks at a
                // call", rules 1, 3 and 6).
                Type::Reference { .. } => {}
                _ if argument
                    && !literal
                    && self.state.moved_operand != Some(key)
                    && !super::closures::is_copy_type(&found, &self.declarations.copy_types) =>
                {
                    // A piped value's mark is written on its `$` (rule 5).
                    let (message, at, replacement) = match self.state.piped_mark {
                        Some((piped, at, template)) if piped == key => (
                            "the call takes the piped value: write `move $`".to_owned(),
                            at,
                            template.replace("{mark}", "move"),
                        ),
                        _ => {
                            let text = module.source.slice(expression.span).unwrap_or("x");
                            (
                                format!("the call takes this argument: write `move {text}`"),
                                expression.span.start,
                                "move ".to_owned(),
                            )
                        }
                    };
                    let mut diagnostic = Diagnostic::error("T0083", message, range.clone());
                    diagnostic.repairs.push(Repair {
                        label: "write `move`".to_owned(),
                        certainty: RepairCertainty::Proven,
                        edits: vec![TextEdit {
                            range: module.source.range(Span { start: at, end: at }),
                            replacement,
                        }],
                    });
                    self.output.diagnostics.push(diagnostic);
                }
                _ => {}
            }
        }
        // A `&Box<T>` (or another type read through) place met where a `&T`
        // is wanted is read through both.
        if let (
            Type::Reference {
                mutable: found_mutable,
                target: found_target,
            },
            Type::Reference {
                mutable: wanted_mutable,
                target: wanted_target,
            },
        ) = (&found, &wanted)
        {
            if let Type::Named(found_key, arguments) = self.resolve_type(found_target) {
                let other = !matches!(self.resolve_type(wanted_target), Type::Named(ref key, _) if *key == found_key)
                    && !matches!(self.resolve_type(wanted_target), Type::Variable(_));
                let writable = read_through(&found_key);
                if other
                    && !marked
                    && !arguments.is_empty()
                    && (!*wanted_mutable || (*found_mutable && writable == Some(true)))
                    && writable.is_some()
                    && self.is_local_place(module, expression)
                {
                    let lent = Type::Reference {
                        mutable: *wanted_mutable,
                        target: Box::new(arguments[0].clone()),
                    };
                    let ty = self.unify(expected.clone(), lent, range.clone(), "argument");
                    self.output.elaborations.insert(
                        key,
                        Elaboration::Reborrow {
                            mutable: *wanted_mutable,
                            through: true,
                        },
                    );
                    return Some((inferred.clone(), ty));
                }
            }
        }
        // A `&mut T` place met where a `&T` is wanted is lent on for
        // reading.
        if let (
            Type::Reference {
                mutable: true,
                target,
            },
            Type::Reference { mutable: false, .. },
        ) = (&found, &wanted)
        {
            if !marked && self.is_local_place(module, expression) {
                let lent = Type::Reference {
                    mutable: false,
                    target: target.clone(),
                };
                // A `mut String` lent where a `str` is wanted lends its
                // view (02 §07.03).
                let coerced = self.state.coerced_expression.replace(key);
                let ty = self.unify(expected.clone(), lent, range.clone(), "argument");
                self.state.coerced_expression = coerced;
                self.output.elaborations.insert(
                    key,
                    Elaboration::Reborrow {
                        mutable: false,
                        through: false,
                    },
                );
                if self.output.view_coercions.contains(&key) {
                    self.output.lent_types.insert(key, ty.clone());
                }
                return Some((inferred.clone(), ty));
            }
        }
        // A `&T` held in a field, met where a `&T` is wanted, is lent on:
        // the loan is on what it reaches (02 §06.01.06 "Lending at a call").
        if let (Type::Reference { mutable: false, .. }, Type::Reference { mutable: false, .. }) =
            (&found, &wanted)
        {
            if !marked
                && matches!(expression.kind, ExpressionKind::Field { .. })
                && self.is_local_place(module, expression)
            {
                let ty = self.unify(
                    expected.clone(),
                    inferred.clone(),
                    range.clone(),
                    "argument",
                );
                self.output.elaborations.insert(
                    key,
                    Elaboration::Reborrow {
                        mutable: false,
                        through: false,
                    },
                );
                return Some((inferred.clone(), ty));
            }
        }
        // A use that takes a `let` that views its place: the error names
        // the choice (02 §06.01.04 "A `let` from a place").
        if let (Type::Reference { target, .. }, ExpressionKind::Name(name)) =
            (&found, &expression.kind)
        {
            let view = match self.references.get(&key) {
                Some(crate::resolver::ReferenceTarget::Local { node, .. }) => {
                    self.state.view_lets.get(node).cloned()
                }
                _ => None,
            };
            if let Some((binding, place)) = view.filter(|_| {
                !matches!(wanted, Type::Reference { .. }) && !self.reads_through(target)
            }) {
                let mut diagnostic = crate::diagnostic::Diagnostic::error(
                    "O0010",
                    format!(
                        "cannot move `{name}` out: it is a view of `{place}`, which is reached through a reference, so no use can take it"
                    ),
                    range,
                );
                diagnostic.related.push(crate::diagnostic::RelatedLocation {
                    message: format!("`{name}` views `{place}` here"),
                    range: binding,
                });
                self.output.diagnostics.push(diagnostic);
                return Some((inferred.clone(), expected.clone()));
            }
        }
        // A `Copy` value read through its reference where the value is
        // wanted.
        // A `Box<T>` wanted where one is found is the box itself.
        let same_head = matches!(
            (&wanted, &found),
            (Type::Named(wanted, _), Type::Named(found, _)) if wanted == found
        );
        if !matches!(wanted, Type::Reference { .. }) && !marked && !same_head {
            if let Some((target, elaboration)) = self.read_chain(&found) {
                let coerced = self.state.coerced_expression.replace(key);
                let ty = self.unify(expected.clone(), target, range, "expression context");
                self.state.coerced_expression = coerced;
                self.output.elaborations.insert(key, elaboration);
                return Some((inferred.clone(), ty));
            }
        }
        // A view place met where its value is wanted, whole and not
        // `Copy`, would move the value out of the view (02 §06.01.07).
        if let Type::Reference { target, .. } = &found {
            let target = self.resolve_type(target);
            if !matches!(wanted, Type::Reference { .. })
                && target == wanted
                && !self.reads_through(&target)
                && self.is_local_place(module, expression)
            {
                let text = module.source.slice(expression.span).unwrap_or("the view");
                self.error(
                    "O0010",
                    format!(
                        "cannot move a value out of the view `{text}`: give a copy with `.clone()`"
                    ),
                    range,
                );
                return Some((inferred.clone(), expected.clone()));
            }
        }
        None
    }

    /// The type of the operand `operand` of an operator, read through its
    /// reference when it is one to a `Copy` value (02 §06.01.06).
    pub(crate) fn read_operand(
        &mut self,
        module_index: usize,
        operand: &Expression,
        ty: Type,
    ) -> Type {
        let Some((target, elaboration)) = self.read_chain(&ty) else {
            return ty;
        };
        let key = self.project.modules[module_index].key(operand.id);
        self.output.elaborations.insert(key, elaboration);
        target
    }

    /// The `Copy` value a reference `ty` reads as, through as many
    /// references as it takes, and the read that reaches it: `&&T` reads
    /// as `T` too, a read of a read (02 §06.01.06 "Modes"). A `Box<T>` of
    /// a `Copy` `T` reads as its value (02 §06.02).
    pub(super) fn read_chain(&self, ty: &Type) -> Option<(Type, Elaboration)> {
        let target = match self.resolve_type(ty) {
            Type::Reference { target, .. } => target,
            Type::Named(key, arguments)
                if read_through(&key).is_some() && !arguments.is_empty() =>
            {
                let value = self.resolve_type(&arguments[0]);
                return self
                    .reads_through(&value)
                    .then_some((value, Elaboration::Read));
            }
            _ => return None,
        };
        let mut target = self.resolve_type(&target);
        let mut depth = 1;
        while let Type::Reference { target: inner, .. } = &target {
            if !self.reads_through(inner)
                && !matches!(self.resolve_type(inner), Type::Reference { .. })
            {
                break;
            }
            target = self.resolve_type(inner);
            depth += 1;
        }
        if !self.reads_through(&target) {
            return None;
        }
        let elaboration = match depth {
            1 => Elaboration::Read,
            depth => Elaboration::ReadThrough(depth),
        };
        Some((target, elaboration))
    }

    /// Whether a reference to `target` is read where its value is wanted:
    /// `target` is a sized `Copy` type that is known, or a number literal
    /// whose width a later use fixes.
    fn reads_through(&self, target: &Type) -> bool {
        if self.pending_literal(target).is_some() {
            return true;
        }
        let target = self.resolve_type(target);
        !matches!(
            target,
            Type::Variable(_) | Type::Error | Type::Str | Type::Reference { .. }
        ) && super::names::unsized_name(&target).is_none()
            && super::closures::is_copy_type(&target, &self.declarations.copy_types)
    }

    /// `let name = a;` with `a` a parameter or a `for` binding, a view
    /// because of its mode, of a `Copy` type: the `let` reads through and
    /// binds the value (02 §06.01.04 "A `let` from a place"). Any other
    /// value keeps its type `ty`.
    pub(crate) fn copy_through_mode_view(
        &mut self,
        module_index: usize,
        value: &Expression,
        ty: Type,
    ) -> Type {
        let module = &self.project.modules[module_index];
        if !matches!(value.kind, ExpressionKind::Name(_)) {
            return ty;
        }
        let Some(crate::resolver::ReferenceTarget::Local { node, .. }) =
            self.references.get(&module.key(value.id))
        else {
            return ty;
        };
        if !self.state.mode_views.contains(node) {
            return ty;
        }
        match self.read_chain(&ty) {
            Some((read, elaboration)) => {
                self.output
                    .elaborations
                    .insert(module.key(value.id), elaboration);
                read
            }
            None => ty,
        }
    }

    /// Whether `let name = value;` views `value` rather than moving it
    /// (02 §06.01.04 "A `let` from a place"): `value` is a place reached
    /// through a reference, of a type that isn't `Copy`, so moving it out
    /// would be O0010.
    pub(crate) fn let_views(&self, module_index: usize, value: &Expression, ty: &Type) -> bool {
        let module = &self.project.modules[module_index];
        let ty = self.resolve_type(ty);
        if matches!(
            ty,
            Type::Error | Type::Never | Type::Variable(_) | Type::Reference { .. }
        ) || super::closures::is_copy_type(&ty, &self.declarations.copy_types)
        {
            return false;
        }
        self.is_local_place(module, value) && self.through_reference(module_index, value)
    }

    /// Whether a step of the place `expression` goes through a reference.
    fn through_reference(&self, module_index: usize, expression: &Expression) -> bool {
        let module = &self.project.modules[module_index];
        match &expression.kind {
            ExpressionKind::Field { value, .. } | ExpressionKind::Index { value, .. } => {
                let reference = self
                    .output
                    .expression_types
                    .get(&module.key(value.id))
                    .is_some_and(|ty| matches!(self.resolve_type(ty), Type::Reference { .. }));
                reference || self.through_reference(module_index, value)
            }
            // An explicit `*r` keeps its meaning: a move out (02 §06.01.04 "A `let` from a place").
            _ => false,
        }
    }

    /// The local a `let` from an owned place is rooted at: `value` is a
    /// chain of fields of a local, reached through no reference, of a type
    /// that isn't `Copy` and is built only of prelude types, so whether it
    /// is viewed or moved changes no destructor's order (02 §06.01.04
    /// "A `let` from a place").
    pub(crate) fn owned_let_root(
        &self,
        module_index: usize,
        value: &Expression,
        ty: &Type,
    ) -> Option<NodeKey> {
        let module = &self.project.modules[module_index];
        let ty = self.resolve_type(ty);
        if matches!(
            ty,
            Type::Error | Type::Never | Type::Variable(_) | Type::Reference { .. }
        ) || super::closures::is_copy_type(&ty, &self.declarations.copy_types)
            || !built_of_prelude_types(&ty)
            || !matches!(value.kind, ExpressionKind::Field { .. })
            || self.through_reference(module_index, value)
        {
            return None;
        }
        let mut root = value;
        while let ExpressionKind::Field { value, .. } = &root.kind {
            root = value;
        }
        match (&root.kind, self.references.get(&module.key(root.id))) {
            (
                ExpressionKind::Name(_),
                Some(crate::resolver::ReferenceTarget::Local { node, .. }),
            ) => {
                let owned = self
                    .state
                    .local_types
                    .get(node)
                    .is_some_and(|ty| !matches!(self.resolve_type(ty), Type::Reference { .. }));
                owned.then_some(*node)
            }
            _ => None,
        }
    }
}

impl TypeChecker<'_> {
    /// The type the package declares that makes a `let` from a field of
    /// an owned local move it (02 §06.01.04 "A `let` from a place" rule 2),
    /// as written for a message: `Book`. `None` for any other `let`.
    pub(crate) fn package_type_move(
        &self,
        module_index: usize,
        value: &Expression,
        ty: &Type,
    ) -> Option<String> {
        let module = &self.project.modules[module_index];
        let ty = self.resolve_type(ty);
        if super::closures::is_copy_type(&ty, &self.declarations.copy_types)
            || !matches!(value.kind, ExpressionKind::Field { .. })
            || self.through_reference(module_index, value)
        {
            return None;
        }
        let declared = package_type(&ty)?;
        let mut root = value;
        while let ExpressionKind::Field { value, .. } = &root.kind {
            root = value;
        }
        let Some(crate::resolver::ReferenceTarget::Local { node, .. }) =
            self.references.get(&module.key(root.id))
        else {
            return None;
        };
        let owned = self
            .state
            .local_types
            .get(node)
            .is_some_and(|ty| !matches!(self.resolve_type(ty), Type::Reference { .. }));
        owned.then(|| super::source_type(declared).unwrap_or_else(|| super::display_type(declared)))
    }

    /// `let name = move place;` (02 §06.01.04 "A `let` from a place", rule
    /// 5): `move` is W0004 unless, without it, the `let` would view the
    /// place. A place reached through a reference would be viewed, so its
    /// `move` stays. One its function owns waits for the uses, which
    /// `let_views` reads; any other value is moved with or without the word.
    pub(crate) fn stated_move(
        &mut self,
        module_index: usize,
        binding: &crate::ast::Binding,
        operand: &Expression,
        ty: &Type,
    ) {
        if matches!(self.resolve_type(ty), Type::Error | Type::Variable(_))
            || self.let_views(module_index, operand, ty)
        {
            return;
        }
        let root = (binding.annotation.is_none() && !binding.mutable)
            .then(|| self.owned_let_root(module_index, operand, ty))
            .flatten();
        let module = &self.project.modules[module_index];
        let shown = module.source.slice(operand.span).unwrap_or("the value");
        let why = if root.is_some() {
            "a later use already takes it"
        } else if super::closures::is_copy_type(
            &self.resolve_type(ty),
            &self.declarations.copy_types,
        ) {
            "its type is `Copy`, so the `let` copies it"
        } else {
            "only a `let` that would view its place changes with `move`"
        };
        let mut diagnostic = Diagnostic::error(
            "W0004",
            format!("the `let` takes `{shown}` without `move`: {why}"),
            module.source.range(Span {
                start: binding.value.span.start,
                end: binding.value.span.start + 4,
            }),
        );
        diagnostic.severity = crate::diagnostic::Severity::Warning;
        diagnostic.repairs.push(Repair {
            label: "remove `move`".to_owned(),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range: module.source.range(Span {
                    start: binding.value.span.start,
                    end: operand.span.start,
                }),
                replacement: String::new(),
            }],
        });
        match root {
            Some(root) => {
                self.output
                    .stated_moves
                    .insert(module.key(binding.id), (root, diagnostic));
            }
            None => self.output.diagnostics.push(diagnostic),
        }
    }
}

/// Whether `ty` names only prelude types, so its destructors are the
/// library's own (`String`, `Vec<T>`, `Option<T>`).
/// The first type in `ty` that the package declares: one not of the
/// prelude.
fn package_type(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Named(key, arguments) => {
            if key.module.first().is_some_and(|module| module == "core") {
                arguments.iter().find_map(package_type)
            } else {
                Some(ty)
            }
        }
        Type::Tuple(elements) => elements.iter().find_map(package_type),
        _ => None,
    }
}

fn built_of_prelude_types(ty: &Type) -> bool {
    match ty {
        Type::Named(key, arguments) => {
            key.module.first().is_some_and(|module| module == "core")
                && arguments.iter().all(built_of_prelude_types)
        }
        Type::Tuple(elements) => elements.iter().all(built_of_prelude_types),
        Type::Unit
        | Type::Never
        | Type::Bool
        | Type::Char
        | Type::Str
        | Type::Integer { .. }
        | Type::Isize
        | Type::Usize
        | Type::Float { .. }
        | Type::Length(_) => true,
        // A parameter, closure or `dyn` value may hold a type with a `drop`.
        _ => false,
    }
}
