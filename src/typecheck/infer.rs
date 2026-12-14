use super::generic_impls::ImplMethod;
use crate::source::Span;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::tables::{self, PlaceUse, TableView};
use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn infer_expression(
        &mut self,
        module_index: usize,
        expression: &Expression,
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let literal_variant = self.literal_variant_type(expression, expected.as_ref());
        let inferred = match &expression.kind {
            // A piped value its short stage checked first (06 §15.08
            // "Pipeline-directed names").
            _ if !self.state.pretyped.is_empty()
                && self.state.pretyped.contains_key(&module.key(expression.id)) =>
            {
                self.state.pretyped[&module.key(expression.id)].clone()
            }
            // An argument a nominal type's call inferred, then left
            // (01 §05.07).
            _ if !self.state.inferred_ahead.is_empty()
                && self
                    .state
                    .inferred_ahead
                    .contains_key(&module.key(expression.id)) =>
            {
                self.state
                    .inferred_ahead
                    .remove(&module.key(expression.id))
                    .unwrap_or(Type::Error)
            }
            // `let c: Code = 42;` builds the union's literal variant `42`.
            _ if literal_variant.is_some() => literal_variant.unwrap_or(Type::Error),
            // A `$` has the type of the parameter it stands for.
            ExpressionKind::Placeholder => expected.clone().unwrap_or(Type::Error),
            ExpressionKind::Literal(literal) => {
                self.infer_literal(module_index, expression, literal, expected.as_ref())
            }
            ExpressionKind::Name(_) => self.name_type(module, expression.id, expression.span, None),
            // `(a, b)`: each element against the expected one, if any.
            ExpressionKind::Tuple(elements) => {
                self.infer_tuple(module_index, elements, expected.as_ref())
            }
            ExpressionKind::ArrayLiteral(elements) => {
                self.infer_array_literal(module_index, expression, elements, expected.as_ref())
            }
            // `f::<A, B>`: a generic function with explicit type arguments.
            ExpressionKind::Turbofish { value, arguments } => {
                self.infer_turbofish(module_index, expression, value, arguments)
            }
            ExpressionKind::Unary {
                operator: UnaryOperator::Try,
                operand,
            } => self.infer_try(module_index, expression, operand),
            ExpressionKind::Unary {
                operator: operator @ (UnaryOperator::Mut | UnaryOperator::Move),
                operand,
            } => self.infer_mark(
                module_index,
                expression,
                *operator,
                operand,
                expected.as_ref(),
            ),
            ExpressionKind::Unary { operator, operand } => self.infer_unary(
                module_index,
                expression,
                operator,
                operand,
                expected.as_ref(),
            ),
            ExpressionKind::Binary {
                operator,
                left,
                right,
            } => self.infer_binary(
                module_index,
                expression,
                *operator,
                (left, right),
                expected.as_ref(),
            ),
            ExpressionKind::Conditional {
                condition,
                then_value,
                else_value,
            } => self.infer_conditional(
                module_index,
                expression,
                (condition, then_value, else_value),
                expected.clone(),
            ),
            ExpressionKind::Call { callee, arguments } => self.infer_call(
                module_index,
                expression,
                callee,
                arguments,
                expected.as_ref(),
            ),
            ExpressionKind::Field { value, name } => {
                match self.infer_field(module_index, expression, value, name, expected.as_ref()) {
                    Ok(ty) => ty,
                    // A subfield column lent to a call is borrowed after the
                    // check (02 §06.01.06).
                    Err(ty)
                        if self
                            .output
                            .flattened_columns
                            .contains(&module.key(value.id))
                            && (self.state.argument == Some(module.key(expression.id))
                                || expected.as_ref().is_some_and(|ty| {
                                    matches!(self.resolve_type(ty), Type::Reference { .. })
                                })) =>
                    {
                        ty
                    }
                    Err(ty) => return ty,
                }
            }
            // `v[a..b]`: a sub-slice, an unsized place read or written
            // through a `Slice<T>` or `SliceMut<T>` (02 §07.03).
            ExpressionKind::Index { value, index }
                if matches!(index.kind, ExpressionKind::Range { .. }) =>
            {
                match self.infer_slice(module_index, expression, value, index, expected.as_ref()) {
                    Ok(ty) => ty,
                    Err(ty) => return ty,
                }
            }
            ExpressionKind::Range { start, end } => {
                self.infer_range(module_index, expression, start, end)
            }
            ExpressionKind::Index { value, index } => {
                match self.infer_index(module_index, expression, value, index) {
                    Ok(ty) => ty,
                    Err(ty) => return ty,
                }
            }
            ExpressionKind::Record { type_path, fields } => self.infer_record(
                module_index,
                expression,
                type_path.as_deref(),
                fields,
                expected.clone(),
            ),
            ExpressionKind::If {
                condition,
                then_block,
                else_block,
            } => self.infer_if(
                module_index,
                expression,
                condition,
                (then_block, else_block),
                expected.clone(),
            ),
            ExpressionKind::Match { scrutinee, arms } => {
                self.infer_match(module_index, scrutinee, arms, expected.clone())
            }
            ExpressionKind::Variant { name, payload } => {
                self.infer_dot_variant(module_index, expression, name, payload, expected.as_ref())
            }
            ExpressionKind::Is { value, pattern } => {
                self.infer_is(module_index, expression, value, pattern)
            }
            ExpressionKind::Lambda {
                body, parameters, ..
            } => self.infer_lambda(
                module_index,
                expression,
                parameters,
                body,
                expected.as_ref(),
            ),
        };

        let met = expected
            .as_ref()
            .and_then(|expected| self.meet_by_mode(module_index, expression, expected, &inferred));
        if let Some((own, result)) = met {
            self.output
                .expression_types
                .insert(module.key(expression.id), own.clone());
            self.output.expressions.push(TypedExpression {
                node: module.key(expression.id),
                range: module.source.range(expression.span),
                ty: own,
            });
            return result;
        }
        let result = if let Some(expected) = expected {
            let coerced = self
                .state
                .coerced_expression
                .replace(module.key(expression.id));
            let result = self.unify(
                expected,
                inferred.clone(),
                module.source.range(expression.span),
                "expression context",
            );
            self.state.coerced_expression = coerced;
            result
        } else {
            inferred.clone()
        };
        // A closure or function coerced to an expected `dyn Fn` keeps its
        // own type; the coercion happens where it is used (03 §09.01).
        let result = match (self.resolve_type(&result), self.resolve_type(&inferred)) {
            (
                Type::DynamicFunction { .. },
                concrete @ (Type::Closure { .. } | Type::Function(..)),
            ) => concrete,
            (result, _) => result,
        };
        self.output
            .expression_types
            .insert(module.key(expression.id), result.clone());
        self.output.expressions.push(TypedExpression {
            node: module.key(expression.id),
            range: module.source.range(expression.span),
            ty: result.clone(),
        });
        result
    }

    /// The type of the literal `literal`, checked against its type's range.
    fn infer_literal(
        &mut self,
        module_index: usize,
        expression: &Expression,
        literal: &Literal,
        expected: Option<&Type>,
    ) -> Type {
        if let Some(ty) = self.literal_as_nominal(module_index, expression, expected) {
            return ty;
        }
        let ty = match self.open_literal_type(literal, expected) {
            Some(open) => open,
            None => self.literal_type_expecting(literal, expected),
        };
        if !std::mem::take(&mut self.state.negated_literal) {
            if let Literal::Integer(raw) = literal {
                // A literal pattern keeps its sign in its text: `-1`.
                let (raw, negative) = match raw.strip_prefix('-') {
                    Some(digits) => (digits, true),
                    None => (raw.as_str(), false),
                };
                self.check_integer_literal(module_index, raw, negative, &ty, expression.span);
            }
        }
        if let Literal::Float(raw) = literal {
            self.check_float_literal(module_index, raw, &ty, expression.span);
        }
        ty
    }

    /// A fresh literal variable for an unsuffixed number whose expected
    /// type is still unknown (`T` of `Option.Some { value: 41; }`, a
    /// closure's result): a later use fixes it, and phase 11 defaults it
    /// when none does (04 §11.01 "Type checker phases").
    fn open_literal_type(&mut self, literal: &Literal, expected: Option<&Type>) -> Option<Type> {
        let float = match literal {
            Literal::Integer(raw) if integer_suffix(raw).is_none() => false,
            Literal::Float(raw) if float_suffix(raw).is_none() => true,
            _ => return None,
        };
        let Type::Variable(unknown) = self.resolve_type(expected?) else {
            return None;
        };
        if self.deferred.literal_variables.contains_key(&unknown) {
            return None;
        }
        let ty = self.fresh_variable();
        if let Type::Variable(variable) = ty {
            self.deferred.literal_variables.insert(variable, float);
        }
        Some(ty)
    }

    /// `(a, b)`: each element against the expected one, if any.
    fn infer_tuple(
        &mut self,
        module_index: usize,
        elements: &[Expression],
        expected: Option<&Type>,
    ) -> Type {
        let expected = match expected.map(|ty| self.resolve_type(ty)) {
            Some(Type::Tuple(types)) if types.len() == elements.len() => types,
            _ => Vec::new(),
        };
        let types = elements
            .iter()
            .enumerate()
            .map(|(index, element)| {
                self.infer_expression(module_index, element, expected.get(index).cloned())
            })
            .collect();
        Type::Tuple(types)
    }

    /// `[a, b, c]` (02 §07.03.01): an `Array<T, 3>`. The elements unify to
    /// one `T`, the expected type's element type when there is one; an
    /// element of another type is T0002 on it. `[]` with no expected type
    /// is T0003.
    fn infer_array_literal(
        &mut self,
        module_index: usize,
        expression: &Expression,
        elements: &[Expression],
        expected: Option<&Type>,
    ) -> Type {
        let expected_element = match expected.map(|ty| self.resolve_type(ty)) {
            Some(Type::Named(key, arguments))
                if key.name == "Array" && key.module == [crate::project::PRELUDE_MODULE] =>
            {
                arguments.first().cloned()
            }
            _ => None,
        };
        if elements.is_empty() && expected_element.is_none() {
            let module = &self.project.modules[module_index];
            self.error(
                "T0003",
                "cannot infer the element type of `[]`: write the type, as in `let a: Array<i32, 0> = [];`",
                module.source.range(expression.span),
            );
            return Type::Error;
        }
        let element = expected_element.unwrap_or_else(|| self.fresh_variable());
        for value in elements {
            let ty = self.infer_expression(module_index, value, Some(element.clone()));
            let range = self.project.modules[module_index].source.range(value.span);
            self.unify(element.clone(), ty, range, "array element");
        }
        let element = self.resolve_type(&element);
        prelude_type("Array", vec![element, Type::Length(elements.len() as u64)])
    }

    /// `f::<A, B>`: a generic function with explicit type arguments.
    fn infer_turbofish(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        arguments: &[TypeExpression],
    ) -> Type {
        let module = &self.project.modules[module_index];
        match &value.kind {
            ExpressionKind::Name(_) => {
                let ty = self.name_type(module, value.id, expression.span, Some(arguments));
                // The name has the instantiated type too.
                self.output
                    .expression_types
                    .insert(module.key(value.id), ty.clone());
                self.output.expressions.push(TypedExpression {
                    node: module.key(value.id),
                    range: module.source.range(value.span),
                    ty: ty.clone(),
                });
                ty
            }
            // `Pair.pick::<bool>`: a generic method named as a value.
            ExpressionKind::Field {
                value: qualifier,
                name,
            } if self.is_type_qualifier(module, qualifier) => {
                let receiver = self.infer_expression(module_index, qualifier, None);
                let ty = match self.infer_method_value(
                    module_index,
                    value,
                    &receiver,
                    name,
                    None,
                    Some(arguments),
                ) {
                    Some(ty) => ty,
                    None => self.field_type(module_index, &receiver, name, value.span, true),
                };
                self.output
                    .expression_types
                    .insert(module.key(value.id), ty.clone());
                self.output.expressions.push(TypedExpression {
                    node: module.key(value.id),
                    range: module.source.range(value.span),
                    ty: ty.clone(),
                });
                ty
            }
            _ => {
                self.infer_expression(module_index, value, None);
                self.error(
                "T0035",
                "`::<…>` gives type arguments to a generic function, or to a generic method it calls: `p.pick::<bool>(x)`",
                module.source.range(expression.span),
            );
                Type::Error
            }
        }
    }

    /// The type of `operator operand`, other than `?`.
    fn infer_unary(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operator: &UnaryOperator,
        operand: &Expression,
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let negated_integer = match (&operator, &operand.kind) {
            (UnaryOperator::Negative, ExpressionKind::Literal(Literal::Integer(raw))) => Some(raw),
            _ => None,
        };
        self.state.negated_literal = negated_integer.is_some();
        // `-5` and `+5` pass a numeric expected type to the literal, and
        // the unknown that literal arms of a `match` share.
        let operand_expected = match operator {
            UnaryOperator::Negative | UnaryOperator::Positive => {
                self.number_hint(expected).or_else(|| {
                    expected
                        .filter(|ty| matches!(self.resolve_type(ty), Type::Variable(_)))
                        .cloned()
                })
            }
            // `&(x) => { … }` passes the `dyn Fn` it is borrowed as
            // to the lambda, which types its parameters from it.
            UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable
                if matches!(operand.kind, ExpressionKind::Lambda { .. }) =>
            {
                match expected.map(|ty| self.resolve_type(ty)) {
                    Some(Type::Reference { target, .. }) => Some(*target),
                    _ => None,
                }
            }
            _ => None,
        };
        // `&(move () => …)` coerced to a `&dyn Fn` is borrowed: its
        // owner drops it, not the `dyn` (O0019).
        let borrowed = matches!(
            operator,
            UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable
        );
        self.state.unify_borrowed += u32::from(borrowed);
        let previous = self.state.borrowed_operand;
        self.state.borrowed_operand = borrowed.then(|| module.key(operand.id));
        let operand_type = self.infer_expression(module_index, operand, operand_expected);
        self.state.borrowed_operand = previous;
        self.state.unify_borrowed -= u32::from(borrowed);
        if let Some(raw) = negated_integer {
            self.check_integer_literal(module_index, raw, true, &operand_type, expression.span);
        }
        let overloaded = operators::takes_operator_traits(&self.resolve_type(&operand_type));
        match operator {
            UnaryOperator::Not if overloaded => self.infer_unary_operator(
                module.key(expression.id),
                "Not",
                "!",
                &operand_type,
                module.source.range(expression.span),
            ),
            UnaryOperator::Negative if overloaded => self.infer_unary_operator(
                module.key(expression.id),
                "Neg",
                "-",
                &operand_type,
                module.source.range(expression.span),
            ),
            UnaryOperator::Not => self.infer_not(module_index, operand, operand_type),
            UnaryOperator::Positive | UnaryOperator::Negative => {
                self.require_numeric(
                    &operand_type,
                    module,
                    operand.span,
                    "unary numeric operator",
                );
                if *operator == UnaryOperator::Negative && negated_integer.is_none() {
                    self.require_signed(module_index, &operand_type, expression.span);
                }
                operand_type
            }
            UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable
                if self
                    .output
                    .argument_lambdas
                    .contains(&module.key(expression.id)) =>
            {
                Type::Reference {
                    mutable: *operator == UnaryOperator::BorrowMutable,
                    target: Box::new(operand_type),
                }
            }
            UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable => {
                self.borrow_type(module_index, operator, operand, operand_type)
            }
            // Checked by `infer_try` and `infer_mark` above.
            UnaryOperator::Try | UnaryOperator::Mut | UnaryOperator::Move => Type::Error,
            UnaryOperator::Dereference => {
                self.dereference_type(module_index, expression, &operand_type)
            }
        }
    }

    /// The type of `&operand` or `&mut operand`, which must be a place (a
    /// mutable one for `&mut`).
    fn borrow_type(
        &mut self,
        module_index: usize,
        operator: &UnaryOperator,
        operand: &Expression,
        operand_type: Type,
    ) -> Type {
        let module = &self.project.modules[module_index];
        if operand_type == Type::Error {
            // The operand's own error was reported.
            Type::Error
        } else if !self.is_local_place(module, operand)
            && (*operator == UnaryOperator::BorrowMutable
                || !self.is_immutable_global_place(module, operand))
        {
            self.error(
                "T0073",
                "a borrow expression must refer to a place",
                module.source.range(operand.span),
            );
            Type::Error
        } else {
            let mutable = *operator == UnaryOperator::BorrowMutable;
            if mutable && self.report_key_column_write(module_index, operand) {
                Type::Error
            } else if mutable && !self.is_mutable_place(module, operand) {
                self.error(
                    "T0073",
                    "a mutable borrow requires a mutable place",
                    module.source.range(operand.span),
                );
                Type::Error
            } else {
                Type::Reference {
                    mutable,
                    target: Box::new(operand_type),
                }
            }
        }
    }

    /// The type of `*operand`: a reference's target or a box's value.
    fn dereference_type(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operand_type: &Type,
    ) -> Type {
        let module = &self.project.modules[module_index];
        match self.resolve_type(operand_type) {
            Type::Reference { target, .. } => match super::names::unsized_name(&target) {
                Some(name) if self.state.borrowed_operand != Some(module.key(expression.id)) => {
                    self.error(
                        "T0061",
                        format!(
                            "`{name}` has no size of its own; use the view `{name}` itself, not its value"
                        ),
                        module.source.range(expression.span),
                    );
                    Type::Error
                }
                _ => *target,
            },
            // `*b` is the boxed or shared value.
            Type::Named(key, arguments)
                if read_through(&key).is_some() && !arguments.is_empty() =>
            {
                arguments[0].clone()
            }
            Type::Error => Type::Error,
            ty => {
                self.error(
                    "T0024",
                    format!("cannot dereference value of type `{}`", display_type(&ty)),
                    module.source.range(expression.span),
                );
                Type::Error
            }
        }
    }

    /// `condition ? then_value : else_value`.
    fn infer_conditional(
        &mut self,
        module_index: usize,
        expression: &Expression,
        (condition, then_value, else_value): (&Expression, &Expression, &Expression),
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        self.infer_expression(module_index, condition, Some(Type::Bool));
        let outer = std::mem::replace(
            &mut self.state.unguided_branch,
            expected.is_none().then(|| module.key(then_value.id)),
        );
        let then_type = self.infer_expression(module_index, then_value, expected.clone());
        let else_expected = expected
            .clone()
            .or_else(|| self.earlier_branch_type(std::slice::from_ref(&then_type)));
        self.state.unguided_branch = else_expected.is_none().then(|| module.key(else_value.id));
        let else_type = self.infer_expression(module_index, else_value, else_expected);
        self.state.unguided_branch = outer;
        let types = self.read_view_branches(
            module_index,
            vec![then_type, else_type],
            &[Some(then_value), Some(else_value)],
        );
        self.join_branches(
            types,
            module.source.range(expression.span),
            "conditional branches",
        )
    }

    /// The type of `value.name`: `Ok` to go on checking the expression,
    /// `Err` with its type when the field's check settled it.
    fn infer_field(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        name: &str,
        expected: Option<&Type>,
    ) -> Result<Type, Type> {
        // `i64.from`, `Box.new`: an operation the compiler types at its
        // call, named as a value (03 §09.01 rule 7).
        if let Some(ty) =
            self.infer_operation_value(module_index, expression, value, name, expected)
        {
            return Ok(ty);
        }
        let module = &self.project.modules[module_index];
        let value_key = module.key(value.id);
        let receiver = self.with_place_use(value_key, PlaceUse::Base, |this| {
            this.infer_expression(module_index, value, None)
        });
        // `t.f.x`: a subfield column of a flattened field.
        if self.output.flattened_columns.contains(&value_key) {
            return Err(self.flattened_subcolumn(module_index, expression, &receiver, name));
        }
        // `Square.area`: a method named as a value (03 §09.01).
        if self.is_type_qualifier(module, value) {
            if let Some(ty) =
                self.infer_method_value(module_index, expression, &receiver, name, expected, None)
            {
                return Ok(ty);
            }
        }
        let ty = self.field_type(
            module_index,
            &receiver,
            name,
            expression.span,
            self.is_type_qualifier(module, value),
        );
        self.check_table_field(module_index, expression, &receiver, name);
        Ok(ty)
    }

    /// `v[a..b]`: a sub-slice, an unsized place read or written through a
    /// `Slice<T>` or `SliceMut<T>` (02 §07.03). `Ok` to go on checking the expression,
    /// `Err` with its type when this check settled it.
    fn infer_slice(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        index: &Expression,
        expected: Option<&Type>,
    ) -> Result<Type, Type> {
        let module = &self.project.modules[module_index];
        let key = module.key(expression.id);
        // An argument, or a value met where a `&T` is wanted, is borrowed
        // after the check (02 §06.01.06).
        let lent = self.state.argument == Some(key)
            || expected.is_some_and(|ty| matches!(self.resolve_type(ty), Type::Reference { .. }));
        let value_type = self.with_place_use(module.key(value.id), PlaceUse::Base, |this| {
            this.infer_expression(module_index, value, None)
        });
        match &index.kind {
            ExpressionKind::Range { .. } => self.infer_range_ends(module_index, index),
            _ => {
                self.infer_expression(module_index, index, None);
            }
        }
        let target = unwrap_reference_type(self.resolve_type(&value_type));
        let range = module.source.range(expression.span);
        // `s[a..b]` of a `String` or `str`: a `str` of bytes `a`
        // to `b` (02 §07.03).
        let text = target == Type::Str
            || matches!(&target, Type::Named(key, _) if super::is_prelude_type(key, "String"));
        if text {
            if lent {
                return Ok(Type::Str);
            }
            if self.state.borrowed_operand == Some(key) {
                return Err(Type::Str);
            }
            self.error(
                "T0061",
                "`str` has no size of its own; give the text `s[a..b]` to a call, or bind it as `let part: str = s[a..b];`",
                range,
            );
            return Err(Type::Error);
        }
        Ok(match sequence_element(&target) {
            Some(element) => {
                let slice = prelude_type("Slice", vec![element]);
                if self.state.borrowed_operand == Some(key) || lent {
                    slice
                } else {
                    self.error(
                        "T0061",
                        "`Slice<T>` has no size of its own; give the sub-slice `v[a..b]` to a call, or bind it as a view: `let part: Slice<T> = v[a..b];`",
                        range,
                    );
                    Type::Error
                }
            }
            None => {
                if target != Type::Error {
                    self.error(
                        "T0012",
                        format!(
                            "`{}` can't be sliced: only a `Vec`, an `Array`, a `Slice`, a `String` or a `str` takes `[a..b]`",
                            display_type(&target)
                        ),
                        range,
                    );
                }
                Type::Error
            }
        })
    }

    /// `value[index]`: `Ok` to go on checking the expression, `Err` with
    /// its type when this check settled it.
    fn infer_index(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        index: &Expression,
    ) -> Result<Type, Type> {
        let module = &self.project.modules[module_index];
        let value_key = module.key(value.id);
        let value_type = self.with_place_use(value_key, PlaceUse::Base, |this| {
            this.infer_expression(module_index, value, None)
        });
        let target = unwrap_reference_type(self.resolve_type(&value_type));
        if tables::table_view(&target).is_some_and(|(view, _)| view == TableView::Table) {
            self.infer_expression(module_index, index, Some(Type::Usize));
            self.report_table_index(module.source.range(expression.span));
            return Err(Type::Error);
        }
        Ok(if operators::takes_operator_traits(&target) {
            // The one `Index` impl's `Idx` guides a literal index.
            let views = self.operator_views(&target, &operators::prelude_trait("Index"));
            let hint = match views.as_slice() {
                [(arguments, _)] => arguments.first().cloned(),
                _ => None,
            };
            let index_type = self.infer_expression(module_index, index, hint);
            let element = self.infer_index_operator(
                module.key(expression.id),
                &target,
                &index_type,
                module.source.range(expression.span),
            );
            // `t.f[i]` of a flattened field: a gathered element.
            if self.output.flattened_columns.contains(&value_key) {
                let text = module
                    .source
                    .slice(expression.span)
                    .unwrap_or("")
                    .to_owned();
                self.check_flattened_element(
                    module.key(expression.id),
                    &element,
                    module.source.range(expression.span),
                    &text,
                );
            }
            element
        } else {
            self.infer_expression(module_index, index, Some(Type::Usize));
            if target != Type::Error {
                self.error(
                    "T0012",
                    format!(
                        "`{}` can't be indexed: a `Vec`, an `Array`, a `Slice` or a type with an `Index` impl can",
                        display_type(&target)
                    ),
                    module.source.range(expression.span),
                );
            }
            Type::Error
        })
    }

    /// `if condition { … } else { … }` used as a value.
    fn infer_if(
        &mut self,
        module_index: usize,
        expression: &Expression,
        condition: &Expression,
        (then_block, else_block): (&Block, &Block),
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        self.infer_expression(module_index, condition, Some(Type::Bool));
        let then_tail = then_block.tail.as_ref().filter(|_| expected.is_none());
        let outer = std::mem::replace(
            &mut self.state.unguided_branch,
            then_tail.map(|tail| module.key(tail.id)),
        );
        let then_type = self.check_block_expecting(module_index, then_block, expected.clone());
        let else_expected = expected
            .clone()
            .or_else(|| self.earlier_branch_type(std::slice::from_ref(&then_type)));
        self.state.unguided_branch = else_block
            .tail
            .as_ref()
            .filter(|_| else_expected.is_none())
            .map(|tail| module.key(tail.id));
        let else_type = self.check_block_expecting(module_index, else_block, else_expected);
        self.state.unguided_branch = outer;
        let types = self.read_view_branches(
            module_index,
            vec![then_type, else_type],
            &[then_block.tail.as_deref(), else_block.tail.as_deref()],
        );
        self.join_branches(
            types,
            module.source.range(expression.span),
            "if-expression branches",
        )
    }

    /// Reports T0029 when an integer literal, negated if `negative`, does not
    /// fit its type.
    pub(crate) fn check_integer_literal(
        &mut self,
        module_index: usize,
        raw: &str,
        negative: bool,
        ty: &Type,
        span: Span,
    ) {
        if self.pending_literal(ty).is_some() {
            self.deferred
                .pending_literal_checks
                .push(literals::PendingLiteralCheck::Integer {
                    module_index,
                    raw: raw.to_owned(),
                    negative,
                    ty: ty.clone(),
                    span,
                });
            return;
        }
        let Some((max_positive, max_negative)) = integer_limits(ty) else {
            return;
        };
        let fits = integer_literal_value(raw).is_some_and(|value| {
            if negative {
                value <= max_negative
            } else {
                value <= max_positive
            }
        });
        if fits {
            return;
        }
        let module = &self.project.modules[module_index];
        let minimum = if max_negative == 0 {
            "0".to_owned()
        } else {
            format!("-{max_negative}")
        };
        let sign = if negative { "-" } else { "" };
        self.error(
            "T0029",
            format!(
                "integer literal `{sign}{raw}` is out of range for `{}` ({minimum} to {max_positive})",
                display_type(ty)
            ),
            module.source.range(span),
        );
    }

    /// Reports T0029 when a float literal is finite but too large for
    /// `f32`. A sign does not change whether it fits.
    pub(crate) fn check_float_literal(
        &mut self,
        module_index: usize,
        raw: &str,
        ty: &Type,
        span: Span,
    ) {
        if self.pending_literal(ty).is_some() {
            self.deferred
                .pending_literal_checks
                .push(literals::PendingLiteralCheck::Float {
                    module_index,
                    raw: raw.to_owned(),
                    ty: ty.clone(),
                    span,
                });
            return;
        }
        if self.resolve_type(ty) != (Type::Float { bits: 32 }) {
            return;
        }
        let digits = raw
            .strip_suffix(float_suffix(raw).unwrap_or(""))
            .unwrap_or(raw);
        let digits = digits.trim_start_matches(['-', '+']).replace('_', "");
        let Ok(value) = digits.parse::<f64>() else {
            return;
        };
        if !value.is_finite() || (value as f32).is_finite() {
            return;
        }
        let module = &self.project.modules[module_index];
        self.error(
            "T0029",
            format!("float literal `{raw}` is out of range for `f32`"),
            module.source.range(span),
        );
    }

    pub(crate) fn infer_binary(
        &mut self,
        module_index: usize,
        expression: &Expression,
        operator: crate::ast::BinaryOperator,
        (left, right): (&Expression, &Expression),
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        if operator == BinaryOperator::Pipeline {
            // `v |> sum` where `sum` names nothing in scope: `Vec.sum`
            // (06 §15.08 "Pipeline-directed names").
            if let Some(ty) = self.infer_open_stage(module_index, left, right, expected) {
                return ty;
            }
            // `lhs |> f(a)` is the call `f(lhs, a)` and `lhs |> f(a, $)`
            // is `f(a, lhs)` (03 §09.04), so a stage finds the same callees a
            // call does: `x |> Option.unwrapOr(0)` on a generic prelude
            // type, a bound's method, an overload.
            if let ExpressionKind::Call { callee, arguments } = &right.kind {
                let slot = arguments
                    .iter()
                    .position(|argument| matches!(argument.kind, ExpressionKind::Placeholder));
                let mut arguments = arguments.clone();
                match slot {
                    Some(slot) => arguments[slot] = left.clone(),
                    None => arguments.insert(0, left.clone()),
                }
                let mark = self.piped_mark(module_index, left, right);
                let outer = std::mem::replace(&mut self.state.piped_mark, mark);
                let ty = self.infer_call(module_index, right, callee, &arguments, expected);
                self.state.piped_mark = outer;
                return ty;
            }
            let left_type = self.infer_expression(module_index, left, None);
            return self.infer_pipeline_right(module_index, &left_type, right, expression.span);
        }
        let reads = !matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual);
        let (left_type, right_type) =
            self.infer_operands(operator, (left, right), expected, |this, operand, hint| {
                let ty = this.infer_expression(module_index, operand, hint);
                if reads {
                    this.read_operand(module_index, operand, ty)
                } else {
                    ty
                }
            });
        // `a == b` reads a reference whose other side is a value.
        let (left_type, right_type) = if reads {
            (left_type, right_type)
        } else {
            let is_reference =
                |this: &Self, ty: &Type| matches!(this.resolve_type(ty), Type::Reference { .. });
            match (
                is_reference(self, &left_type),
                is_reference(self, &right_type),
            ) {
                (true, false) => (self.read_operand(module_index, left, left_type), right_type),
                (false, true) => (
                    left_type,
                    self.read_operand(module_index, right, right_type),
                ),
                _ => (left_type, right_type),
            }
        };
        match operator {
            BinaryOperator::Or | BinaryOperator::And => {
                self.unify(
                    left_type,
                    Type::Bool,
                    module.source.range(left.span),
                    "boolean operator",
                );
                self.unify(
                    right_type,
                    Type::Bool,
                    module.source.range(right.span),
                    "boolean operator",
                );
                Type::Bool
            }
            BinaryOperator::Equal | BinaryOperator::NotEqual => {
                let keys = (module.key(left.id), module.key(right.id));
                self.infer_equality(
                    left_type,
                    right_type,
                    keys,
                    module.source.range(expression.span),
                )
            }
            BinaryOperator::Less
            | BinaryOperator::LessEqual
            | BinaryOperator::Greater
            | BinaryOperator::GreaterEqual => {
                let common = self.unify(
                    left_type,
                    right_type,
                    module.source.range(expression.span),
                    "comparison operands",
                );
                self.require_ordered(&common, module, expression.span);
                Type::Bool
            }
            BinaryOperator::Add
            | BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Remainder
                if operators::takes_operator_traits(&self.resolve_type(&left_type)) =>
            {
                self.infer_arithmetic_operator(
                    module.key(expression.id),
                    operator,
                    &left_type,
                    &right_type,
                    module.source.range(expression.span),
                )
            }
            BinaryOperator::Add
            | BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Remainder => {
                let common = self.unify(
                    left_type,
                    right_type,
                    module.source.range(expression.span),
                    "arithmetic operands",
                );
                self.require_numeric(&common, module, expression.span, "arithmetic operator");
                common
            }
            BinaryOperator::BitAnd
            | BinaryOperator::BitOr
            | BinaryOperator::BitXor
            | BinaryOperator::ShiftLeft
            | BinaryOperator::ShiftRight => self.infer_bit_operator(
                module_index,
                expression,
                operator,
                (left, right),
                (left_type, right_type),
            ),
            BinaryOperator::Pipeline => unreachable!(),
        }
    }

    /// `a == b` and `a != b`: both operands of one type with `Eq`, or a
    /// `String` and a `&str` in either order, compared by their text
    /// (02 §07.06.05).
    fn infer_equality(
        &mut self,
        left: Type,
        right: Type,
        keys: (NodeKey, NodeKey),
        range: SourceRange,
    ) -> Type {
        // A view of either is its text too: `r == "red"` with
        // `r: View<String>`.
        // `(is a String, views to read through to the String or the str)`.
        let text = |ty: &Type| {
            let mut ty = ty;
            let mut depth = 0;
            while let Type::Reference { target, .. } = ty {
                ty = target;
                depth += 1;
            }
            match ty {
                Type::Named(key, _) if is_prelude_type(key, "String") => Some((true, depth)),
                Type::Str if depth > 0 => Some((false, depth - 1)),
                _ => None,
            }
        };
        let (resolved_left, resolved_right) = (self.resolve_type(&left), self.resolve_type(&right));
        if let (Some((a, left_depth)), Some((b, right_depth))) =
            (text(&resolved_left), text(&resolved_right))
        {
            if a != b {
                for (key, depth) in [(keys.0, left_depth), (keys.1, right_depth)] {
                    let elaboration = match depth {
                        0 => continue,
                        1 => Elaboration::Read,
                        depth => Elaboration::ReadThrough(depth),
                    };
                    self.output.elaborations.entry(key).or_insert(elaboration);
                }
                return Type::Bool;
            }
        }
        // A view of a value that isn't `Copy` compares with the value it
        // views, in place (02 §06.01.06 "Modes").
        let viewed = |this: &Self, ty: &Type| this.looked_through(ty) != this.resolve_type(ty);
        let (left, right) = match (viewed(self, &left), viewed(self, &right)) {
            (true, false) => (self.looked_through(&left), right),
            (false, true) => (left, self.looked_through(&right)),
            _ => (left, right),
        };
        let common = self.unify(left, right, range.clone(), "equality operands");
        self.require_eq(&common, range);
        Type::Bool
    }

    /// Infers both operands of a non-pipeline binary operator. A number
    /// literal operand takes its type from the other operand, inferred
    /// first, so `x + 1` with `x: u8` adds two `u8`s (06
    /// §15.09). With two literal operands, an arithmetic operator
    /// passes its own expected type down: `let k: u64 = 2 * 3;`.
    fn infer_operands(
        &mut self,
        operator: BinaryOperator,
        (left, right): (&Expression, &Expression),
        expected: Option<&Type>,
        mut infer: impl FnMut(&mut Self, &Expression, Option<Type>) -> Type,
    ) -> (Type, Type) {
        let arithmetic = matches!(
            operator,
            BinaryOperator::Add
                | BinaryOperator::Subtract
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Remainder
                | BinaryOperator::BitAnd
                | BinaryOperator::BitOr
                | BinaryOperator::BitXor
                | BinaryOperator::ShiftLeft
                | BinaryOperator::ShiftRight
        );
        let equality = matches!(operator, BinaryOperator::Equal | BinaryOperator::NotEqual);
        // A literal compared with a reference is compared with the value
        // it reads (02 §06.01.06).
        let numeric = |this: &Self, ty: Option<&Type>| match ty.map(|ty| this.resolve_type(ty)) {
            Some(Type::Reference { target, .. }) if equality => this.number_hint(Some(&target)),
            _ => this.number_hint(ty),
        };
        let outer = if arithmetic {
            numeric(self, expected)
        } else {
            None
        };
        let dot_variant = |operand: &Expression| {
            equality && matches!(operand.kind, ExpressionKind::Variant { .. })
        };
        let hint = |this: &Self, operand: &Expression, other: Option<&Type>| {
            // `c == .Red`: the variant takes the other side's union (01
            // §05.03 "Cheap variants").
            if dot_variant(operand) {
                return other.map(|ty| this.looked_through(ty));
            }
            if !is_number_literal(operand) {
                return None;
            }
            // A hint of the wrong kind (a float for `1`) is not passed:
            // the operator's own check reports the mismatch once.
            // `fraction + 2` with `when Add<i64>`: the impl's `Rhs`.
            let overloaded = || {
                let (trait_name, _) = operators::arithmetic_trait(operator)?;
                this.literal_operand_hint(other?, trait_name, has_float_literal(operand))
            };
            numeric(this, other)
                .or_else(|| outer.clone())
                .filter(|ty| this.is_float_hint(ty) == has_float_literal(operand))
                .or_else(overloaded)
        };
        // `x << 3`: the left operand's type is the result's, and an
        // unsuffixed amount is a `u32` unless an impl takes another `Rhs`
        // (01 §05.04.08).
        if super::bits::is_shift(operator) {
            let left_hint = if is_number_literal(left) {
                outer.clone()
            } else {
                None
            };
            let left_type = infer(self, left, left_hint);
            let right_hint = is_number_literal(right).then(|| {
                operators::arithmetic_trait(operator)
                    .and_then(|(trait_name, _)| {
                        self.literal_operand_hint(&left_type, trait_name, has_float_literal(right))
                    })
                    .unwrap_or(super::bits::SHIFT_AMOUNT)
            });
            let right_type = infer(self, right, right_hint);
            return (left_type, right_type);
        }
        if (is_number_literal(left) || dot_variant(left))
            && !(is_number_literal(right) || dot_variant(right))
        {
            let right_type = infer(self, right, None);
            let left_hint = hint(self, left, Some(&right_type));
            let left_type = infer(self, left, left_hint);
            (left_type, right_type)
        } else {
            let left_hint = hint(self, left, None);
            let left_type = infer(self, left, left_hint);
            let right_hint = hint(self, right, Some(&left_type));
            let right_type = infer(self, right, right_hint);
            (left_type, right_type)
        }
    }

    /// `lhs |> f`: `f` is a one-argument function value. A stage written as
    /// a call is inferred as that call (`infer_binary`).
    pub(crate) fn infer_pipeline_right(
        &mut self,
        module_index: usize,
        input: &Type,
        right: &Expression,
        span: Span,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let callee_type = self.infer_expression(module_index, right, None);
        match self.stage_signature(&callee_type) {
            Some((parameters, result)) if parameters.len() == 1 => {
                self.unify(
                    input.clone(),
                    parameters[0].clone(),
                    module.source.range(span),
                    "pipeline input",
                );
                result
            }
            _ => {
                self.error(
                    "T0004",
                    "pipeline stage must be a one-argument function or call",
                    module.source.range(right.span),
                );
                Type::Error
            }
        }
    }

    /// How a pipeline stage of type `ty` is called: a function, a closure,
    /// or a value with an `Fn` bound.
    fn stage_signature(&self, ty: &Type) -> Option<(Vec<Type>, Type)> {
        match self.resolve_type(ty) {
            Type::Function(parameters, result)
            | Type::Closure {
                parameters, result, ..
            } => Some((parameters, *result)),
            other => self.fn_bound_signature(&other),
        }
    }

    /// The type of the call `call`. With a `$` argument it is a partial
    /// application: a closure taking one parameter per `$`, in order.
    pub(crate) fn infer_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        arguments: &[Expression],
        expected: Option<&Type>,
    ) -> Type {
        // `Option.Some(n)`: a variant built by position (01 §05.03).
        if let Some(variant) = self.variant_callee(module_index, callee) {
            return self.infer_positional_variant(module_index, call, variant, arguments, expected);
        }
        let span = call.span;
        let module = &self.project.modules[module_index];
        let pending_since = self.deferred.pending_instantiations.len();
        // `p.pick::<bool>(x)`: a method call with a turbofish.
        let (callee, explicit) = match &callee.kind {
            ExpressionKind::Turbofish { value, arguments }
                if matches!(value.kind, ExpressionKind::Field { .. }) =>
            {
                (value.as_ref(), Some(arguments.as_slice()))
            }
            _ => (callee, None),
        };
        let callee_type =
            match self.infer_callee(module_index, call, callee, explicit, arguments, expected) {
                Ok(ty) => ty,
                Err(ty) => return ty,
            };
        let Some((parameters, result)) =
            self.call_signature(module_index, callee, callee_type, arguments)
        else {
            return Type::Error;
        };
        if parameters.len() != arguments.len() {
            self.error(
                "T0005",
                format!(
                    "function expects {} arguments, got {}",
                    parameters.len(),
                    arguments.len()
                ),
                module.source.range(span),
            );
        }
        self.expect_call_result(
            module.key(call.id),
            &result,
            expected,
            module.source.range(span),
        );
        let placeholders = if self.is_table_lookup(module_index, callee, arguments) {
            self.infer_lookup_arguments(module_index, arguments, &parameters)
        } else {
            self.infer_arguments(module_index, arguments, &parameters)
        };
        // The impls of a generic callee's bounds fix more of its type
        // arguments: `E` in `S: Sequence<Item = E>`.
        self.apply_bound_equations(pending_since);
        self.unify_lookup_key(module_index, callee, arguments);
        if self.reads_asset(module_index, callee) {
            self.check_asset_name(module_index, call, arguments);
        }
        if placeholders.is_empty() {
            return result;
        }
        Type::Closure {
            lambda: self.project.modules[module_index].key(call.id),
            parameters: placeholders,
            result: Box::new(result),
            generics: self.enclosing_generic_arguments(),
        }
    }

    /// The type of a call's callee: `Ok` to go on checking the call, `Err`
    /// with the call's type when the callee's check settled the whole call.
    fn infer_callee(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        explicit: Option<&[TypeExpression]>,
        arguments: &[Expression],
        expected: Option<&Type>,
    ) -> Result<Type, Type> {
        let span = call.span;
        let module = &self.project.modules[module_index];
        // `Length.from(x)`, `f32.from(len)`, `Vec.view(s)`: the calls a
        // nominal type answers (01 §05.07).
        if let ExpressionKind::Field { value, name } = &callee.kind {
            if explicit.is_none() && self.may_be_nominal_call(module_index, value, name, arguments)
            {
                if let Some(ty) =
                    self.infer_nominal_call(module_index, call, value, name, &arguments[0])
                {
                    self.expect_call_result(
                        module.key(call.id),
                        &ty,
                        expected,
                        module.source.range(span),
                    );
                    return Err(ty);
                }
            }
        }
        let ty = match &callee.kind {
            // `Box.new(value)` and its allocator-aware forms: the only ways
            // to build a box (02 §07.06).
            ExpressionKind::Field { value, name }
                if super::is_box_constructor_name(name) && self.names_box(module, value) =>
            {
                self.box_constructor_type(module_index, callee, value, name)?
            }
            // `Status.toRepr(s)`: a union's numeric code.
            ExpressionKind::Field { value, name }
                if explicit.is_none() && self.names_union_for(module, value, name).is_some() =>
            {
                let union = self
                    .names_union_for(module, value, name)
                    .expect("checked the qualifier");
                let ty = self.infer_repr_call(module_index, call, callee, name, union, arguments);
                self.expect_call_result(
                    module.key(call.id),
                    &ty,
                    expected,
                    module.source.range(span),
                );
                return Err(ty);
            }
            // `Keyword.toText(k)`: a string literal union's text.
            ExpressionKind::Field { value, name }
                if explicit.is_none()
                    && self.names_text_union_for(module, value, name).is_some() =>
            {
                let union = self
                    .names_text_union_for(module, value, name)
                    .expect("checked the qualifier");
                let ty = self.infer_text_call(module_index, call, name, union, arguments);
                self.expect_call_result(
                    module.key(call.id),
                    &ty,
                    expected,
                    module.source.range(span),
                );
                return Err(ty);
            }
            // `i32.from(x)`: a numeric conversion.
            ExpressionKind::Field { value, name }
                if conversions::CONVERSIONS.contains(&name.as_str())
                    && explicit.is_none()
                    && self
                        .names_number_type(module, value)
                        .is_some_and(|target| self.method_type(&target, name).is_none()) =>
            {
                let target = self
                    .names_number_type(module, value)
                    .expect("checked the qualifier");
                let ty = self.infer_conversion(module_index, call, callee, name, target, arguments);
                self.expect_call_result(
                    module.key(call.id),
                    &ty,
                    expected,
                    module.source.range(span),
                );
                return Err(ty);
            }
            // `i32.floor(x)`: a float rounded into an integer type.
            ExpressionKind::Field { value, name }
                if conversions::ROUNDINGS.contains(&name.as_str())
                    && explicit.is_none()
                    && self
                        .names_number_type(module, value)
                        .is_some_and(|target| self.method_type(&target, name).is_none()) =>
            {
                let target = self
                    .names_number_type(module, value)
                    .expect("checked the qualifier");
                let ty = self.infer_rounding(module_index, call, callee, name, target, arguments);
                self.expect_call_result(
                    module.key(call.id),
                    &ty,
                    expected,
                    module.source.range(span),
                );
                return Err(ty);
            }
            ExpressionKind::Field { value, name } => self.infer_method_callee(
                module_index,
                call,
                callee,
                value,
                name,
                explicit,
                arguments,
            )?,
            _ => self.infer_expression(module_index, callee, None),
        };
        Ok(ty)
    }

    /// The type of `value.name` named as a value when the compiler types
    /// that operation at its call: a number conversion (`i64.from`) or a
    /// box constructor (`Box.new`). `None` for any other name.
    fn infer_operation_value(
        &mut self,
        module_index: usize,
        expression: &Expression,
        value: &Expression,
        name: &str,
        expected: Option<&Type>,
    ) -> Option<Type> {
        if self.reads_asset(module_index, expression) {
            let module = &self.project.modules[module_index];
            self.error(
                "T0098",
                "the asset's name must be a string literal, so the checker knows the file: call `Asset.bytes(\"logo\")` instead of naming it as a value".to_owned(),
                module.source.range(expression.span),
            );
            return Some(Type::Error);
        }
        let module = &self.project.modules[module_index];
        if name == "of" && self.names_raw_pointer(module, value) {
            self.error(
                "T0101",
                "`of` takes the address of the place it's given, and a function value gets a copy: call it on the place, `Pointer.of(x)`".to_owned(),
                module.source.range(expression.span),
            );
            return Some(Type::Error);
        }
        if conversions::CONVERSIONS.contains(&name) {
            if let Some(target) = self
                .names_number_type(module, value)
                .filter(|target| self.method_type(target, name).is_none())
            {
                return Some(self.infer_conversion_value(
                    module_index,
                    expression,
                    name,
                    target,
                    expected,
                ));
            }
        }
        if super::is_box_constructor_name(name) && self.names_box(module, value) {
            let range = module.source.range(expression.span);
            let ty = self
                .box_constructor_type(module_index, expression, value, name)
                .unwrap_or_else(|ty| ty);
            // The element type comes from the expected `Fn` type.
            self.fill_from_expected_function(&ty, expected, range);
            return Some(ty);
        }
        None
    }

    /// The type of the callee `Box.new` or one of its allocator-aware
    /// forms: the only ways to build a box (02 §07.06).
    fn box_constructor_type(
        &mut self,
        module_index: usize,
        callee: &Expression,
        value: &Expression,
        name: &str,
    ) -> Result<Type, Type> {
        let module = &self.project.modules[module_index];
        let key = self
            .references
            .get(&module.key(value.id))
            .and_then(global_reference)
            .cloned()
            .expect("names_box checked the reference");
        let range = module.source.range(callee.span);
        let boxed = self.instantiate_named(&key, range.clone());
        let Type::Named(_, arguments) = &boxed else {
            return Err(Type::Error);
        };
        let [element, allocator] = arguments.as_slice() else {
            return Err(Type::Error);
        };
        let (element, allocator) = (element.clone(), allocator.clone());
        let in_allocator = name.ends_with("In");
        if !in_allocator {
            // `Box.new` and `Box.tryNew` use the global allocator.
            self.unify(
                allocator.clone(),
                prelude_type("Global", Vec::new()),
                range,
                "the allocator",
            );
        }
        let mut parameters = vec![element.clone()];
        if in_allocator {
            parameters.push(Type::Reference {
                mutable: false,
                target: Box::new(allocator.clone()),
            });
        }
        self.output.allocations.insert(
            module.key(callee.id),
            super::Allocation {
                range: module.source.range(callee.span),
                allocator: if in_allocator {
                    allocator.clone()
                } else {
                    prelude_type("Global", Vec::new())
                },
                fallible: name.starts_with("try"),
            },
        );
        let result = if name.starts_with("try") {
            prelude_type(
                "Result",
                vec![boxed.clone(), prelude_type("AllocError", vec![element])],
            )
        } else {
            boxed.clone()
        };
        Ok(Type::Function(parameters, Box::new(result)))
    }

    /// The parameters and result of a callee of type `callee_type`. `None`
    /// when it can't be called: the arguments are then checked alone.
    fn call_signature(
        &mut self,
        module_index: usize,
        callee: &Expression,
        callee_type: Type,
        arguments: &[Expression],
    ) -> Option<(Vec<Type>, Type)> {
        let module = &self.project.modules[module_index];
        let callee_type = self.resolve_type(&callee_type);
        Some(match callee_type {
            ref callable if callable_parts(callable).is_some() => {
                callable_parts(callable).expect("checked callable")
            }
            // Through an `Fn` bound.
            ref bounded if self.fn_bound_signature(bounded).is_some() => {
                self.fn_bound_signature(bounded).expect("checked bound")
            }
            Type::Variable(variable) => {
                let parameters = (0..arguments.len())
                    .map(|_| self.fresh_variable())
                    .collect::<Vec<_>>();
                let result = self.fresh_variable();
                self.bind_variable(
                    variable,
                    Type::Function(parameters.clone(), Box::new(result.clone())),
                );
                (parameters, result)
            }
            Type::Error => {
                for argument in arguments {
                    self.infer_expression(module_index, argument, None);
                }
                return None;
            }
            other => {
                self.error(
                    "T0004",
                    format!("value of type `{}` is not callable", display_type(&other)),
                    module.source.range(callee.span),
                );
                for argument in arguments {
                    self.infer_expression(module_index, argument, None);
                }
                return None;
            }
        })
    }

    /// Notes an unmarked named place given to `parameter`: a `move` mark
    /// states it when the parameter takes a value that isn't `Copy` (02
    /// §06.01.06 "Marks at a call").
    fn note_given_place(
        &mut self,
        module_index: usize,
        argument: &Expression,
        parameter: Option<Type>,
    ) {
        let module = &self.project.modules[module_index];
        if let Some(parameter) = parameter {
            if matches!(
                argument.kind,
                ExpressionKind::Name(_) | ExpressionKind::Field { .. }
            ) && self.is_local_place(module, argument)
            {
                let key = module.key(argument.id);
                self.output.given_places.push((key, parameter));
            }
        }
    }

    /// Checks each argument against its parameter. Returns the types of
    /// the `$` arguments, in order.
    /// The arguments of `Table.find(t, key)` or `Table.range(t, prefix)`:
    /// the table first, then the key against the columns its written
    /// shape names, so its literals take the columns' types (02 §07.02.06).
    fn infer_lookup_arguments(
        &mut self,
        module_index: usize,
        arguments: &[Expression],
        parameters: &[Type],
    ) -> Vec<Type> {
        let mut placeholders =
            self.infer_arguments(module_index, &arguments[..1], &parameters[..1]);
        let expected = self.lookup_key_expected(module_index, &arguments[0], &arguments[1]);
        if let Some(expected) = expected {
            // A key is read, so its parameter is a view of `K`.
            let key = match self.resolve_type(&parameters[1]) {
                Type::Reference { target, .. } => *target,
                other => other,
            };
            let module = &self.project.modules[module_index];
            let range = module.source.range(arguments[1].span);
            self.unify(key, expected, range, "a sorted table's key");
        }
        placeholders.extend(self.infer_arguments(module_index, &arguments[1..], &parameters[1..]));
        placeholders
    }

    fn infer_arguments(
        &mut self,
        module_index: usize,
        arguments: &[Expression],
        parameters: &[Type],
    ) -> Vec<Type> {
        let mut placeholders = Vec::new();
        for (index, argument) in arguments.iter().enumerate() {
            let parameter = parameters.get(index).cloned();
            if let Some(Type::Variable(variable)) =
                parameter.as_ref().map(|ty| self.resolve_type(ty))
            {
                if self.variable_fn_bound(variable).is_some() {
                    let module = &self.project.modules[module_index];
                    self.output
                        .fn_bound_arguments
                        .insert(module.key(argument.id));
                    // A dropped mark leaves its operand as the argument.
                    if let ExpressionKind::Unary {
                        operator: UnaryOperator::Move | UnaryOperator::Mut,
                        operand,
                    } = &argument.kind
                    {
                        self.output
                            .fn_bound_arguments
                            .insert(module.key(operand.id));
                    }
                }
            }
            if let ExpressionKind::Unary {
                operator: UnaryOperator::BorrowShared | UnaryOperator::BorrowMutable,
                operand,
            } = &argument.kind
            {
                if matches!(operand.kind, ExpressionKind::Lambda { .. }) {
                    let key = self.project.modules[module_index].key(argument.id);
                    self.output.argument_lambdas.insert(key);
                }
            }
            let previous = self
                .state
                .argument
                .replace(self.project.modules[module_index].key(argument.id));
            let given = parameter.clone();
            let ty = match self.lent_temporary(argument, parameter.as_ref()) {
                Some(target) => {
                    let ty = self.infer_expression(module_index, argument, Some(target));
                    let key = self.project.modules[module_index].key(argument.id);
                    self.output
                        .elaborations
                        .insert(key, Elaboration::Borrow { mutable: false });
                    ty
                }
                None => self.infer_expression(module_index, argument, parameter),
            };
            self.state.argument = previous;
            self.note_given_place(module_index, argument, given);
            if matches!(argument.kind, ExpressionKind::Placeholder) {
                placeholders.push(ty);
            }
        }
        placeholders
    }

    /// The type a record, tuple, lambda or literal variant is checked
    /// against when it is given to a read parameter: it is lent for the
    /// call, and the parameter's type, not the reference, says what it
    /// builds (02 §06.01.06 "Modes").
    fn lent_temporary(&self, argument: &Expression, parameter: Option<&Type>) -> Option<Type> {
        let Type::Reference {
            mutable: false,
            target,
        } = self.resolve_type(parameter?)
        else {
            return None;
        };
        if self.literal_variant_type(argument, Some(&target)).is_some() {
            return Some(*target);
        }
        if !matches!(
            argument.kind,
            ExpressionKind::Record { .. }
                | ExpressionKind::Tuple(_)
                | ExpressionKind::Lambda { .. }
        ) {
            return None;
        }
        let unsized_target = matches!(
            self.resolve_type(&target),
            Type::DynamicFunction { .. } | Type::DynamicTrait { .. } | Type::Str
        );
        (!unsized_target).then_some(*target)
    }

    /// `name` of the `dyn Trait` a `Box<dyn Trait>` holds, when the box
    /// itself has no method `name` (01 §05.04.05).
    fn boxed_dynamic_method(
        &mut self,
        resolved: &Type,
        name: &str,
    ) -> Option<super::bounds::Candidate> {
        let Type::Named(key, arguments) = resolved else {
            return None;
        };
        if read_through(key).is_none() || self.has_method(key, name) {
            return None;
        }
        let inner = unwrap_reference_type(self.resolve_type(arguments.first()?));
        if !matches!(inner, Type::DynamicTrait { .. }) {
            return None;
        }
        self.dynamic_trait_method(&inner, name)
    }

    /// The type of the callee `value.name` of a method call: `Ok` to go
    /// on checking the call, `Err` with the call's type when the callee's
    /// check settled the whole call (an overloaded call, an error).
    #[allow(clippy::too_many_arguments)]
    fn infer_method_callee(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        value: &Expression,
        name: &str,
        explicit: Option<&[TypeExpression]>,
        arguments: &[Expression],
    ) -> Result<Type, Type> {
        let module = &self.project.modules[module_index];
        let ty = {
            self.note_table_call(module_index, call, callee, arguments);
            let receiver = self.with_place_use(module.key(value.id), PlaceUse::Receiver, |this| {
                this.infer_expression(module_index, value, None)
            });
            if name == "drop" && self.method_type(&receiver, name).is_some() {
                self.error(
                    "O0009",
                    "destructors are invoked automatically and cannot be called directly",
                    module.source.range(callee.span),
                );
            }
            let type_qualifier = self.is_type_qualifier(module, value);
            let resolved = unwrap_pointer_type(self.resolve_type(&receiver), &|key| {
                self.has_method(key, name)
            });
            // Through a type parameter's bounds.
            if let Type::Parameter {
                node,
                name: parameter,
                ..
            } = &resolved
            {
                let range = module.source.range(callee.span);
                let mut candidates = self.bound_methods(
                    *node,
                    name,
                    &range,
                    explicit.map(|written| (written, module)),
                    module.key(callee.id),
                );
                // A blanket impl whose bounds the parameter's meet: `x.loud()` with `T: Show`.
                let blanket: Vec<ImplMethod> = if candidates.is_empty() {
                    self.generic_impl_methods(&resolved, name)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|method| {
                            method.blanket
                                && self.impl_bounds_hold(
                                    &method.impl_parameters,
                                    &HashMap::from([(method.impl_parameters[0], resolved.clone())]),
                                    0,
                                )
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                match candidates.len() {
                    0 if !blanket.is_empty() => self.generic_impl_callee(
                        module_index,
                        call,
                        callee,
                        name,
                        &receiver,
                        blanket,
                        explicit,
                        arguments,
                    )?,
                    0 => {
                        self.report_missing_bound_method(parameter, name, range);
                        for argument in arguments {
                            self.infer_expression(module_index, argument, None);
                        }
                        return Err(Type::Error);
                    }
                    1 => {
                        let candidate = candidates.remove(0);
                        self.record_bound_receiver(module_index, callee, candidate.receiver);
                        self.record_method_call(module_index, callee, &candidate);
                        candidate.ty
                    }
                    _ => {
                        return Err(self.infer_overloaded_call(
                            module_index,
                            call,
                            callee,
                            name,
                            candidates,
                            arguments,
                        ))
                    }
                }
            } else if let Some(candidate) = self
                .dynamic_trait_method(&resolved, name)
                .or_else(|| self.boxed_dynamic_method(&resolved, name))
            {
                // Through a `dyn Trait`, or the one a `Box` holds (01 §05.04.05).
                self.record_bound_receiver(module_index, callee, candidate.receiver);
                self.record_method_call(module_index, callee, &candidate);
                candidate.ty
            } else if let Some(mut candidates) = self.predicate_methods(
                &resolved,
                name,
                &module.source.range(callee.span),
                explicit.map(|written| (written, module)),
                module.key(callee.id),
            ) {
                // Through a `where` predicate on the receiver's type.
                if candidates.len() == 1 {
                    let candidate = candidates.remove(0);
                    self.record_bound_receiver(module_index, callee, candidate.receiver);
                    self.record_method_call(module_index, callee, &candidate);
                    candidate.ty
                } else {
                    return Err(self.infer_overloaded_call(
                        module_index,
                        call,
                        callee,
                        name,
                        candidates,
                        arguments,
                    ));
                }
            } else if let Some(methods) = self.generic_impl_methods(&resolved, name) {
                // A generic impl or method, a blanket impl, or impls
                // told apart by the receiver. A box's
                // method is its value's.
                self.generic_impl_callee(
                    module_index,
                    call,
                    callee,
                    name,
                    &resolved,
                    methods,
                    explicit,
                    arguments,
                )?
            } else if explicit.is_some() {
                self.error(
                    "T0035",
                    format!(
                        "`::<…>` gives type arguments to a generic method, and `{name}` takes none"
                    ),
                    module.source.range(callee.span),
                );
                for argument in arguments {
                    self.infer_expression(module_index, argument, None);
                }
                return Err(Type::Error);
            } else if let Some(candidates) = self.impl_overloads(&resolved, name) {
                return Err(self.infer_overloaded_call(
                    module_index,
                    call,
                    callee,
                    name,
                    candidates,
                    arguments,
                ));
            } else {
                if !type_qualifier
                    && self.impl_receiver_mode(&resolved, name) == Some(ReceiverMode::Mutable)
                {
                    self.check_mutable_receiver(module_index, value, name);
                }
                let deferred = self.deferred.field_constraints.len();
                // `a.cmp(&b)` on a builtin type.
                let builtin = if type_qualifier || self.method_type(&receiver, name).is_some() {
                    None
                } else {
                    self.builtin_trait_method(
                        &resolved,
                        name,
                        &module.source.range(callee.span),
                        module.key(callee.id),
                    )
                };
                if let Some(candidate) = builtin {
                    self.record_bound_receiver(module_index, callee, candidate.receiver);
                    self.record_method_call(module_index, callee, &candidate);
                    candidate.ty
                } else {
                    if let Some((via, origin)) = self.concrete_method(&resolved, name) {
                        self.record_method_call(
                            module_index,
                            callee,
                            &super::bounds::Candidate {
                                origin,
                                ty: Type::Error,
                                receiver: None,
                                via,
                                arguments: Vec::new(),
                            },
                        );
                    }
                    let ty = match self.method_type(&receiver, name) {
                        // `Circle.describe(&c)`: the receiver is the first
                        // argument, as for a method value (03 §09.01).
                        Some(ty) if type_qualifier => {
                            let mode = self.impl_receiver_mode(&resolved, name);
                            super::names::with_receiver(ty, &resolved, mode)
                        }
                        Some(ty) => {
                            self.check_receiver_taken(module_index, value, &resolved, name);
                            ty
                        }
                        // A field that holds a function value, `(job.run)()`:
                        // lowering calls through its type (03 §09.01).
                        None => {
                            let ty = self.field_type(
                                module_index,
                                &receiver,
                                name,
                                callee.span,
                                type_qualifier,
                            );
                            self.output
                                .expression_types
                                .insert(module.key(callee.id), ty.clone());
                            self.output.expressions.push(TypedExpression {
                                node: module.key(callee.id),
                                range: module.source.range(callee.span),
                                ty: ty.clone(),
                            });
                            ty
                        }
                    };
                    // The receiver's type is still open: keep what a bound's
                    // method needs if it turns out to be a type parameter.
                    if !type_qualifier && self.deferred.field_constraints.len() > deferred {
                        let receiver = self.receiver_facts(module_index, value);
                        if let Some(constraint) = self.deferred.field_constraints.last_mut() {
                            constraint.call = Some(DeferredCall {
                                site: module.key(callee.id),
                                receiver,
                            });
                        }
                    }
                    ty
                }
            }
        };
        Ok(ty)
    }

    /// A generic call's result takes the expected type before its
    /// arguments are checked, so they see what it fixes: `let x: u8 =
    /// id(1);`. A result that doesn't fit is left
    /// for the caller's own check to report. A `dyn` expected type is left
    /// alone: a closure coerces to it only where it is used.
    fn expect_call_result(
        &mut self,
        call: NodeKey,
        result: &Type,
        expected: Option<&Type>,
        range: SourceRange,
    ) {
        let Some(expected) = expected else {
            return;
        };
        // A call lent to a parameter that reads it gives the read type, as a
        // literal does: `read::<Meters>(make())` makes a `Meters` and lends
        // it (02 §06.01.06).
        let read = match self.resolve_type(expected) {
            Type::Reference {
                mutable: false,
                target,
            } if self.state.argument == Some(call)
                && matches!(self.resolve_type(result), Type::Variable(_)) =>
            {
                Some(*target)
            }
            _ => None,
        };
        let expected = read.as_ref().unwrap_or(expected);
        let mut open = BTreeSet::new();
        unresolved_variables(&self.resolve_type(result), &mut open);
        if open.is_empty() || has_dynamic(&self.resolve_type(expected)) {
            return;
        }
        let reported = self.output.diagnostics.len();
        let trial = self.begin_trial();
        self.unify(expected.clone(), result.clone(), range, "call result");
        if self.output.diagnostics.len() > reported {
            self.output.diagnostics.truncate(reported);
            self.undo_trial(trial);
        } else {
            self.keep_trial(trial);
        }
    }

    pub(crate) fn infer_record(
        &mut self,
        module_index: usize,
        expression: &Expression,
        type_path: Option<&[String]>,
        initializers: &[RecordInitializer],
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let explicit_key = type_path.and_then(|_| {
            self.references
                .get(&module.key(expression.id))
                .and_then(global_reference)
                .cloned()
        });
        self.infer_record_of(
            module_index,
            expression,
            explicit_key,
            initializers,
            expected,
        )
    }

    /// A record of the type `explicit_key` names, or of the expected type.
    pub(crate) fn infer_record_of(
        &mut self,
        module_index: usize,
        expression: &Expression,
        explicit_key: Option<SymbolKey>,
        initializers: &[RecordInitializer],
        expected: Option<Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let typed = explicit_key.is_some();
        if explicit_key.as_ref().is_some_and(super::is_box) {
            self.error(
                "T0039",
                "a `Box` is built with `Box.new(value)`, which makes its allocation explicit",
                module.source.range(expression.span),
            );
            return Type::Error;
        }
        // The prelude's allocators are not built by hand (02 §06.03): an
        // arena comes from `Arena.new()`, and `Global` is never a value.
        let allocator = explicit_key.as_ref().and_then(|key| {
            (key.module == [crate::project::PRELUDE_MODULE]
                && module.module_path != [crate::project::PRELUDE_MODULE])
            .then_some(key.name.as_str())
            .and_then(|name| match name {
                "Vec" | "String" | "Array" => Some(
                    "a collection is built by its functions, such as `Vec.new()`, never by a record literal",
                ),
                "Slice" => Some("a `Slice<T>` is borrowed from a `Vec` or an `Array`, never built"),
                "Arena" => Some("an `Arena` is made with `Arena.new()`"),
                "Global" => Some("`Global` is not built: `Box.new(value)` allocates with it"),
                _ => None,
            })
        });
        if let Some(message) = allocator {
            self.error("T0039", message, module.source.range(expression.span));
            return Type::Error;
        }
        // `Pair { … }` leaves `Pair`'s type arguments to inference.
        let explicit = explicit_key
            .map(|key| self.instantiate_named(&key, module.source.range(expression.span)));
        // `b = Bin { … }` on a `Box<Bin>` writes the boxed value (02 §06.02).
        let written = self
            .state
            .write_through
            .is_some_and(|(value, _)| value == module.key(expression.id));
        let expected = match expected {
            Some(ty) if written => Some(self.written_type(&ty)),
            other => other,
        };
        // A variant built where its union is expected is the union (01
        // §05.03 "Cheap variants"); its fields are the variant's.
        let as_union = matches!(
            (&explicit, &expected),
            (Some(Type::Named(variant, _)), Some(expected))
                if matches!(
                    (self.variant_parent_key(variant), self.resolve_type(expected)),
                    (Some(parent), Type::Named(expected, _)) if parent == expected
                )
        );
        let ty = self.record_fields(
            module_index,
            expression,
            (typed, as_union),
            explicit,
            expected,
            initializers,
        );
        if as_union {
            self.variant_union(&ty)
        } else {
            ty
        }
    }
    /// The spread `...value` of a record initializer. It takes the fields
    /// not written beside it, and copies those that are `Copy`, so when every
    /// one is, a view of the record is enough: it is read, not moved (06
    /// §15.03 "Records, moves and borrows").
    fn infer_record_spread(
        &mut self,
        module_index: usize,
        value: &Expression,
        record_type: &Type,
        fields: &[FieldDeclaration],
        initializers: &[RecordInitializer],
    ) {
        let written = |name: &str| {
            initializers.iter().any(|initializer| {
                matches!(initializer, RecordInitializer::Field { name: field, .. } if field == name)
            })
        };
        let copies = fields.iter().all(|field| {
            written(&field.name) || {
                let ty = self.type_from_expression_for_field(record_type, field);
                super::closures::is_copy_type(&ty, &self.declarations.copy_types)
            }
        });
        if !copies {
            self.infer_expression(module_index, value, Some(record_type.clone()));
            return;
        }
        let found = self.infer_expression(module_index, value, None);
        let found = match self.resolve_type(&found) {
            Type::Reference { target, .. } => *target,
            other => other,
        };
        let range = self.project.modules[module_index].source.range(value.span);
        self.unify(record_type.clone(), found, range, "record spread");
    }

    /// Whether `ty` is `dyn Trait` or a view of one.
    fn is_dyn_view(&mut self, ty: &Type) -> bool {
        let mut current = self.resolve_type(ty);
        while let Type::Reference { target, .. } = current {
            current = self.resolve_type(&target);
        }
        matches!(current, Type::DynamicTrait { .. })
    }

    /// Checks a record's fields against the type it builds.
    fn record_fields(
        &mut self,
        module_index: usize,
        expression: &Expression,
        (typed, as_union): (bool, bool),
        explicit: Option<Type>,
        expected: Option<Type>,
        initializers: &[RecordInitializer],
    ) -> Type {
        // A typed record passed where a `dyn Trait` is expected keeps its own
        // type: the call coerces it (01 §05.04.05 "Coercion and calls").
        let expected =
            expected.filter(|expected| explicit.is_none() || !self.is_dyn_view(expected));
        let module = &self.project.modules[module_index];
        let record_type = match (explicit, expected) {
            (Some(explicit), Some(expected)) => {
                let unified = self.unify(
                    explicit.clone(),
                    expected,
                    module.source.range(expression.span),
                    "record initializer",
                );
                if as_union {
                    self.resolve_type(&explicit)
                } else {
                    unified
                }
            }
            (Some(explicit), None) => explicit,
            (None, Some(expected)) => expected,
            (None, None) => {
                self.error(
                    "T0003",
                    "cannot infer the type of an untyped record expression",
                    module.source.range(expression.span),
                );
                Type::Error
            }
        };
        let record_type = self.resolve_type(&record_type);
        if let Type::Named(key, _) = &record_type {
            if self.is_record_backed_type(key) {
                self.error(
                    "T0018",
                    format!(
                        "record `{}` is a union payload type and cannot be constructed directly",
                        key.name
                    ),
                    module.source.range(expression.span),
                );
                for initializer in initializers {
                    match initializer {
                        RecordInitializer::Field { value, .. }
                        | RecordInitializer::Update(value) => {
                            self.infer_expression(module_index, value, None);
                        }
                    }
                }
                return Type::Error;
            }
        }
        if matches!(record_type, Type::Variable(_)) && !typed {
            self.error(
                "T0003",
                "an untyped record initializer requires a known record type",
                module.source.range(expression.span),
            );
            for initializer in initializers {
                match initializer {
                    RecordInitializer::Field { value, .. } | RecordInitializer::Update(value) => {
                        self.infer_expression(module_index, value, None);
                    }
                }
            }
            return Type::Error;
        }
        let fields = if !typed {
            match self.anonymous_variant_fields(&record_type, initializers) {
                Some(Ok(fields)) => Some(fields),
                Some(Err(())) => {
                    let names: Vec<String> = initializers
                        .iter()
                        .filter_map(|initializer| match initializer {
                            RecordInitializer::Field { name, .. } => Some(format!("`{name}`")),
                            RecordInitializer::Update(_) => None,
                        })
                        .collect();
                    self.error(
                        "T0008",
                        format!(
                            "no anonymous record variant of `{}` has exactly the fields {}",
                            display_type(&record_type),
                            names.join(", ")
                        ),
                        module.source.range(expression.span),
                    );
                    for initializer in initializers {
                        match initializer {
                            RecordInitializer::Field { value, .. }
                            | RecordInitializer::Update(value) => {
                                self.infer_expression(module_index, value, None);
                            }
                        }
                    }
                    return record_type;
                }
                None => self.fields_for_type(&record_type),
            }
        } else {
            self.fields_for_type(&record_type)
        };
        let Some(fields) = fields else {
            if !matches!(record_type, Type::Error | Type::Variable(_)) {
                // A type parameter, `Self` in a default body among them, has
                // no fields its generic body knows (01 §05.04.01).
                let message = if let Type::Parameter { name, .. } = &record_type {
                    format!(
                        "type `{name}` is a type parameter: its fields are not known here, so it cannot be constructed with record fields; call one of its functions"
                    )
                } else {
                    format!(
                        "type `{}` cannot be constructed with record fields",
                        display_type(&record_type)
                    )
                };
                self.error("T0008", message, module.source.range(expression.span));
            }
            for initializer in initializers {
                match initializer {
                    RecordInitializer::Field { value, .. } | RecordInitializer::Update(value) => {
                        self.infer_expression(module_index, value, None);
                    }
                }
            }
            return record_type;
        };

        let mut seen = BTreeMap::new();
        let mut has_update = false;
        for initializer in initializers {
            match initializer {
                RecordInitializer::Field { name, value, .. } => {
                    if seen.insert(name.clone(), value.span).is_some() {
                        self.error(
                            "T0020",
                            format!("field `{name}` is initialized more than once"),
                            module.source.range(value.span),
                        );
                    }
                    let Some(field) = fields.iter().find(|field| field.name == *name) else {
                        self.error(
                            "T0006",
                            format!(
                                "type `{}` has no field `{name}`",
                                display_type(&record_type)
                            ),
                            module.source.range(value.span),
                        );
                        self.infer_expression(module_index, value, None);
                        continue;
                    };
                    let field_type = self.type_from_expression_for_field(&record_type, field);
                    self.infer_expression(module_index, value, Some(field_type));
                }
                RecordInitializer::Update(value) => {
                    has_update = true;
                    self.infer_record_spread(
                        module_index,
                        value,
                        &record_type,
                        &fields,
                        initializers,
                    );
                }
            }
        }
        if !has_update {
            for field in &fields {
                if !seen.contains_key(&field.name) {
                    self.error(
                        "T0009",
                        format!("record initializer is missing field `{}`", field.name),
                        module.source.range(expression.span),
                    );
                }
            }
        }
        record_type
    }

    /// The union an untyped literal builds when `expected` is a union with
    /// that literal variant: `42` or `-1` against `type Code = | -1 | 42;`.
    fn literal_variant_type(
        &self,
        expression: &Expression,
        expected: Option<&Type>,
    ) -> Option<Type> {
        let text = match &expression.kind {
            ExpressionKind::Literal(literal) => literal.source_text(),
            ExpressionKind::Unary {
                operator: UnaryOperator::Negative,
                operand,
            } => match &operand.kind {
                ExpressionKind::Literal(Literal::Integer(raw) | Literal::Float(raw)) => {
                    format!("-{raw}")
                }
                _ => return None,
            },
            _ => return None,
        };
        let union = self.resolve_type(expected?);
        let variants = self.union_variants(&union)?;
        variants
            .iter()
            .any(|variant| variant.form == VariantForm::Literal && variant.name == text)
            .then_some(union)
    }

    /// The fields of the anonymous record variant an untyped record
    /// initializer builds, when `ty` is a union with anonymous record
    /// variants: `Ok` with the variant whose field names are exactly the
    /// initialized ones, `Err` if none is. `None` when `ty` has no anonymous
    /// record variant, or the initializer has an update (`..base`).
    fn anonymous_variant_fields(
        &self,
        ty: &Type,
        initializers: &[RecordInitializer],
    ) -> Option<Result<Vec<FieldDeclaration>, ()>> {
        let variants = self.union_variants(ty)?;
        let mut anonymous = variants
            .iter()
            .filter(|variant| variant.form == VariantForm::AnonymousRecord)
            .peekable();
        anonymous.peek()?;
        let mut wanted = BTreeSet::new();
        for initializer in initializers {
            match initializer {
                RecordInitializer::Field { name, .. } => {
                    wanted.insert(name.as_str());
                }
                RecordInitializer::Update(_) => return None,
            }
        }
        let found = anonymous.find(|variant| {
            variant.fields.as_ref().is_some_and(|fields| {
                fields
                    .iter()
                    .map(|field| field.name.as_str())
                    .collect::<BTreeSet<_>>()
                    == wanted
            })
        });
        Some(found.and_then(|variant| variant.fields.clone()).ok_or(()))
    }

    /// The variants of `ty` when it is a union type.
    fn union_variants(&self, ty: &Type) -> Option<&[VariantDeclaration]> {
        let Type::Named(key, _) = ty else {
            return None;
        };
        if key.kind != crate::resolver::SymbolKind::Type {
            return None;
        }
        match &self.declarations.type_definitions.get(key)?.1.definition {
            TypeDefinition::Union(variants) => Some(variants),
            _ => None,
        }
    }
}

/// A number made only of literals: `1`, `-1.5`, `2 * 3`. It has no type of
/// its own until its context gives one.
/// Whether `ty` holds a `dyn Fn` or `dyn Trait` anywhere.
fn has_dynamic(ty: &Type) -> bool {
    match ty {
        Type::DynamicFunction { .. } | Type::DynamicTrait { .. } => true,
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        } => parameters.iter().any(has_dynamic) || has_dynamic(result),
        Type::Reference { target, .. } => has_dynamic(target),
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(has_dynamic),
        _ => false,
    }
}

pub(super) fn is_number_literal(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Literal(Literal::Integer(_) | Literal::Float(_)) => true,
        ExpressionKind::Unary {
            operator: UnaryOperator::Negative | UnaryOperator::Positive,
            operand,
        } => is_number_literal(operand),
        ExpressionKind::Binary {
            operator:
                BinaryOperator::Add
                | BinaryOperator::Subtract
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Remainder
                | BinaryOperator::BitAnd
                | BinaryOperator::BitOr
                | BinaryOperator::BitXor,
            left,
            right,
        } => is_number_literal(left) && is_number_literal(right),
        // `1 << 4`: a number of the left's type.
        ExpressionKind::Binary {
            operator: BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight,
            left,
            ..
        } => is_number_literal(left),
        _ => false,
    }
}

/// Whether a number made of literals has a float literal in it.
pub(super) fn has_float_literal(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Literal(literal) => matches!(literal, Literal::Float(_)),
        ExpressionKind::Unary { operand, .. } => has_float_literal(operand),
        ExpressionKind::Binary { left, right, .. } => {
            has_float_literal(left) || has_float_literal(right)
        }
        _ => false,
    }
}

impl TypeChecker<'_> {
    /// `a..b` as a value: a `Sequence<usize>` from `a` up to `b`, both
    /// ends `usize` (02 §07.06.04 "Sequences").
    /// An index or a `for` header reads its range itself, which then has
    /// no value type.
    pub(super) fn infer_range(
        &mut self,
        module_index: usize,
        range: &Expression,
        start: &Expression,
        end: &Expression,
    ) -> Type {
        self.infer_expression(module_index, start, Some(Type::Usize));
        self.infer_expression(module_index, end, Some(Type::Usize));
        let key = self.project.modules[module_index].key(range.id);
        if self.output.ranges.contains(&key) {
            return Type::Error;
        }
        prelude_type("Sequence", vec![Type::Usize])
    }

    /// `a..b` in an index or a `for` header (02 §07.03.02).
    pub(super) fn infer_range_ends(&mut self, module_index: usize, range: &Expression) {
        let key = self.project.modules[module_index].key(range.id);
        self.output.ranges.insert(key);
        self.infer_expression(module_index, range, None);
    }
}

/// The prelude type `name` with `arguments`.
pub(crate) fn prelude_type(name: &str, arguments: Vec<Type>) -> Type {
    Type::Named(
        SymbolKey {
            module: vec![crate::project::PRELUDE_MODULE.to_owned()],
            name: name.to_owned(),
            kind: crate::resolver::SymbolKind::Type,
        },
        arguments,
    )
}

/// The element type of a `Vec`, `Array` or `Slice`: what indexing,
/// slicing and iteration reach (02 §07.03).
pub(crate) fn sequence_element(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(key, arguments)
            if ["Vec", "Array", "Slice"]
                .iter()
                .any(|name| super::is_prelude_type(key, name)) =>
        {
            arguments.first().cloned()
        }
        _ => None,
    }
}
