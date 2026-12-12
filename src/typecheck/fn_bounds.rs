//! `Fn` bounds (03 §09.01). `F: Fn(A) -> R` lets a
//! generic body call a value of type `F`, and lets a caller pass any
//! function or closure with that signature. Each one instantiates the body
//! with its own type, so the call is a static one.

use crate::ast::{CallableType, TypeExpression};
use crate::resolver::NodeKey;
use std::collections::HashMap;

use super::traits::compatible;
use super::*;

/// An `Fn` bound's parameter types and result.
pub(crate) type FnBound = (Vec<Type>, Type);

impl<'a> TypeChecker<'a> {
    /// Converts the `Fn(A) -> R` bound of the type parameter at
    /// `parameter`. A second one is T0053: a call through the parameter
    /// could not tell which signature it means.
    pub(crate) fn convert_fn_bound(
        &mut self,
        module_index: usize,
        parameter: NodeKey,
        expression: &TypeExpression,
        callable: &CallableType,
    ) {
        let module = &self.project.modules[module_index];
        if self.declarations.fn_bounds.contains_key(&parameter) {
            let name = self
                .project
                .type_parameters
                .get(&parameter)
                .map(|info| info.name.clone())
                .unwrap_or_default();
            self.error(
                "T0053",
                format!("`{name}` has two `Fn` bounds; a type parameter takes one"),
                module.source.range(expression.span),
            );
            return;
        }
        let parameters = self.callable_parameter_types(module, callable);
        let result = self.result_type_from_expression(module, &callable.result);
        self.declarations
            .fn_bounds
            .insert(parameter, (parameters, result));
    }

    /// The types of a function type's parameters, each in its mode
    /// (02 §06.01.06 "Modes").
    pub(crate) fn callable_parameter_types(
        &mut self,
        module: &crate::resolver::ResolvedModule,
        callable: &CallableType,
    ) -> Vec<Type> {
        let mut types = Vec::with_capacity(callable.parameters.len());
        for (parameter, mode) in callable.parameters.iter().zip(&callable.modes) {
            types.push(self.mode_parameter_type(module, *mode, parameter));
        }
        types
    }

    /// How a value of type `ty`, `F` or `&F`, is called through `F`'s `Fn`
    /// bound.
    pub(crate) fn fn_bound_signature(&self, ty: &Type) -> Option<FnBound> {
        match ty {
            Type::Parameter { node, .. } => self.declarations.fn_bounds.get(node).cloned(),
            Type::Reference { target, .. } => self.fn_bound_signature(target),
            _ => None,
        }
    }

    /// The `Fn` bound behind `variable`, when it stands for an `Fn`-bounded
    /// type parameter of a pending instantiation, with that
    /// instantiation's arguments in place of its type parameters.
    pub(crate) fn variable_fn_bound(&self, variable: u32) -> Option<FnBound> {
        self.deferred
            .pending_instantiations
            .iter()
            .rev()
            .find_map(|pending| {
                let index = pending
                    .arguments
                    .iter()
                    .position(|argument| self.resolve_type(argument) == Type::Variable(variable))?;
                let (parameters, result) = self
                    .declarations
                    .fn_bounds
                    .get(&pending.parameters[index])?;
                let map: HashMap<NodeKey, Type> = pending
                    .parameters
                    .iter()
                    .copied()
                    .zip(pending.arguments.iter().cloned())
                    .collect();
                Some((
                    parameters.iter().map(|ty| substitute(ty, &map)).collect(),
                    substitute(result, &map),
                ))
            })
    }

    /// The type pairs that must agree for `ty` to meet `bound`: its
    /// parameters and result against the bound's. `None` when `ty` is not
    /// callable with the bound's number of arguments. A function, a
    /// closure, or a type parameter with an `Fn` bound of its own can be.
    pub(crate) fn fn_bound_equations(
        &self,
        ty: &Type,
        bound: &FnBound,
    ) -> Option<Vec<(Type, Type)>> {
        let function = matches!(self.resolve_type(ty), Type::Function(..));
        let (parameters, result) = match self.resolve_type(ty) {
            Type::Function(parameters, result)
            | Type::Closure {
                parameters, result, ..
            } => (parameters, *result),
            Type::Parameter { node, .. } => self.declarations.fn_bounds.get(&node).cloned()?,
            _ => return None,
        };
        // A closure returning `Option.Some { … }` returns an `Option` where
        // the bound asks for one.
        let result = match (self.resolve_type(&bound.1), self.variant_union(&result)) {
            (Type::Named(want, _), Type::Named(key, arguments)) if want == key => {
                Type::Named(key, arguments)
            }
            _ => result,
        };
        (parameters.len() == bound.0.len()).then(|| {
            bound
                .0
                .iter()
                .cloned()
                .zip(parameters)
                .map(|(want, have)| {
                    // A function that reads a `Copy` value by value meets a
                    // bound that reads it through `&`: the call loads it
                    // (02 §06.01.06 "Modes").
                    match (self.resolve_type(&want), self.resolve_type(&have)) {
                        (
                            Type::Reference {
                                mutable: false,
                                target,
                            },
                            _,
                        ) if function && self.copy_value(&have) => (*target, have),
                        // A function that reads its argument through a view
                        // meets a bound that passes the value: the call lends
                        // it (03 §09.01 rule 2).
                        (
                            wanted,
                            Type::Reference {
                                mutable: false,
                                target,
                            },
                        ) if function
                            && !matches!(
                                wanted,
                                Type::Reference { .. } | Type::Variable(_) | Type::Error
                            ) =>
                        {
                            (want, *target)
                        }
                        _ => (want, have),
                    }
                })
                .chain(std::iter::once((bound.1.clone(), result)))
                .collect()
        })
    }

    /// Whether `ty` is a `Copy` value: not a reference, a type parameter
    /// or an unknown.
    fn copy_value(&self, ty: &Type) -> bool {
        let ty = self.resolve_type(ty);
        !matches!(
            ty,
            Type::Reference { .. } | Type::Parameter { .. } | Type::Variable(_) | Type::Error
        ) && super::closures::is_copy_type(&ty, &self.declarations.copy_types)
    }

    /// Whether `ty` meets the `Fn` bound `bound`.
    pub(crate) fn satisfies_fn_bound(&self, ty: &Type, bound: &FnBound) -> bool {
        if matches!(self.resolve_type(ty), Type::Variable(_) | Type::Error) {
            return true;
        }
        self.fn_bound_equations(ty, bound).is_some_and(|equations| {
            equations
                .iter()
                .all(|(want, have)| compatible(&self.resolve_type(want), &self.resolve_type(have)))
        })
    }
}

/// `Fn(i32) -> bool`.
pub(crate) fn fn_bound_text(bound: &FnBound) -> String {
    let parameters: Vec<String> = bound.0.iter().map(display_type).collect();
    format!(
        "Fn({}) -> {}",
        parameters.join(", "),
        display_type(&bound.1)
    )
}
