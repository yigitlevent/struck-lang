use crate::resolver::{SymbolKey, SymbolKind};

use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn check_global_bindings(&mut self) {
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Binding(binding) = &declaration.kind else {
                    continue;
                };
                // `View<T>` and `ViewMut<T>` are written `&T`, `&mut T`
                // in the tree; `str` and `Slice<T>` name static text and
                // constants (01 §04.01 rule 6).
                let viewed = binding
                    .annotation
                    .as_ref()
                    .is_some_and(|annotation| !annotation.references.is_empty());
                if binding.mode != BindingMode::Value
                    || viewed
                    || matches!(
                        binding.value.kind,
                        ExpressionKind::Unary {
                            operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                            ..
                        }
                    )
                {
                    self.error(
                        "T0024",
                        "a module-level binding cannot hold a view; a view lives inside a function",
                        module.source.range(binding.span),
                    );
                    continue;
                }
                let key = SymbolKey {
                    module: module.module_path.clone(),
                    name: binding.name.clone(),
                    kind: SymbolKind::Value,
                };
                if declaration.exported && binding.annotation.is_none() {
                    self.error(
                        "T0001",
                        format!("exported value `{}` must declare its type", binding.name),
                        module.source.range(binding.span),
                    );
                }
                let expected = binding
                    .annotation
                    .as_ref()
                    .map(|annotation| self.type_from_expression(module, annotation));
                let actual = self.infer_expression(module_index, &binding.value, expected.clone());
                if binding.annotation.is_none() && !declaration.exported {
                    self.deferred.inference_sites.push(InferenceSite {
                        ty: actual.clone(),
                        range: module.source.range(binding.span),
                        name: binding.name.clone(),
                    });
                }
                let previous = self
                    .declarations
                    .global_types
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| self.fresh_variable());
                let inferred = self.unify(
                    previous,
                    actual,
                    module.source.range(binding.value.span),
                    "binding initializer",
                );
                self.declarations.global_types.insert(key, inferred);
            }
        }
    }

    pub(crate) fn check_functions(&mut self) {
        let functions = std::rc::Rc::clone(&self.declarations.functions);
        for entry in functions.iter() {
            self.check_function_entry(entry);
        }
    }

    pub(crate) fn check_function_entry(&mut self, entry: &FunctionEntry) {
        let module = &self.project.modules[entry.module_index];
        let signature = self
            .declarations
            .method_node_types
            .get(&module.key(entry.function.id))
            .or_else(|| self.declarations.global_types.get(&entry.key))
            .cloned()
            .unwrap_or(Type::Error);
        let Type::Function(parameters, result) = signature.clone() else {
            return;
        };
        let previous_return_state = self.state.return_state.replace(ReturnState {
            ty: *result,
            value_count: 0,
        });
        let skip_receiver =
            usize::from(entry.receiver.is_some() && entry.function.declared_receiver().is_some());
        if let Some(receiver) = &entry.receiver {
            if let Some(this) = entry.function.parameters.first() {
                self.output
                    .parameter_modes
                    .insert(module.key(this.id), this.mode);
                self.state.mode_views.insert(module.key(this.id));
                self.state
                    .local_types
                    .insert(module.key(this.id), receiver.clone());
                self.state
                    .local_mutability
                    .insert(module.key(this.id), entry.receiver_mutable);
            }
        }
        for (parameter, ty) in entry
            .function
            .parameters
            .iter()
            .skip(skip_receiver)
            .zip(parameters)
        {
            let key = module.key(parameter.id);
            self.output.parameter_modes.insert(key, parameter.mode);
            self.state.mode_views.insert(key);
            self.state.local_types.insert(key, ty);
            // `move mut v` is an owned binding the body may change.
            self.state.local_mutability.insert(key, parameter.mutable);
            if parameter.ty.is_none() && !entry.exported {
                self.deferred.inference_sites.push(InferenceSite {
                    ty: self
                        .state
                        .local_types
                        .get(&module.key(parameter.id))
                        .cloned()
                        .unwrap_or(Type::Error),
                    range: module.source.range(parameter.span),
                    name: parameter.name.clone(),
                });
            }
        }
        if entry.function.recursive {
            self.state
                .local_types
                .insert(module.key(entry.function.id), signature);
        }

        // A method's body sees its impl's type parameters too.
        let (generic, parameters) = if entry.receiver.is_some() {
            let mut parameters = entry.impl_parameters.clone();
            parameters.extend(entry.function.type_parameters.iter().cloned());
            (Generic::Method(module.key(entry.function.id)), parameters)
        } else {
            (
                Generic::Symbol(entry.key.clone()),
                entry.function.type_parameters.clone(),
            )
        };
        let generic = self.enter_generic(generic, entry.module_index, &parameters, false);
        if let Some(ref body) = entry.function.body {
            self.check_block(entry.module_index, body);
            let return_state = self
                .state
                .return_state
                .take()
                .expect("function return context exists");
            self.state.return_state = previous_return_state;
            let all_paths_return = block_always_returns(body, &|expression| {
                self.output.diverging.contains(&module.key(expression.id))
            });
            if entry.function.result.is_none() && return_state.value_count == 0 {
                self.unify(
                    return_state.ty.clone(),
                    Type::Unit,
                    module.source.range(entry.function.span),
                    "function with no return value",
                );
            }
            if !matches!(
                self.resolve_type(&return_state.ty),
                Type::Unit | Type::Error
            ) && !all_paths_return
            {
                self.error(
                    "T0011",
                    format!(
                        "function `{}` may finish without returning a value",
                        entry.function.name
                    ),
                    module.source.range(entry.function.span),
                );
            }
        }
        self.leave_generic(generic);
    }

    pub(crate) fn check_block(&mut self, module_index: usize, block: &Block) -> Type {
        self.check_block_expecting(module_index, block, None)
    }

    /// Checks `block`; its final expression, the block's value, takes
    /// `expected`: an arm or branch used as a value.
    pub(crate) fn check_block_expecting(
        &mut self,
        module_index: usize,
        block: &Block,
        expected: Option<Type>,
    ) -> Type {
        for statement in &block.statements {
            self.check_statement(module_index, statement);
        }

        if let Some(tail) = &block.tail {
            self.infer_expression(module_index, tail, expected)
        } else if self.block_leaves(module_index, block) {
            // A block that leaves on every path gives no value: it meets
            // every type, as a `panic` does (01 §05.02 "`never`").
            Type::Never
        } else {
            Type::Unit
        }
    }

    /// Whether every path through `block` returns or reaches a call of
    /// type `never`.
    pub(super) fn block_leaves(&self, module_index: usize, block: &Block) -> bool {
        let module = &self.project.modules[module_index];
        block_always_returns(block, &|expression| {
            self.output.diverging.contains(&module.key(expression.id))
        })
    }

    /// Checks one statement of a block.
    fn check_statement(&mut self, module_index: usize, statement: &Statement) {
        match statement {
            Statement::Binding(binding) => self.check_binding(module_index, binding),
            Statement::Destructure {
                pattern,
                value,
                span,
            } => self.check_destructure(module_index, pattern, value, *span),
            Statement::Function(function) => self.check_local_function(module_index, function),
            Statement::Return { value, span } => {
                self.check_return(module_index, value.as_deref(), *span)
            }
            Statement::Assignment {
                target,
                value,
                span,
            } => self.check_assignment(module_index, target, value, *span),
            Statement::Expression {
                expression,
                discarded,
                span,
            } => self.check_expression_statement(module_index, expression, *discarded, *span),
            Statement::If {
                condition,
                then_block,
                else_block,
                ..
            } => {
                self.lint_is_chain(module_index, statement);
                self.infer_expression(module_index, condition, Some(Type::Bool));
                self.check_block(module_index, then_block);
                if let Some(else_block) = else_block {
                    self.check_block(module_index, else_block);
                }
            }
            Statement::ForEach {
                binding_id,
                mutable,
                iterable,
                body,
                parallel,
                ..
            } => {
                self.check_for_each(module_index, *binding_id, *mutable, iterable, body);
                if *parallel {
                    self.check_parallel_for(module_index, statement, iterable, body);
                }
            }
            Statement::ForC(statement) => self.check_for(module_index, statement),
            Statement::While {
                condition, body, ..
            } => {
                self.infer_expression(module_index, condition, Some(Type::Bool));
                self.check_block(module_index, body);
            }
            Statement::Unsafe { block, .. } => {
                self.check_block(module_index, block);
            }
            Statement::CompoundAssignment {
                op,
                target,
                value,
                span,
            } => self.check_compound_assignment(module_index, *op, target, value, *span),
        }
    }

    /// `let name = value;` and its borrowed forms.
    fn check_binding(&mut self, module_index: usize, binding: &Binding) {
        let module = &self.project.modules[module_index];
        let annotation_type = binding
            .annotation
            .as_ref()
            .map(|annotation| self.type_from_expression(module, annotation));
        let literal = self.literal_binding_type(binding);
        let value_expected = if binding.mode == BindingMode::Value {
            annotation_type.clone().or(literal)
        } else {
            annotation_type.as_ref().map(|ty| match ty {
                Type::Reference { target, .. } => (**target).clone(),
                _ => ty.clone(),
            })
        };
        // `let hs: SliceMut<i32> = t.health;` views its value, so a
        // column or a sub-slice may be named whole (02 §06.01.07).
        let viewed = binding.mode == BindingMode::Value
            && annotation_type
                .as_ref()
                .is_some_and(|ty| matches!(self.resolve_type(ty), Type::Reference { .. }));
        let previous = self.state.borrowed_operand;
        if viewed {
            self.state.borrowed_operand = Some(module.key(binding.value.id));
        }
        let mut inferred = self.infer_expression(module_index, &binding.value, value_expected);
        self.state.borrowed_operand = previous;
        if binding.mode == BindingMode::Value && binding.annotation.is_none() {
            inferred = self.copy_through_mode_view(module_index, &binding.value, inferred);
        }
        if binding.mode != BindingMode::Value {
            if !self.is_local_place(module, &binding.value) {
                self.error(
                    "T0024",
                    "a borrowed binding must refer to a place",
                    module.source.range(binding.value.span),
                );
            }
            let mutable = binding.mode == BindingMode::MutableBorrow;
            if mutable {
                self.report_key_column_write(module_index, &binding.value);
            }
            if mutable && !self.is_mutable_place(module, &binding.value) {
                self.error(
                    "T0024",
                    "a mutable borrow requires a mutable place",
                    module.source.range(binding.value.span),
                );
            }
            inferred = Type::Reference {
                mutable,
                target: Box::new(inferred),
            };
        }
        if binding.mode == BindingMode::Value
            && binding.annotation.is_none()
            && !binding.mutable
            && self.let_views(module_index, &binding.value, &inferred)
        {
            self.output
                .elaborations
                .insert(module.key(binding.id), Elaboration::ViewBinding);
            let place = module
                .source
                .slice(binding.value.span)
                .unwrap_or("the place")
                .to_owned();
            self.output.let_choices.insert(
                module.key(binding.id),
                super::LetChoice {
                    name: binding.name.clone(),
                    place: place.clone(),
                    binding: module.source.range(binding.span),
                    value: module.source.range(binding.value.span),
                    moves_because: None,
                },
            );
            self.state.view_lets.insert(
                module.key(binding.id),
                (module.source.range(binding.span), place),
            );
            inferred = Type::Reference {
                mutable: false,
                target: Box::new(inferred),
            };
        } else if binding.mode == BindingMode::Value
            && binding.annotation.is_none()
            && !binding.mutable
        {
            let choice = |moves_because: Option<String>| super::LetChoice {
                name: binding.name.clone(),
                place: module
                    .source
                    .slice(binding.value.span)
                    .unwrap_or("the place")
                    .to_owned(),
                binding: module.source.range(binding.span),
                value: module.source.range(binding.value.span),
                moves_because,
            };
            if let Some(root) = self.owned_let_root(module_index, &binding.value, &inferred) {
                // `let_views` decides it once every use is known.
                self.output.owned_lets.insert(module.key(binding.id), root);
                self.output
                    .let_choices
                    .insert(module.key(binding.id), choice(None));
            } else if let Some(declared) =
                self.package_type_move(module_index, &binding.value, &inferred)
            {
                self.output.let_choices.insert(
                    module.key(binding.id),
                    choice(Some(format!(
                        "its type holds `{declared}`, which the package declares"
                    ))),
                );
            }
        }
        if let ExpressionKind::Unary {
            operator: UnaryOperator::Move,
            operand,
        } = &binding.value.kind
        {
            self.stated_move(module_index, binding, operand, &inferred);
        }
        if let Some(annotation_type) = annotation_type {
            inferred = self.unify(
                annotation_type,
                inferred,
                module.source.range(binding.span),
                "binding annotation",
            );
        }
        let key = module.key(binding.id);
        self.state.local_types.insert(key, inferred);
        self.state.local_mutability.insert(key, binding.mutable);
        if binding.annotation.is_none() {
            self.deferred.inference_sites.push(InferenceSite {
                ty: self
                    .state
                    .local_types
                    .get(&module.key(binding.id))
                    .cloned()
                    .unwrap_or(Type::Error),
                range: module.source.range(binding.span),
                name: binding.name.clone(),
            });
        }
    }

    /// `let (a, b) = value;`.
    fn check_destructure(
        &mut self,
        module_index: usize,
        pattern: &Pattern,
        value: &Expression,
        span: Span,
    ) {
        let module = &self.project.modules[module_index];
        let shape = self.pattern_shape(pattern);
        let inferred = self.infer_expression(module_index, value, Some(shape.clone()));
        let ty = self.unify(
            shape,
            inferred,
            module.source.range(span),
            "destructuring `let`",
        );
        self.bind_let_pattern(module_index, pattern, &ty);
    }

    /// `return;` and `return value;`.
    fn check_return(&mut self, module_index: usize, value: Option<&Expression>, span: Span) {
        let module = &self.project.modules[module_index];
        let return_type = if let Some(return_state) = &mut self.state.return_state {
            if value.is_some() {
                return_state.value_count += 1;
            }
            Some(return_state.ty.clone())
        } else {
            self.error(
                "T0014",
                "return is only valid inside a function",
                module.source.range(span),
            );
            None
        };
        // `never` meets every type, so a `never` result is
        // checked here: only a call that never returns fits it.
        let never = return_type
            .as_ref()
            .is_some_and(|ty| self.resolve_type(ty) == Type::Never);
        match (value, return_type) {
            (Some(value), Some(return_type))
                if matches!(self.resolve_type(&return_type), Type::Variable(_)) =>
            {
                // A result not yet known: a returned view of a `Copy`
                // value gives the value, as a written result type would
                // (02 §06.01.07); a result that views is written. A number
                // literal meets the unknown result, so a later use fixes
                // its type (04 §11.01 "Type checker phases").
                let hint = super::infer::is_number_literal(value).then(|| return_type.clone());
                let found = self.infer_expression(module_index, value, hint);
                let found = match self.read_chain(&found) {
                    Some((target, elaboration))
                        if matches!(self.resolve_type(&found), Type::Reference { .. }) =>
                    {
                        self.output
                            .elaborations
                            .insert(module.key(value.id), elaboration);
                        target
                    }
                    _ => found,
                };
                self.unify(
                    return_type,
                    found,
                    module.source.range(value.span),
                    "return value",
                );
            }
            (Some(value), Some(return_type)) => {
                let found = self.infer_expression(module_index, value, Some(return_type));
                let found = self.resolve_type(&found);
                if never && !matches!(found, Type::Never | Type::Error) {
                    self.error(
                        "T0002",
                        format!(
                            "a function returning `never` must not return; found `{}`",
                            display_type(&found)
                        ),
                        module.source.range(value.span),
                    );
                }
            }
            (None, Some(_)) if never => {
                self.error(
                    "T0002",
                    "a function returning `never` must not return",
                    module.source.range(span),
                );
            }
            (None, Some(return_type)) => {
                self.unify(
                    return_type,
                    Type::Unit,
                    module.source.range(span),
                    "return without a value",
                );
            }
            _ => {}
        }
    }

    /// `target = value;`.
    fn check_assignment(
        &mut self,
        module_index: usize,
        target: &Expression,
        value: &Expression,
        span: Span,
    ) {
        let module = &self.project.modules[module_index];
        let target_type = self.with_place_use(
            module.key(target.id),
            super::tables::PlaceUse::Assign,
            |this| this.infer_expression(module_index, target, None),
        );
        // Assigning to a `ViewMut<T>`, a `mut` parameter included, writes
        // the value it views (02 §06.01.07 rule 7).
        let mut target_type = target_type;
        let mut viewed_box = false;
        // A read view that can't be re-pointed, a read parameter included,
        // can't be written either: the value is checked as what it views.
        if let Type::Reference {
            mutable: false,
            target: viewed,
        } = self.resolve_type(&target_type)
        {
            if let Some(problem) = self.place_write_problem(module, target) {
                let viewed = match self.resolve_type(&viewed) {
                    Type::Named(key, mut arguments)
                        if super::read_through(&key).is_some() && !arguments.is_empty() =>
                    {
                        arguments.swap_remove(0)
                    }
                    other => other,
                };
                self.infer_expression(module_index, value, Some(viewed));
                self.error(
                    "T0013",
                    format!("cannot assign: {problem}"),
                    module.source.range(span),
                );
                return;
            }
        }
        if let Type::Reference {
            mutable: true,
            target: viewed,
        } = self.resolve_type(&target_type)
        {
            self.output
                .elaborations
                .insert(module.key(target.id), Elaboration::Read);
            // A viewed `Box<T>` takes a `T` too: on to the box's rule.
            let boxed = matches!(
                self.resolve_type(&viewed),
                Type::Named(key, arguments) if super::writes_through(&key) && !arguments.is_empty()
            );
            if !boxed {
                self.infer_expression(module_index, value, Some(*viewed));
                return;
            }
            target_type = *viewed;
            viewed_box = true;
        }
        // A `T` assigned to a `Box<T>` place writes the boxed value
        // (02 §06.02); a place that isn't writable is T0013 below, and the
        // value is still checked as a `T`.
        self.report_key_column_write(module_index, target);
        let problem = (!viewed_box)
            .then(|| self.place_write_problem(module, target))
            .flatten();
        let through = viewed_box
            || match self.resolve_type(&target_type) {
                Type::Reference { mutable: true, .. } => true,
                Type::Named(key, arguments) => super::writes_through(&key) && !arguments.is_empty(),
                _ => false,
            };
        let previous = self.state.write_through;
        if through {
            self.state.write_through = Some((module.key(value.id), module.key(target.id)));
        }
        let value_type = self.infer_expression(module_index, value, Some(target_type.clone()));
        self.state.write_through = previous;
        // `value = v` through a `&mut T` binding writes the referent.
        let written_through = through
            && self.output.elaborations.get(&module.key(target.id)) == Some(&Elaboration::Read);
        if written_through && problem.is_none() {
            // A `T` written into a viewed box goes through the view, then
            // the box.
            let written_value = !matches!(
                (self.resolve_type(&value_type), self.resolve_type(&target_type)),
                (Type::Named(value, _), Type::Named(boxed, _)) if value == boxed
            );
            if viewed_box && written_value {
                self.output
                    .elaborations
                    .insert(module.key(target.id), Elaboration::ReadThrough(2));
            }
            return;
        }
        if let Some(problem) = problem {
            self.error(
                "T0013",
                format!("cannot assign: {problem}"),
                module.source.range(span),
            );
        }
    }

    /// An expression used as a statement.
    fn check_expression_statement(
        &mut self,
        module_index: usize,
        expression: &Expression,
        discarded: bool,
        span: Span,
    ) {
        let module = &self.project.modules[module_index];
        let ty = self.infer_expression(module_index, expression, None);
        if self.resolve_type(&ty) == Type::Never {
            self.output.diverging.insert(module.key(expression.id));
        }
        if !discarded {
            self.check_unused_result(module_index, &ty, span);
        }
    }

    /// `for (x in iterable) { … }`.
    fn check_for_each(
        &mut self,
        module_index: usize,
        binding_id: NodeId,
        mutable: bool,
        iterable: &Expression,
        body: &Block,
    ) {
        let module = &self.project.modules[module_index];
        let element = self.iteration_element(module_index, iterable, mutable);
        let key = module.key(binding_id);
        let element = element.unwrap_or(Type::Error);
        self.state.local_types.insert(key, element);
        self.state.local_mutability.insert(key, mutable);
        self.state.mode_views.insert(key);
        self.check_block(module_index, body);
    }

    /// `for (let i = a; condition; i += b) { … }`.
    fn check_for(&mut self, module_index: usize, statement: &ForCStatement) {
        let module = &self.project.modules[module_index];
        let expected = statement
            .binding
            .annotation
            .as_ref()
            .map(|annotation| self.type_from_expression(module, annotation))
            .or_else(|| self.literal_binding_type(&statement.binding));
        let initial = self.infer_expression(module_index, &statement.binding.value, expected);
        let key = module.key(statement.binding.id);
        self.state.local_types.insert(key, initial);
        self.state.local_mutability.insert(key, true);
        self.infer_expression(module_index, &statement.condition, Some(Type::Bool));
        let target_type = self.infer_expression(module_index, &statement.update_target, None);
        let value_type = self.infer_expression(
            module_index,
            &statement.update_value,
            Some(target_type.clone()),
        );
        if statement.update_operator.is_some() {
            // `i += 1` is checked like `i = i + 1`.
            let step = statement.update_target.span;
            let common = self.unify(
                target_type,
                value_type,
                module.source.range(step),
                "compound assignment operands",
            );
            self.require_numeric(&common, module, step, "compound assignment");
        }
        if let Some(problem) = self.place_write_problem(module, &statement.update_target) {
            self.error(
                "T0013",
                format!("cannot update the loop variable: {problem}"),
                module.source.range(statement.update_target.span),
            );
        }
        self.check_block(module_index, &statement.body);
    }

    /// `target op= value;`.
    fn check_compound_assignment(
        &mut self,
        module_index: usize,
        op: BinaryOperator,
        target: &Expression,
        value: &Expression,
        span: Span,
    ) {
        let module = &self.project.modules[module_index];
        // `target op= value` is checked like `target = target op value`.
        // Every compound operator is arithmetic. On a user type it
        // calls the impl of `AddAssign` and the like.
        let target_type = self.with_place_use(
            module.key(target.id),
            super::tables::PlaceUse::CompoundAssign,
            |this| this.infer_expression(module_index, target, None),
        );
        if operators::takes_operator_traits(&self.resolve_type(&target_type)) {
            let hint = match operators::assignment_trait(op) {
                Some((trait_name, _)) if super::infer::is_number_literal(value) => self
                    .literal_operand_hint(
                        &target_type,
                        trait_name,
                        super::infer::has_float_literal(value),
                    ),
                _ => None,
            };
            let value_type = self.infer_expression(module_index, value, hint);
            // A view of a value reads as the value when the target is
            // one, as an operand of the matching operator does
            // (02 §06.01.07).
            let is_reference =
                |this: &Self, ty: &Type| matches!(this.resolve_type(ty), Type::Reference { .. });
            let value_type = if is_reference(self, &value_type) && !is_reference(self, &target_type)
            {
                self.read_operand(module_index, value, value_type)
            } else {
                value_type
            };
            self.check_assignment_operator(
                module.key(target.id),
                op,
                &target_type,
                &value_type,
                module.source.range(span),
            );
        } else if super::bits::is_shift(op) {
            // `x <<= n` takes `n: u32` (01 §05.04.08).
            let amount = super::bits::SHIFT_AMOUNT;
            let value_type = self.infer_expression(module_index, value, Some(amount.clone()));
            self.unify(
                amount,
                value_type,
                module.source.range(value.span),
                "shift amount",
            );
            let symbol = operators::assignment_trait(op).map_or("<<=", |(_, symbol)| symbol);
            self.require_integer(module_index, &target_type, span, symbol);
        } else {
            // The value reads a view as its value, as an operand of the
            // matching operator does (02 §06.01.07).
            let hint = super::infer::is_number_literal(value)
                .then(|| self.number_hint(Some(&target_type)))
                .flatten();
            let value_type = self.infer_expression(module_index, value, hint);
            let value_type = self.read_operand(module_index, value, value_type);
            let common = self.unify(
                target_type,
                value_type,
                module.source.range(span),
                "compound assignment operands",
            );
            match operators::assignment_trait(op) {
                Some((_, symbol)) if super::bits::is_bit_operator(op) => {
                    self.require_integer(module_index, &common, span, symbol);
                }
                _ => self.require_numeric(&common, module, span, "compound assignment"),
            }
        }
        self.report_key_column_write(module_index, target);
        if let Some(problem) = self.place_write_problem(module, target) {
            self.error(
                "T0013",
                format!("cannot assign: {problem}"),
                module.source.range(span),
            );
        }
    }

    pub(crate) fn check_local_function(&mut self, module_index: usize, function: &Function) {
        let module = &self.project.modules[module_index];
        self.register_generic_function(module_index, function, None);
        let signature = self.function_type(module_index, function, false, false, false);
        self.state
            .local_types
            .insert(module.key(function.id), signature.clone());
        let Type::Function(parameters, result) = signature else {
            return;
        };
        for (parameter, ty) in function.parameters.iter().zip(parameters) {
            self.state
                .local_types
                .insert(module.key(parameter.id), ty.clone());
            self.state
                .local_mutability
                .insert(module.key(parameter.id), parameter.mutable);
            if parameter.ty.is_none() {
                self.deferred.inference_sites.push(InferenceSite {
                    ty,
                    range: module.source.range(parameter.span),
                    name: parameter.name.clone(),
                });
            }
        }
        let previous_return_state = self.state.return_state.replace(ReturnState {
            ty: *result,
            value_count: 0,
        });
        let generic = self.enter_generic(
            Generic::Local(module.key(function.id)),
            module_index,
            &function.type_parameters,
            true,
        );
        if let Some(ref body) = function.body {
            self.check_block(module_index, body);
            let return_state = self
                .state
                .return_state
                .take()
                .expect("function return context exists");
            self.state.return_state = previous_return_state;
            if function.result.is_none() && return_state.value_count == 0 {
                self.unify(
                    return_state.ty.clone(),
                    Type::Unit,
                    module.source.range(function.span),
                    "local function with no return value",
                );
            }
            if !matches!(
                self.resolve_type(&return_state.ty),
                Type::Unit | Type::Error
            ) && !block_always_returns(body, &|expression| {
                self.output.diverging.contains(&module.key(expression.id))
            }) {
                self.error(
                    "T0011",
                    format!(
                        "function `{}` may finish without returning a value",
                        function.name
                    ),
                    module.source.range(function.span),
                );
            }
        }
        self.leave_generic(generic);
    }
}

impl<'a> TypeChecker<'a> {
    /// What `for (let x in iterable)` binds to `x` (02 §07.04): `usize` for
    /// `a..b`, `&T` for a `Vec`, `Array` or `Slice` place or a shared
    /// reference to one, `&mut T` for a mutable reference, `T` for a
    /// `Sequence<T>`. Anything else is
    /// T0015.
    fn iteration_element(
        &mut self,
        module_index: usize,
        iterable: &Expression,
        binding_mutable: bool,
    ) -> Option<Type> {
        let module = &self.project.modules[module_index];
        if let ExpressionKind::Range { .. } = iterable.kind {
            self.infer_range_ends(module_index, iterable);
            return Some(Type::Usize);
        }
        let ty = self.with_place_use(
            module.key(iterable.id),
            super::tables::PlaceUse::Iterated,
            |this| this.infer_expression(module_index, iterable, None),
        );
        let ty = self.resolve_type(&ty);
        let (mut mutable, target) = match &ty {
            Type::Error => return None,
            Type::Reference { mutable, target } => (*mutable, self.resolve_type(target)),
            _ => (false, ty.clone()),
        };
        // A place is lent to the loop: read, or written when the binding
        // is `let mut` (02 §06.01.06 "`for` bindings and patterns").
        let module = &self.project.modules[module_index];
        let written = matches!(
            iterable.kind,
            ExpressionKind::Unary {
                operator: crate::ast::UnaryOperator::BorrowShared
                    | crate::ast::UnaryOperator::BorrowMutable
                    | crate::ast::UnaryOperator::Dereference,
                ..
            }
        );
        let lend = if written || !self.is_local_place(module, iterable) {
            None
        } else {
            match &ty {
                // A `&mut` place keeps writing its elements, as before modes.
                Type::Reference { mutable: true, .. } => Some(Elaboration::Reborrow {
                    mutable: true,
                    through: false,
                }),
                Type::Reference { .. } => None,
                _ if binding_mutable => {
                    self.report_key_column_write(module_index, iterable);
                    if let Some(problem) = self.place_write_problem(module, iterable) {
                        self.error(
                            "T0013",
                            format!("cannot change the elements: {problem}"),
                            module.source.range(iterable.span),
                        );
                    }
                    mutable = true;
                    Some(Elaboration::Borrow { mutable: true })
                }
                _ => Some(Elaboration::Borrow { mutable: false }),
            }
        };
        let iterable_key = module.key(iterable.id);
        let place = matches!(ty, Type::Reference { .. })
            || matches!(
                iterable.kind,
                ExpressionKind::Name(_)
                    | ExpressionKind::Field { .. }
                    | ExpressionKind::Index { .. }
                    | ExpressionKind::Unary {
                        operator: crate::ast::UnaryOperator::Dereference,
                        ..
                    }
            );
        // A table yields row views: `Row<T>`, or `RowMut<T>` through a
        // `&mut` (02 §07.04).
        if let Some((super::tables::TableView::Table, row)) = super::tables::table_view(&target) {
            let resolved_row = self.resolve_type(&row);
            if self.union_table_variants(&resolved_row).is_some() {
                let module = &self.project.modules[module_index];
                let range = module.source.range(iterable.span);
                let text = module.source.slice(iterable.span).map(|text| {
                    let text = text.trim_start_matches('&').trim_start();
                    text.strip_prefix("mut ").unwrap_or(text).trim().to_owned()
                });
                self.report_union_table_operation(
                    &resolved_row,
                    "a `for` loop visits a table's rows, but this is a table of the union",
                    text.as_deref(),
                    range,
                );
                return Some(Type::Error);
            }
            if place {
                if let Some(lend) = lend {
                    self.output.elaborations.insert(iterable_key, lend);
                }
                let view = if mutable { "RowMut" } else { "Row" };
                return Some(Type::Named(
                    SymbolKey {
                        module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                        name: view.to_owned(),
                        kind: crate::resolver::SymbolKind::Type,
                    },
                    vec![row],
                ));
            }
        }
        // A sequence is consumed: each element is bound by value (03 §09.04).
        if let Type::Named(key, arguments) = &ty {
            if super::is_prelude_type(key, "Sequence") {
                return arguments.first().cloned();
            }
        }
        // A step's result is the chain's elements, each bound by value
        // (02 §07.04, 03 §09.04): `for (let (i, x) in Slice.enumerate(&v))`.
        let step = super::chains::stage(iterable).is_some_and(|stage| stage.is_step());
        match super::infer::sequence_element(&target) {
            Some(element) if step && !matches!(ty, Type::Reference { .. }) => Some(element),
            Some(element) if place => {
                if let Some(lend) = lend {
                    self.output.elaborations.insert(iterable_key, lend);
                }
                Some(super::generics::view_of(mutable, element))
            }
            Some(_) => {
                self.error(
                    "T0015",
                    format!(
                        "a `for` loop borrows the `{}` it iterates, so it needs a place: bind the value to a local first",
                        display_type(&target)
                    ),
                    module.source.range(iterable.span),
                );
                None
            }
            None => {
                self.error(
                    "T0015",
                    format!(
                        "`{}` can't be iterated: a `for` loop takes a `Vec`, an `Array` or a `Slice`, a reference to one, a `Sequence`, or a range `a..b`",
                        display_type(&ty)
                    ),
                    module.source.range(iterable.span),
                );
                None
            }
        }
    }
}
