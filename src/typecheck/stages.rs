//! Pipeline-directed names (06 §15.08): a stage whose callee is an
//! unqualified name found nowhere in scope calls the function of that name
//! in the namespace of the piped value's type. The stage is checked as the
//! call `Owner.name(...)`, and [`super::elaborate::elaborate`] writes it so.

use crate::resolver::{SymbolKey, SymbolKind};

use super::*;

/// A short stage whose piped value's type was unknown where it was seen:
/// decided with the field constraints, in phase 12 (04 §11.01 "Type
/// checker phases").
pub(super) struct DeferredStage {
    left: Expression,
    stage: Expression,
    expected: Option<Type>,
}

/// Where a short stage's name was looked for.
enum Lookup {
    Found(SymbolKey),
    /// Not found: the namespaces searched, and the first that has the
    /// name as a function that doesn't take its type first.
    Missing(Vec<SymbolKey>, Option<SymbolKey>),
}

impl TypeChecker<'_> {
    /// `left |> name(...)` or `left |> name` where the resolver left `name`
    /// open; `None` for any other stage.
    pub(crate) fn infer_open_stage(
        &mut self,
        module_index: usize,
        left: &Expression,
        stage: &Expression,
        expected: Option<&Type>,
    ) -> Option<Type> {
        let module = &self.project.modules[module_index];
        let callee = match &stage.kind {
            ExpressionKind::Call { callee, .. } => callee.as_ref(),
            _ => stage,
        };
        if !matches!(callee.kind, ExpressionKind::Name(_))
            || !self.project.open_stages.contains(&module.key(callee.id))
        {
            return None;
        }
        let probe = unmarked(left);
        let probe_key = module.key(probe.id);
        let piped = self.infer_expression(module_index, probe, None);
        // The value is checked once: its stage's call reads this type.
        if self
            .output
            .expressions
            .last()
            .is_some_and(|typed| typed.node == probe_key)
        {
            self.output.expressions.pop();
        }
        self.output.expression_types.remove(&probe_key);
        self.state.pretyped.insert(probe_key, piped.clone());
        let resolved = unwrap_pointer_type(self.resolve_type(&piped), &|_| false);
        if matches!(resolved, Type::Variable(_)) {
            let result = self.fresh_variable();
            self.deferred.field_constraints.push(FieldConstraint {
                module_index,
                receiver: piped,
                result: result.clone(),
                name: String::new(),
                span: callee.span,
                type_qualifier: false,
                call: None,
                stage: Some(Box::new(DeferredStage {
                    left: left.clone(),
                    stage: stage.clone(),
                    expected: expected.cloned(),
                })),
            });
            return Some(result);
        }
        Some(self.infer_stage_call(module_index, left, stage, &piped, expected))
    }

    /// A deferred short stage, now that the piped value's type may be known.
    pub(crate) fn check_deferred_stage(
        &mut self,
        module_index: usize,
        stage: DeferredStage,
        piped: &Type,
        result: Type,
    ) {
        let module = &self.project.modules[module_index];
        let DeferredStage {
            left,
            stage,
            expected,
        } = stage;
        let resolved = unwrap_pointer_type(self.resolve_type(piped), &|_| false);
        let ty = if matches!(resolved, Type::Variable(_)) {
            let name = stage_name(&stage).unwrap_or_default();
            self.error(
                "T0003",
                format!("cannot infer the type of the value piped into `{name}`; give it a type"),
                module.source.range(stage_callee(&stage).span),
            );
            self.state.pretyped.remove(&module.key(unmarked(&left).id));
            Type::Error
        } else {
            self.infer_stage_call(module_index, &left, &stage, piped, expected.as_ref())
        };
        let range = module.source.range(stage.span);
        self.unify(result, ty, range, "pipeline stage");
    }

    /// Checks the stage as the call `Owner.name(...)`, `Owner` the
    /// namespace the name is found in.
    fn infer_stage_call(
        &mut self,
        module_index: usize,
        left: &Expression,
        stage: &Expression,
        piped: &Type,
        expected: Option<&Type>,
    ) -> Type {
        let module = &self.project.modules[module_index];
        let callee = stage_callee(stage);
        let name = stage_name(stage).unwrap_or_default();
        let key = module.key(callee.id);
        let probe_key = module.key(unmarked(left).id);
        let written: &[Expression] = match &stage.kind {
            ExpressionKind::Call { arguments, .. } => arguments,
            _ => &[],
        };
        let ty = match self.stage_lookup(piped, &name) {
            Lookup::Found(owner) => {
                let entry = self.pipeline_name(module_index, key, stage, owner);
                let qualifier = Expression {
                    id: entry.qualifier,
                    kind: ExpressionKind::Name(entry.owner.name.clone()),
                    span: callee.span,
                };
                let qualified = Expression {
                    id: callee.id,
                    kind: ExpressionKind::Field {
                        value: Box::new(qualifier),
                        name: name.clone(),
                    },
                    span: callee.span,
                };
                let mut arguments = written.to_vec();
                match arguments
                    .iter()
                    .position(|argument| matches!(argument.kind, ExpressionKind::Placeholder))
                {
                    Some(slot) => arguments[slot] = left.clone(),
                    None => arguments.insert(0, left.clone()),
                }
                let call = Expression {
                    id: entry.call.unwrap_or(stage.id),
                    kind: ExpressionKind::Call {
                        callee: Box::new(qualified.clone()),
                        arguments: arguments.clone(),
                    },
                    span: stage.span,
                };
                let mark = self.piped_mark(module_index, left, stage);
                let outer = std::mem::replace(&mut self.state.piped_mark, mark);
                let ty = self.infer_call(module_index, &call, &qualified, &arguments, expected);
                self.state.piped_mark = outer;
                ty
            }
            Lookup::Missing(searched, skipped) => {
                let range = module.source.range(callee.span);
                match skipped {
                    Some(owner) => self.error(
                        "T0085",
                        format!(
                            "`{0}.{name}` doesn't take a `{0}` first, so it can't be a stage for one; call it as `{0}.{name}(...)`",
                            owner.name
                        ),
                        range,
                    ),
                    None => self.error(
                        "R0005",
                        format!(
                            "name `{name}` is not declared{}",
                            namespaces_searched(&searched, &name)
                        ),
                        range,
                    ),
                }
                self.infer_expression(module_index, left, None);
                for argument in written {
                    if !matches!(argument.kind, ExpressionKind::Placeholder) {
                        self.infer_expression(module_index, argument, None);
                    }
                }
                Type::Error
            }
        };
        self.state.pretyped.remove(&probe_key);
        ty
    }

    /// The namespaces a short stage's name is looked for in, in order: the
    /// piped value's type's own, after following references and the types
    /// that read through, then the type it is read as (a `Vec` or an
    /// `Array` as a `Slice`, a `String` as a `str`).
    fn stage_lookup(&self, piped: &Type, name: &str) -> Lookup {
        let resolved =
            unwrap_pointer_type(self.resolve_type(piped), &|key| self.has_method(key, name));
        let Some(own) = method_owner_for(&resolved, name, &|key, name| self.has_method(key, name))
        else {
            return Lookup::Missing(Vec::new(), None);
        };
        let mut owners = vec![own.clone()];
        if is_prelude_type(&own, "Vec") || is_prelude_type(&own, "Array") {
            owners.push(SymbolKey {
                module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                name: "Slice".to_owned(),
                kind: SymbolKind::Type,
            });
        } else if is_prelude_type(&own, "String") {
            owners.extend(method_owner(&Type::Str));
        }
        let mut skipped = None;
        for owner in &owners {
            if !self.has_method(owner, name) {
                continue;
            }
            if self.takes_its_type_first(owner, name) {
                return Lookup::Found(owner.clone());
            }
            skipped.get_or_insert_with(|| owner.clone());
        }
        Lookup::Missing(owners, skipped)
    }

    /// Whether `owner.name` takes a value of `owner` first: a `this`
    /// method, or a function whose first parameter is `Self`.
    fn takes_its_type_first(&self, owner: &SymbolKey, name: &str) -> bool {
        let key = owner.member(name, SymbolKind::Method);
        if self.declarations.method_receivers.contains_key(&key) {
            return true;
        }
        let Some(Type::Function(parameters, _)) = self.declarations.global_types.get(&key) else {
            return false;
        };
        parameters.first().is_some_and(|first| {
            let first = unwrap_reference_type(first.clone());
            method_owner(&first).is_some_and(|found| found == *owner)
        })
    }

    /// The decision for the short stage `key`, kept across the checks of
    /// one body, with the nodes its qualifier and call take.
    fn pipeline_name(
        &mut self,
        module_index: usize,
        key: NodeKey,
        stage: &Expression,
        owner: SymbolKey,
    ) -> PipelineName {
        let entry = match self.output.pipeline_names.get(&key) {
            Some(entry) if entry.owner == owner => entry.clone(),
            _ => {
                let qualifier = self.fresh_node(module_index);
                let call = (!matches!(stage.kind, ExpressionKind::Call { .. }))
                    .then(|| self.fresh_node(module_index));
                PipelineName {
                    range: self.project.modules[module_index]
                        .source
                        .range(stage_callee(stage).span),
                    owner,
                    qualifier,
                    call,
                }
            }
        };
        let module = &self.project.modules[module_index];
        self.references.qualifiers.insert(
            module.key(entry.qualifier),
            ReferenceTarget::Global(entry.owner.clone()),
        );
        self.output.pipeline_names.insert(key, entry.clone());
        entry
    }

    fn fresh_node(&mut self, module_index: usize) -> NodeId {
        let module = &self.project.modules[module_index];
        let next = self
            .state
            .next_nodes
            .entry(module.id)
            .or_insert(module.ast.node_count);
        let id = NodeId(*next);
        *next += 1;
        id
    }
}

/// The piped value without the `mut` or `move` mark a stage's `$` gave it:
/// its type picks the namespace.
fn unmarked(left: &Expression) -> &Expression {
    match &left.kind {
        ExpressionKind::Unary {
            operator: UnaryOperator::Mut | UnaryOperator::Move,
            operand,
        } => operand,
        _ => left,
    }
}

fn stage_callee(stage: &Expression) -> &Expression {
    match &stage.kind {
        ExpressionKind::Call { callee, .. } => callee,
        _ => stage,
    }
}

fn stage_name(stage: &Expression) -> Option<String> {
    match &stage_callee(stage).kind {
        ExpressionKind::Name(name) => Some(name.clone()),
        _ => None,
    }
}

/// `, and `Vec` and `Slice` have no function `name``, for R0005.
fn namespaces_searched(searched: &[SymbolKey], name: &str) -> String {
    let names: Vec<String> = searched
        .iter()
        .map(|key| format!("`{}`", key.name))
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => format!(", and {one} has no function `{name}`"),
        [rest @ .., last] => format!(
            ", and {} and {last} have no function `{name}`",
            rest.join(", ")
        ),
    }
}
