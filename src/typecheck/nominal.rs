//! Nominal types (01 §05.07): `type X = nominal T;` has `T`'s
//! representation and its own identity. The compiler gives `X` the impl
//! `From<T>` and `T` the impl `From<X>`, and `B.view(x)` reads a nominal
//! value's base in place. The checker records each such call, and
//! `elaborate` turns it into the record forms the later stages know.

use super::bounds::{argument_shape, ArgumentShape, Candidate};
use super::*;
use crate::diagnostic::{Repair, RepairCertainty, TextEdit};
use crate::resolver::SymbolKind;

/// A call the compiler answers for a nominal type, keyed by the call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NominalCall {
    /// `X.from(t)`: a nominal value made from its base.
    Wrap,
    /// `T.from(x)`: a nominal value's base, taken out.
    Unwrap,
    /// `B.view(x)`: a read-only view of a nominal value's base.
    View,
}

impl<'a> TypeChecker<'a> {
    /// `ty`'s base type, with its arguments, when `ty` is a nominal type.
    pub(crate) fn nominal_base(&self, ty: &Type) -> Option<Type> {
        let Type::Named(key, arguments) = ty else {
            return None;
        };
        let (parameters, base) = self.declarations.nominal_bases.get(key)?;
        let map = parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        Some(generics::substitute(base, &map))
    }

    /// The type `value` names as a call's qualifier: `Length` in
    /// `Length.from(x)`, `f32` in `f32.from(len)`.
    fn qualifier_type(&self, module_index: usize, value: &Expression) -> Option<SymbolKey> {
        if !matches!(value.kind, ExpressionKind::Name(_)) {
            return None;
        }
        let module = &self.project.modules[module_index];
        let key = self
            .references
            .get(&module.key(value.id))
            .and_then(global_reference)?;
        (key.kind == SymbolKind::Type).then(|| key.clone())
    }

    /// Whether `Q.name(arguments)` may be a call a nominal type answers:
    /// `Q` is a nominal type or some nominal type's base, and the call
    /// has one argument. It infers nothing.
    pub(crate) fn may_be_nominal_call(
        &self,
        module_index: usize,
        value: &Expression,
        name: &str,
        arguments: &[Expression],
    ) -> bool {
        if self.declarations.nominal_bases.is_empty()
            || !matches!(name, "from" | "view")
            || arguments.len() != 1
        {
            return false;
        }
        let Some(qualifier) = self.qualifier_type(module_index, value) else {
            return false;
        };
        (name == "from" && self.declarations.nominal_bases.contains_key(&qualifier))
            || self
                .declarations
                .nominal_bases
                .values()
                .any(|(_, base)| names_head(base, &qualifier))
    }

    /// `X.from(t)`, `T.from(x)` or `B.view(x)` (01 §05.07): the call's
    /// type when a nominal type answers it, or `None` when the call is
    /// another, which goes on as a call of `Q`'s own method. The argument
    /// is inferred once: a call that goes on finds its type in
    /// `inferred_ahead`.
    pub(crate) fn infer_nominal_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        value: &Expression,
        name: &str,
        argument: &Expression,
    ) -> Option<Type> {
        let qualifier = self.qualifier_type(module_index, value)?;
        let module = &self.project.modules[module_index];
        let call_key = module.key(call.id);
        let argument_key = module.key(argument.id);
        let wraps = name == "from" && self.declarations.nominal_bases.contains_key(&qualifier);
        let shape = argument_shape(argument);
        if shape.is_some() {
            // A literal or `$` is no nominal value: only `X.from` takes it.
            return if wraps {
                self.infer_wrap(module_index, call, &qualifier, argument, shape)
            } else {
                None
            };
        }
        let ty = self.infer_expression(module_index, argument, None);
        let mut held = self.resolve_type(&ty);
        while let Type::Reference { target, .. } = held {
            held = *target;
        }
        if let Some(base) = self.nominal_base(&held) {
            if names_head(&base, &qualifier) {
                let (kind, result) = if name == "view" {
                    let view = Type::Reference {
                        mutable: false,
                        target: Box::new(base),
                    };
                    (NominalCall::View, view)
                } else {
                    (NominalCall::Unwrap, base)
                };
                self.output.nominal_calls.insert(call_key, kind);
                return Some(result);
            }
        }
        if wraps {
            return self.infer_wrap(
                module_index,
                call,
                &qualifier,
                argument,
                Some(ArgumentShape::Typed(ty)),
            );
        }
        self.state.inferred_ahead.insert(argument_key, ty);
        None
    }

    /// `X.from(argument)` with `X` nominal: the given `From<T>` when the
    /// argument is a `T` and no impl of the type's own takes it too; two
    /// that take it are T0046. `None` when only the type's own impls take
    /// it.
    fn infer_wrap(
        &mut self,
        module_index: usize,
        call: &Expression,
        nominal: &SymbolKey,
        argument: &Expression,
        shape: Option<ArgumentShape>,
    ) -> Option<Type> {
        let module = &self.project.modules[module_index];
        let range = module.source.range(call.span);
        let call_key = module.key(call.id);
        let argument_key = module.key(argument.id);
        let made = self.instantiate_named(nominal, range.clone());
        let base = self.nominal_base(&made).unwrap_or(Type::Error);
        // A read parameter is typed as a view; an argument fits its
        // value's type.
        let own: Vec<Candidate> = self
            .impl_candidates(&made, "from")
            .into_iter()
            .map(|mut candidate| {
                if let Type::Function(parameters, result) = self.resolve_type(&candidate.ty) {
                    let parameters = parameters
                        .into_iter()
                        .map(|parameter| match parameter {
                            Type::Reference { target, .. } => *target,
                            other => other,
                        })
                        .collect();
                    candidate.ty = Type::Function(parameters, result);
                }
                candidate
            })
            .collect();
        if !own.is_empty() {
            let given = Candidate {
                origin: format!("From<{}>", display_type(&base)),
                ty: Type::Function(vec![base.clone()], Box::new(made.clone())),
                receiver: None,
                via: MethodVia::Impl,
                arguments: vec![base.clone()],
            };
            let mut candidates = vec![given];
            candidates.extend(own);
            let shapes = [shape.clone().unwrap_or(ArgumentShape::Placeholder)];
            let fitting = self.fitting_candidates(&candidates, &shapes);
            if !fitting.contains(&0) {
                if let Some(ArgumentShape::Typed(ty)) = shape {
                    self.state.inferred_ahead.insert(argument_key, ty);
                }
                return None;
            }
            if fitting.len() > 1 {
                let origins = fitting
                    .iter()
                    .map(|index| format!("`{}`", candidates[*index].origin))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.error(
                    "T0046",
                    format!(
                        "`from` from {origins} all take this argument; give the argument a type, as in `1.0f64`"
                    ),
                    range,
                );
                if !matches!(shape, Some(ArgumentShape::Typed(_))) {
                    self.infer_expression(module_index, argument, None);
                }
                return Some(Type::Error);
            }
        }
        let range = module.source.range(argument.span);
        match shape {
            Some(ArgumentShape::Typed(ty)) => {
                self.unify(base.clone(), ty, range, "argument");
            }
            _ => {
                let ty = self.infer_expression(module_index, argument, Some(base.clone()));
                self.unify(base.clone(), ty, range, "argument");
            }
        }
        self.output
            .nominal_calls
            .insert(call_key, NominalCall::Wrap);
        Some(made)
    }

    /// `let w: Length = 3.0;`: a literal is no nominal value (T0002), with
    /// a repair that writes `Length.from(3.0)`. `None` when `expected` is
    /// not a nominal type.
    pub(crate) fn literal_as_nominal(
        &mut self,
        module_index: usize,
        expression: &Expression,
        expected: Option<&Type>,
    ) -> Option<Type> {
        let expected = self.resolve_type(expected?);
        self.nominal_base(&expected)?;
        let Type::Named(key, _) = &expected else {
            return None;
        };
        let module = &self.project.modules[module_index];
        let range = module.source.range(expression.span);
        let text =
            &module.source.text()[expression.span.start as usize..expression.span.end as usize];
        let written = format!("{}.from({text})", key.name);
        let mut diagnostic = Diagnostic::error(
            "T0002",
            format!(
                "type mismatch: expected `{}`, found a literal; a literal is not a value of a nominal type: write `{written}`",
                display_type(&expected)
            ),
            range.clone(),
        );
        diagnostic.repairs.push(Repair {
            label: format!("write `{written}`"),
            certainty: RepairCertainty::Proven,
            edits: vec![TextEdit {
                range,
                replacement: written,
            }],
        });
        self.output.diagnostics.push(diagnostic);
        Some(Type::Error)
    }

    /// A written impl of a `From` the compiler gives (T0047): `From<T>`
    /// on `type X = nominal T;`, or `From<X>` on `T`.
    pub(crate) fn check_given_from_impls(&mut self) {
        if self.declarations.nominal_bases.is_empty() {
            return;
        }
        let from = operators::prelude_trait("From");
        let project = self.project;
        // A schema's impl and its code's body are one impl: reported once,
        // at the schema.
        let mut modules: Vec<&crate::resolver::ResolvedModule> = project.modules.iter().collect();
        modules.sort_by_key(|module| module.kind != crate::project::ModuleKind::Schema);
        let mut reported = BTreeSet::new();
        for module in modules {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(implementation) = &declaration.kind else {
                    continue;
                };
                let Some(trait_ref) = &implementation.trait_ref else {
                    continue;
                };
                if self
                    .references
                    .get(&module.key(trait_ref.id))
                    .and_then(global_reference)
                    != Some(&from)
                {
                    continue;
                }
                let [argument] = trait_ref.arguments.as_slice() else {
                    continue;
                };
                let target = self.impl_target_type(module, &implementation.target);
                let argument = self.type_from_expression(module, argument);
                let given = self
                    .nominal_base(&target)
                    .is_some_and(|base| base == argument)
                    || self
                        .nominal_base(&argument)
                        .is_some_and(|base| base == target);
                if given && reported.insert((target.clone(), argument.clone())) {
                    self.error(
                        "T0047",
                        format!(
                            "`{}` has `{}` with no impl written (01 §05.07); remove this one",
                            display_type(&target),
                            trait_ref.written()
                        ),
                        module.source.range(trait_ref.span),
                    );
                }
            }
        }
    }
}

/// Whether `base` is a value of the type `qualifier` names: `Vec<T>` of
/// `Vec`, `f32` of `f32`.
fn names_head(base: &Type, qualifier: &SymbolKey) -> bool {
    match base {
        Type::Named(key, _) => key == qualifier,
        other => {
            qualifier.module == ["builtin"]
                && primitive_type(&qualifier.name).is_some_and(|named| named == *other)
        }
    }
}

/// `ty` with each nominal type replaced by its base, all through: how a
/// value crosses `extern "C"` (04 §12.05, 01 §05.07).
pub fn crossing_base(ty: &Type, copy_types: &CopyTypes) -> Type {
    match ty {
        Type::Named(key, arguments) => match copy_types.nominal.get(key) {
            Some((parameters, base)) => {
                let map = parameters
                    .iter()
                    .copied()
                    .zip(arguments.iter().cloned())
                    .collect();
                crossing_base(&generics::substitute(base, &map), copy_types)
            }
            None => ty.clone(),
        },
        Type::Reference { mutable, target } => Type::Reference {
            mutable: *mutable,
            target: Box::new(crossing_base(target, copy_types)),
        },
        Type::Function(parameters, result) => Type::Function(
            parameters
                .iter()
                .map(|parameter| crossing_base(parameter, copy_types))
                .collect(),
            Box::new(crossing_base(result, copy_types)),
        ),
        other => other.clone(),
    }
}

/// The nominal types `ty` is made of, outermost first, and the type at the
/// bottom that is not nominal: `Length` over `f32` gives `([Length], f32)`.
/// A value crosses the C ABI as that bottom type (04 §12.05).
pub fn nominal_layers(ty: &Type, copy_types: &CopyTypes) -> (Vec<Type>, Type) {
    let mut layers = Vec::new();
    let mut current = ty.clone();
    while let Type::Named(key, arguments) = &current {
        let Some((parameters, base)) = copy_types.nominal.get(key) else {
            break;
        };
        let map = parameters
            .iter()
            .copied()
            .zip(arguments.iter().cloned())
            .collect();
        let next = generics::substitute(base, &map);
        layers.push(current);
        current = next;
    }
    (layers, current)
}
