use super::*;

impl<'a> TypeChecker<'a> {
    pub(crate) fn check_field_constraints(&mut self) {
        let constraints = std::mem::take(&mut self.deferred.field_constraints);
        for mut constraint in constraints {
            if let Some(stage) = constraint.stage.take() {
                self.check_deferred_stage(
                    constraint.module_index,
                    *stage,
                    &constraint.receiver,
                    constraint.result,
                );
                continue;
            }
            let receiver = self.resolve_type(&constraint.receiver);
            if matches!(receiver, Type::Variable(_) | Type::Error) {
                continue;
            }
            let range = self.project.modules[constraint.module_index]
                .source
                .range(constraint.span);
            // A lambda parameter that became a type parameter: its method
            // comes from the parameter's bounds.
            if let (
                Type::Parameter {
                    node,
                    name: parameter,
                    ..
                },
                Some(call),
            ) = (unwrap_reference_type(receiver.clone()), &constraint.call)
            {
                let mut candidates =
                    self.bound_methods(node, &constraint.name, &range, None, call.site);
                let ty = match candidates.len() {
                    0 => {
                        self.report_missing_bound_method(&parameter, &constraint.name, range);
                        continue;
                    }
                    1 => candidates.remove(0),
                    _ => {
                        self.error(
                            "T0003",
                            format!(
                                "cannot tell which bound of `{parameter}` gives the method `{}`; give the receiver a type",
                                constraint.name
                            ),
                            range,
                        );
                        continue;
                    }
                };
                self.output.method_calls.insert(
                    call.site,
                    MethodCall {
                        range: range.clone(),
                        name: constraint.name.clone(),
                        via: ty.via,
                        trait_name: Some(ty.origin.clone()),
                        trait_arguments: ty
                            .arguments
                            .iter()
                            .map(|argument| self.resolve_type(argument))
                            .collect(),
                    },
                );
                if let Some(mode) = ty.receiver {
                    self.output
                        .bound_receivers
                        .insert(call.receiver.node(), mode);
                    if mode == ReceiverMode::Mutable {
                        self.report_mutable_receiver(&call.receiver, &constraint.name);
                    }
                }
                self.unify(
                    constraint.result,
                    ty.ty,
                    range,
                    "deferred field or method access",
                );
                continue;
            }
            if let (Some(call), Some((via, origin))) = (
                &constraint.call,
                self.concrete_method(&unwrap_reference_type(receiver.clone()), &constraint.name),
            ) {
                self.output.method_calls.insert(
                    call.site,
                    MethodCall {
                        range: range.clone(),
                        name: constraint.name.clone(),
                        via,
                        trait_name: (via != MethodVia::Inherent).then_some(origin),
                        trait_arguments: Vec::new(),
                    },
                );
            }
            let field_type = self
                .method_type(&receiver, &constraint.name)
                .unwrap_or_else(|| {
                    self.field_type(
                        constraint.module_index,
                        &receiver,
                        &constraint.name,
                        constraint.span,
                        constraint.type_qualifier,
                    )
                });
            self.unify(
                constraint.result,
                field_type,
                range,
                "deferred field or method access",
            );
        }
    }

    pub(crate) fn check_unresolved_inference_sites(&mut self) {
        let sites = std::mem::take(&mut self.deferred.inference_sites);
        for site in sites {
            let mut variables = BTreeSet::new();
            unresolved_variables(&self.resolve_type(&site.ty), &mut variables);
            // One report per unknown: a binding whose type only waits on
            // an unknown already reported (a lambda's `x`, then the `f` it
            // was bound to) is not reported again.
            if !variables.is_empty() && !variables.is_subset(&self.state.ambiguous_variables) {
                self.state.ambiguous_variables.extend(variables);
                self.error(
                    "T0003",
                    format!("cannot infer the type of `{}`", site.name),
                    site.range,
                );
            }
        }
    }

    pub(crate) fn check_numeric_constraints(&mut self) {
        let constraints = std::mem::take(&mut self.deferred.numeric_constraints);
        for constraint in constraints {
            let ty = self.resolve_type(&constraint.ty);
            if matches!(ty, Type::Variable(_) | Type::Error) {
                continue;
            }
            let integer = matches!(ty, Type::Integer { .. } | Type::Isize | Type::Usize);
            if constraint.integer && !integer {
                self.error(
                    "T0019",
                    format!(
                        "{} requires an integer type, found `{}`",
                        constraint.context,
                        display_type(&ty)
                    ),
                    constraint.range,
                );
            } else if !is_numeric(&ty) {
                self.error(
                    "T0019",
                    format!(
                        "{} requires a numeric type, found `{}`",
                        constraint.context,
                        display_type(&ty)
                    ),
                    constraint.range,
                );
            }
        }
    }
}
