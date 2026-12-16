//! Trait bounds (01 §05.04 and §05.06). A type
//! parameter's bounds name traits, with their arguments and the associated
//! types they pin (`S: Sequence<Item = E>`). A method call on a `T` finds
//! its method through `T`'s bounds; a call several impls of one generic
//! trait could answer picks the impl by its argument types; and a type
//! argument satisfies a trait bound when an impl of the trait exists for it.

use crate::ast::{ReceiverMode, TypeExpression};
use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use crate::source::SourceRange;
use std::collections::HashMap;

use super::generic_impls::match_pattern;
use super::traits::compatible;
use super::*;

/// How many impls deep a bound is followed (`Pair<Pair<i32>>: Show` goes
/// two deep) before it is taken as unmet, so an impl that needs its own
/// trait for a larger type can't loop.
const IMPL_DEPTH: usize = 32;

/// A bound of a `where` predicate on another type: a
/// trait, or a compiler-known bound such as `Copy`.
#[derive(Clone, Debug)]
pub(crate) enum PredicateBound {
    Trait(Bound),
    Builtin(String),
}

/// A trait bound, converted: `From<f32>`, `Sequence<Item = E>`.
#[derive(Clone, Debug)]
pub(crate) struct Bound {
    pub(crate) trait_key: SymbolKey,
    pub(crate) arguments: Vec<Type>,
    /// The associated types the bound pins, by name.
    pub(crate) associated: Vec<(String, Type)>,
}

/// A method a call may name: where it comes from (`From<i32>`), its type
/// without the receiver, and how it takes `this`.
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) origin: String,
    pub(crate) ty: Type,
    pub(crate) receiver: Option<ReceiverMode>,
    pub(crate) via: MethodVia,
    /// The trait's arguments.
    pub(crate) arguments: Vec<Type>,
}

/// What an argument of an overloaded call says about its type before the
/// impl is picked: an unsuffixed number literal fits any type of its kind.
#[derive(Clone)]
pub(crate) enum ArgumentShape {
    Integer,
    Float,
    Placeholder,
    Typed(Type),
}

/// The bounds `T: Number` gives `T`, each as every number type has it built
/// in (01 §05.04.09): `+ - * / %` on two `T`s give a `T`, with their
/// assignment forms, and `T` compares, shows, clones and sums.
fn number_bounds(ty: Type) -> Vec<Bound> {
    let prelude = super::operators::prelude_trait;
    let mut bounds = Vec::new();
    for name in ["Add", "Sub", "Mul", "Div", "Rem"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![ty.clone()],
            associated: vec![("Output".to_owned(), ty.clone())],
        });
    }
    for name in [
        "AddAssign",
        "SubAssign",
        "MulAssign",
        "DivAssign",
        "RemAssign",
    ] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![ty.clone()],
            associated: Vec::new(),
        });
    }
    for name in ["Eq", "Ord", "Clone", "Show", "Sum", "Number"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: Vec::new(),
            associated: Vec::new(),
        });
    }
    bounds
}

/// The bounds `T: Float` gives `T`, each as a float has it built in
/// (01 §05.04.09): what `T: Number` gives, and `-x` giving a `T`.
fn float_bounds(ty: Type) -> Vec<Bound> {
    let mut bounds = number_bounds(ty.clone());
    bounds.push(Bound {
        trait_key: super::operators::prelude_trait("Neg"),
        arguments: Vec::new(),
        associated: vec![("Output".to_owned(), ty)],
    });
    bounds
}

/// The bounds `T: Integer` gives `T`, each as an integer has it built in
/// (01 §05.04.09): what `T: Number` gives, the bit operators on two `T`s,
/// a shift by a `u32`, and the integer arithmetic traits.
fn integer_bounds(ty: Type) -> Vec<Bound> {
    let prelude = super::operators::prelude_trait;
    let output = || vec![("Output".to_owned(), ty.clone())];
    let mut bounds = number_bounds(ty.clone());
    for name in ["BitAnd", "BitOr", "BitXor"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![ty.clone()],
            associated: output(),
        });
    }
    for name in ["Shl", "Shr"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![super::bits::SHIFT_AMOUNT],
            associated: output(),
        });
    }
    bounds.push(Bound {
        trait_key: prelude("Not"),
        arguments: Vec::new(),
        associated: output(),
    });
    for name in ["BitAndAssign", "BitOrAssign", "BitXorAssign"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![ty.clone()],
            associated: Vec::new(),
        });
    }
    for name in ["ShlAssign", "ShrAssign"] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: vec![super::bits::SHIFT_AMOUNT],
            associated: Vec::new(),
        });
    }
    for name in [
        "WrappingArithmetic",
        "SaturatingArithmetic",
        "CheckedArithmetic",
        "Rotate",
    ] {
        bounds.push(Bound {
            trait_key: prelude(name),
            arguments: Vec::new(),
            associated: Vec::new(),
        });
    }
    bounds
}

impl<'a> TypeChecker<'a> {
    /// Every bound the type parameter at `node` holds: those it declares
    /// and those they imply (01 §05.04.09).
    pub(crate) fn held_bounds(&self, node: NodeKey) -> Vec<Bound> {
        let declarations = &self.declarations;
        let declared = declarations
            .parameter_bounds
            .get(&node)
            .into_iter()
            .flatten();
        let implied = declarations.implied_bounds.get(&node).into_iter().flatten();
        declared.chain(implied).cloned().collect()
    }

    /// Converts every type parameter's trait bounds (T0035 for a wrong
    /// number of trait arguments, T0041 for an associated type the trait
    /// doesn't declare).
    pub(crate) fn convert_bounds(&mut self) {
        let project = self.project;
        for (node, expressions) in &project.trait_bounds {
            let Some(module_index) = project
                .modules
                .iter()
                .position(|module| module.id == node.module)
            else {
                continue;
            };
            let mut bounds = Vec::new();
            for expression in expressions {
                if let Some(callable) = &expression.callable {
                    self.convert_fn_bound(module_index, *node, expression, callable);
                } else {
                    let self_type = self.parameter_type(*node);
                    if let Some(bound) = self.convert_bound(module_index, self_type, expression) {
                        bounds.push(bound);
                    }
                }
            }
            let holds = |name: &str| {
                bounds
                    .iter()
                    .any(|bound| bound.trait_key == super::operators::prelude_trait(name))
            };
            let implied = if holds("Integer") {
                Some(integer_bounds(self.parameter_type(*node)))
            } else if holds("Float") {
                Some(float_bounds(self.parameter_type(*node)))
            } else if holds("Number") {
                Some(number_bounds(self.parameter_type(*node)))
            } else {
                None
            };
            if let Some(mut implied) = implied {
                // A bound declared too is held once.
                implied.retain(|bound| !holds(&bound.trait_key.name));
                self.declarations.implied_bounds.insert(*node, implied);
            }
            self.declarations.parameter_bounds.insert(*node, bounds);
        }
        // `where Pair<T>: Show`.
        for (declaration, predicates) in &project.where_predicates {
            let Some(module_index) = project
                .modules
                .iter()
                .position(|module| module.id == declaration.module)
            else {
                continue;
            };
            let module = &project.modules[module_index];
            let mut converted = Vec::new();
            for predicate in predicates {
                let ty = self.type_from_expression(module, &predicate.ty);
                for expression in &predicate.bounds {
                    let bound = if expression.path.len() == 1
                        && crate::resolver::BUILTIN_BOUNDS.contains(&expression.path[0].as_str())
                        && expression.arguments.is_empty()
                    {
                        Some(PredicateBound::Builtin(expression.path[0].clone()))
                    } else {
                        self.convert_bound(module_index, ty.clone(), expression)
                            .map(PredicateBound::Trait)
                    };
                    if let Some(bound) = bound {
                        converted.push((ty.clone(), bound));
                    }
                }
            }
            self.declarations
                .where_bounds
                .insert(*declaration, converted);
        }
        // `Self: Trait` in a trait's default bodies.
        self.declare_default_bodies();
    }

    fn convert_bound(
        &mut self,
        module_index: usize,
        self_type: Type,
        expression: &TypeExpression,
    ) -> Option<Bound> {
        let module = &self.project.modules[module_index];
        let Some(ReferenceTarget::Global(trait_key)) =
            self.references.get(&module.key(expression.id)).cloned()
        else {
            return None;
        };
        let (trait_module, trait_decl) = self
            .declarations
            .trait_definitions
            .get(&trait_key)
            .cloned()?;
        // Converted once: `S.Item` reads the same expressions (01 §05.06).
        let written: Vec<Type> = expression
            .arguments
            .iter()
            .map(|argument| self.declared_type(module_index, argument))
            .collect();
        let module = &self.project.modules[module_index];
        let this_type = (
            self.project.modules[trait_module].key(trait_decl.id),
            self_type,
        );
        let Some(arguments) = self.complete_arguments(
            trait_module,
            &trait_decl.type_parameters,
            written,
            Some(this_type),
        ) else {
            self.error(
                "T0035",
                generics::generic_arity_message(
                    &trait_decl.name,
                    &trait_decl.type_parameters,
                    expression.arguments.len(),
                ),
                module.source.range(expression.span),
            );
            return None;
        };
        let mut associated = Vec::new();
        for argument in &expression.associated {
            if trait_decl
                .associated_types
                .iter()
                .any(|declared| declared.name == argument.name)
            {
                let ty = self.declared_type(module_index, &argument.ty);
                associated.push((argument.name.clone(), ty));
            } else {
                self.error(
                    "T0041",
                    format!(
                        "trait `{}` declares no associated type `{}`",
                        trait_decl.name, argument.name
                    ),
                    module.source.range(argument.span),
                );
            }
        }
        Some(Bound {
            trait_key,
            arguments,
            associated,
        })
    }

    /// A bound as it reads with its types resolved: `Sequence<Item = i32>`.
    pub(crate) fn bound_text(&self, bound: &Bound) -> String {
        let parts: Vec<String> = bound
            .arguments
            .iter()
            .map(|argument| display_type(&self.resolve_type(argument)))
            .chain(
                bound
                    .associated
                    .iter()
                    .map(|(name, ty)| format!("{name} = {}", display_type(&self.resolve_type(ty)))),
            )
            .collect();
        if parts.is_empty() {
            bound.trait_key.name.clone()
        } else {
            format!("{}<{}>", bound.trait_key.name, parts.join(", "))
        }
    }

    /// The type of a trait's method as the trait declares it, without the
    /// receiver; `Self` and the trait's parameters are still parameters.
    pub(crate) fn trait_method_type(&mut self, trait_module: usize, method: &Function) -> Type {
        let key = self.project.modules[trait_module].key(method.id);
        if let Some(ty) = self.declarations.trait_method_types.get(&key) {
            return ty.clone();
        }
        let ty = self.function_type(
            trait_module,
            method,
            false,
            method.declared_receiver().is_some(),
            true,
        );
        self.declarations.trait_method_types.insert(key, ty.clone());
        ty
    }

    /// The methods named `name` that `parameter`'s bounds declare, typed
    /// for `parameter`. An associated type the bound leaves open is a
    /// projection, `S.Item` (01 §05.06).
    pub(crate) fn bound_methods(
        &mut self,
        parameter: NodeKey,
        name: &str,
        range: &SourceRange,
        explicit: Option<(&[TypeExpression], &crate::resolver::ResolvedModule)>,
        site: NodeKey,
    ) -> Vec<Candidate> {
        let bounds = self.held_bounds(parameter);
        let self_type = self.parameter_type(parameter);
        self.methods_of_bounds(self_type, bounds, name, range, explicit, site)
    }

    /// The methods named `name` that `bounds` give a value of `self_type`:
    /// a type parameter's bounds, or the `where` predicates on a type
    /// (`where Pair<T>: Show`).
    pub(crate) fn methods_of_bounds(
        &mut self,
        self_type: Type,
        bounds: Vec<Bound>,
        name: &str,
        range: &SourceRange,
        explicit: Option<(&[TypeExpression], &crate::resolver::ResolvedModule)>,
        site: NodeKey,
    ) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        for bound in bounds {
            let Some((trait_module, trait_decl)) = self
                .declarations
                .trait_definitions
                .get(&bound.trait_key)
                .cloned()
            else {
                continue;
            };
            let Some(method) = trait_decl.methods.iter().find(|method| method.name == name) else {
                continue;
            };
            let declared = self.trait_method_type(trait_module, method);
            let declaring = &self.project.modules[trait_module];
            let mut map: HashMap<NodeKey, Type> = HashMap::new();
            map.insert(declaring.key(trait_decl.id), self_type.clone());
            for (declared_parameter, argument) in
                trait_decl.type_parameters.iter().zip(&bound.arguments)
            {
                map.insert(declaring.key(declared_parameter.id), argument.clone());
            }
            for associated in &trait_decl.associated_types {
                let key = declaring.key(associated.id);
                if let Some((_, ty)) = bound
                    .associated
                    .iter()
                    .find(|(pinned, _)| pinned == &associated.name)
                {
                    map.insert(key, ty.clone());
                    continue;
                }
                // Left open, it is the projection `S.Item` (01 §05.06).
                map.insert(
                    key,
                    Type::Projection {
                        base: Box::new(self_type.clone()),
                        trait_key: bound.trait_key.clone(),
                        arguments: bound.arguments.clone(),
                        associated: associated.name.clone(),
                    },
                );
            }
            // A generic trait method's own parameters.
            let ty = self.instantiate_trait_method(
                trait_module,
                method,
                substitute(&declared, &map),
                explicit,
                range.clone(),
                site,
            );
            candidates.push(Candidate {
                origin: self.bound_text(&bound),
                ty,
                receiver: method.declared_receiver(),
                via: MethodVia::Bound,
                arguments: bound.arguments.clone(),
            });
        }
        candidates
    }

    /// The methods of each trait a value is coerced to `dyn` of.
    pub(crate) fn dynamic_trait_methods(
        &mut self,
    ) -> BTreeMap<SymbolKey, super::DynamicTraitMethods> {
        let keys: BTreeSet<SymbolKey> = self
            .output
            .dynamic_coercions
            .iter()
            .filter_map(|coercion| match &coercion.target {
                Type::DynamicTrait { trait_key, .. } => Some(trait_key.clone()),
                _ => None,
            })
            .collect();
        let mut traits = BTreeMap::new();
        for key in keys {
            let Some((module, decl)) = self.declarations.trait_definitions.get(&key).cloned()
            else {
                continue;
            };
            let declaring = &self.project.modules[module];
            let parameters = decl
                .type_parameters
                .iter()
                .map(|parameter| declaring.key(parameter.id))
                .collect();
            let associated = decl
                .associated_types
                .iter()
                .map(|associated| (associated.name.clone(), declaring.key(associated.id)))
                .collect();
            let methods = decl
                .methods
                .iter()
                .map(|method| (method.name.clone(), self.trait_method_type(module, method)))
                .collect();
            traits.insert(
                key,
                super::DynamicTraitMethods {
                    parameters,
                    associated,
                    methods,
                },
            );
        }
        traits
    }

    /// The method `name` of the `@dyn` trait `dynamic` names, typed with
    /// its arguments and associated types. `Self` appears only in `this`,
    /// which the declaration check made sure of.
    pub(crate) fn dynamic_trait_method(&mut self, dynamic: &Type, name: &str) -> Option<Candidate> {
        let Type::DynamicTrait {
            trait_key,
            arguments,
            associated,
            ..
        } = dynamic
        else {
            return None;
        };
        let (trait_module, trait_decl) = self
            .declarations
            .trait_definitions
            .get(trait_key)
            .cloned()?;
        let method = trait_decl
            .methods
            .iter()
            .find(|method| method.name == name)?;
        let declared = self.trait_method_type(trait_module, method);
        let declaring = &self.project.modules[trait_module];
        let mut map: HashMap<NodeKey, Type> = HashMap::new();
        map.insert(declaring.key(trait_decl.id), Type::Error);
        for (declared_parameter, argument) in trait_decl.type_parameters.iter().zip(arguments) {
            map.insert(declaring.key(declared_parameter.id), argument.clone());
        }
        for declared_associated in &trait_decl.associated_types {
            let ty = associated
                .iter()
                .find(|(pinned, _)| pinned == &declared_associated.name)
                .map_or(Type::Error, |(_, ty)| ty.clone());
            map.insert(declaring.key(declared_associated.id), ty);
        }
        Some(Candidate {
            origin: self.bound_text(&Bound {
                trait_key: trait_key.clone(),
                arguments: arguments.clone(),
                associated: associated.clone(),
            }),
            ty: substitute(&declared, &map),
            receiver: method.declared_receiver(),
            via: MethodVia::Dynamic,
            arguments: arguments.clone(),
        })
    }

    /// T0036 for a method no bound of `parameter` declares, naming the
    /// trait to add when exactly one declares it.
    pub(crate) fn report_missing_bound_method(
        &mut self,
        parameter: &str,
        name: &str,
        range: SourceRange,
    ) {
        let declaring: Vec<String> = self
            .declarations
            .trait_definitions
            .values()
            .filter(|(_, trait_decl)| trait_decl.methods.iter().any(|method| method.name == name))
            .map(|(_, trait_decl)| {
                if trait_decl.type_parameters.is_empty() {
                    trait_decl.name.clone()
                } else {
                    format!("{}<…>", trait_decl.name)
                }
            })
            .collect();
        let hint = match declaring.as_slice() {
            [one] => format!("; add the bound `{parameter}: {one}`"),
            [] => String::new(),
            _ => format!(
                "; add a bound naming one of the traits that declare it: {}",
                declaring
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        self.error(
            "T0036",
            format!("`{parameter}` has no method `{name}`: none of its bounds declares it{hint}"),
            range,
        );
    }

    /// The impls of one generic trait that each give `receiver` a method
    /// `name`, when there are several; one is picked per call.
    pub(crate) fn impl_overloads(&self, receiver: &Type, name: &str) -> Option<Vec<Candidate>> {
        let candidates = self.impl_candidates(receiver, name);
        (candidates.len() >= 2).then_some(candidates)
    }

    /// Every impl of a trait that gives `receiver` a method `name`.
    pub(crate) fn impl_candidates(&self, receiver: &Type, name: &str) -> Vec<Candidate> {
        let Some(key) = method_owner_for(receiver, name, &|key, name| self.has_method(key, name))
        else {
            return Vec::new();
        };
        let method_key = key.member(name, SymbolKind::Method);
        let Some(overloads) = self.declarations.method_overloads.get(&method_key) else {
            return Vec::new();
        };
        overloads
            .iter()
            .map(|(origin, node, receiver, arguments)| Candidate {
                origin: origin.clone(),
                ty: self
                    .declarations
                    .method_node_types
                    .get(node)
                    .cloned()
                    .unwrap_or(Type::Error),
                receiver: *receiver,
                via: MethodVia::Impl,
                arguments: arguments.clone(),
            })
            .collect()
    }

    /// A call that several methods could answer: the one whose parameters
    /// take the arguments is called. None is T0045, several T0046.
    pub(crate) fn infer_overloaded_call(
        &mut self,
        module_index: usize,
        call: &Expression,
        callee: &Expression,
        name: &str,
        candidates: Vec<Candidate>,
        arguments: &[Expression],
    ) -> Type {
        let module = &self.project.modules[module_index];
        let shapes: Vec<ArgumentShape> = arguments
            .iter()
            .map(|argument| match argument_shape(argument) {
                Some(shape) => shape,
                None => ArgumentShape::Typed(self.infer_expression(module_index, argument, None)),
            })
            .collect();
        let mut fitting = self.fitting_candidates(&candidates, &shapes);
        // A number literal whose width no use has fixed yet takes its
        // default when it alone leaves the choice open: `Tagged { tag: 7; }`
        // calls the impl for `Tagged<T, i32>` (06 §15.09).
        if fitting.len() > 1 {
            let defaulted: Vec<ArgumentShape> = shapes
                .iter()
                .map(|shape| match shape {
                    ArgumentShape::Typed(ty) => {
                        ArgumentShape::Typed(self.with_default_literals(ty))
                    }
                    other => other.clone(),
                })
                .collect();
            let narrowed = self.fitting_candidates(&candidates, &defaulted);
            if narrowed.len() == 1 {
                fitting = narrowed;
            }
        }
        let origins = |indices: &mut dyn Iterator<Item = usize>| {
            indices
                .map(|index| format!("`{}`", candidates[index].origin))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let range = module.source.range(call.span);
        let chosen = match fitting.as_slice() {
            [chosen] => *chosen,
            [] => {
                self.error(
                    "T0045",
                    format!(
                        "no `{name}` takes these arguments; it comes from {}",
                        origins(&mut (0..candidates.len()))
                    ),
                    range,
                );
                self.infer_literal_arguments(module_index, arguments, &shapes);
                return Type::Error;
            }
            several => {
                self.error(
                    "T0046",
                    format!(
                        "`{name}` from {} all take these arguments; give the argument a type, as in `1i64`",
                        origins(&mut several.iter().copied())
                    ),
                    range,
                );
                self.infer_literal_arguments(module_index, arguments, &shapes);
                return Type::Error;
            }
        };
        let candidate = candidates[chosen].clone();
        self.record_bound_receiver(module_index, callee, candidate.receiver);
        self.record_method_call(module_index, callee, &candidate);
        let (parameters, result) = callable_parts(&self.resolve_type(&candidate.ty))
            .expect("a fitting candidate is callable");
        let mut placeholders = Vec::new();
        for ((argument, shape), parameter) in arguments.iter().zip(shapes).zip(parameters) {
            match shape {
                ArgumentShape::Integer | ArgumentShape::Float => {
                    let target = unwrap_reference_type(parameter.clone());
                    self.infer_expression(module_index, argument, Some(target));
                    self.lend_to_read(module_index, argument, &parameter);
                }
                ArgumentShape::Placeholder => {
                    placeholders.push(self.infer_expression(
                        module_index,
                        argument,
                        Some(parameter),
                    ));
                }
                ArgumentShape::Typed(ty) => {
                    let range = self.project.modules[module_index]
                        .source
                        .range(argument.span);
                    // A value is read through a read parameter's view.
                    let target = match self.resolve_type(&ty) {
                        Type::Reference { .. } => parameter.clone(),
                        _ => {
                            self.lend_to_read(module_index, argument, &parameter);
                            unwrap_reference_type(parameter.clone())
                        }
                    };
                    self.unify(target, ty, range, "argument");
                }
            }
        }
        if placeholders.is_empty() {
            return result;
        }
        let key = self.project.modules[module_index].key(call.id);
        self.record_closure_site(module_index, key, call.span);
        Type::Closure {
            lambda: key,
            parameters: placeholders,
            result: Box::new(result),
            generics: self.enclosing_generic_arguments(),
        }
    }

    /// An unmarked value given to a read parameter is lent for the call
    /// (02 §06.01.06 "Modes").
    fn lend_to_read(&mut self, module_index: usize, argument: &Expression, parameter: &Type) {
        let read = matches!(
            self.resolve_type(parameter),
            Type::Reference { mutable: false, .. }
        );
        if read && !matches!(argument.kind, ExpressionKind::Unary { .. }) {
            let key = self.project.modules[module_index].key(argument.id);
            self.output
                .elaborations
                .insert(key, Elaboration::Borrow { mutable: false });
        }
    }

    /// The candidates whose parameters take arguments of these shapes.
    pub(crate) fn fitting_candidates(
        &self,
        candidates: &[Candidate],
        shapes: &[ArgumentShape],
    ) -> Vec<usize> {
        candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                let Some((parameters, _)) = callable_parts(&self.resolve_type(&candidate.ty))
                else {
                    return false;
                };
                parameters.len() == shapes.len()
                    && parameters.iter().zip(shapes).all(|(parameter, shape)| {
                        let parameter = self.resolve_type(parameter);
                        // A read parameter is a view; a literal is read
                        // through it (02 §06.01.07).
                        let parameter = match shape {
                            ArgumentShape::Integer | ArgumentShape::Float => {
                                unwrap_reference_type(parameter)
                            }
                            // A value given to a read parameter is lent.
                            ArgumentShape::Typed(ty)
                                if !matches!(self.resolve_type(ty), Type::Reference { .. })
                                    && matches!(
                                        parameter,
                                        Type::Reference { mutable: false, .. }
                                    ) =>
                            {
                                unwrap_reference_type(parameter)
                            }
                            _ => parameter,
                        };
                        match shape {
                            ArgumentShape::Integer => matches!(
                                parameter,
                                Type::Integer { .. }
                                    | Type::Isize
                                    | Type::Usize
                                    | Type::Variable(_)
                                    | Type::Error
                            ),
                            ArgumentShape::Float => {
                                is_float(&parameter)
                                    || matches!(parameter, Type::Variable(_) | Type::Error)
                            }
                            ArgumentShape::Placeholder => true,
                            ArgumentShape::Typed(ty) => {
                                compatible(&parameter, &self.resolve_type(ty))
                            }
                        }
                    })
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// `ty` resolved all through, with each number literal no use has
    /// fixed read as its default, `i32` or `f32`.
    pub(crate) fn with_default_literals(&self, ty: &Type) -> Type {
        if let Some((_, float)) = self.pending_literal(ty) {
            return if float {
                Type::Float { bits: 32 }
            } else {
                Type::Integer {
                    signed: true,
                    bits: 32,
                }
            };
        }
        match self.resolve_type(ty) {
            Type::Named(key, arguments) => Type::Named(
                key,
                arguments
                    .iter()
                    .map(|argument| self.with_default_literals(argument))
                    .collect(),
            ),
            Type::Tuple(elements) => Type::Tuple(
                elements
                    .iter()
                    .map(|element| self.with_default_literals(element))
                    .collect(),
            ),
            Type::Reference { mutable, target } => Type::Reference {
                mutable,
                target: Box::new(self.with_default_literals(&target)),
            },
            other => other,
        }
    }

    pub(crate) fn infer_literal_arguments(
        &mut self,
        module_index: usize,
        arguments: &[Expression],
        shapes: &[ArgumentShape],
    ) {
        for (argument, shape) in arguments.iter().zip(shapes) {
            if !matches!(shape, ArgumentShape::Typed(_)) {
                self.infer_expression(module_index, argument, None);
            }
        }
    }

    /// Records which method the call through `callee` (`receiver.name`)
    /// resolved to: how, and the trait as written (empty for none) with
    /// its arguments.
    pub(crate) fn record_method_call(
        &mut self,
        module_index: usize,
        callee: &Expression,
        candidate: &Candidate,
    ) {
        let (via, origin) = (candidate.via, &candidate.origin);
        let module = &self.project.modules[module_index];
        let ExpressionKind::Field { name, .. } = &callee.kind else {
            return;
        };
        self.output.method_calls.insert(
            module.key(callee.id),
            MethodCall {
                range: module.source.range(callee.span),
                name: name.clone(),
                via,
                trait_name: (via != MethodVia::Inherent).then(|| origin.to_owned()),
                trait_arguments: candidate
                    .arguments
                    .iter()
                    .map(|argument| self.resolve_type(argument))
                    .collect(),
            },
        );
    }

    /// Records how a method called through a bound takes `this`, keyed by
    /// the receiver expression, for the ownership checker.
    pub(crate) fn record_bound_receiver(
        &mut self,
        module_index: usize,
        callee: &Expression,
        receiver: Option<ReceiverMode>,
    ) {
        let module = &self.project.modules[module_index];
        if let (ExpressionKind::Field { value, name }, Some(mode)) = (&callee.kind, receiver) {
            if !self.is_type_qualifier(module, value) {
                self.output
                    .bound_receivers
                    .insert(module.key(value.id), mode);
                if mode == ReceiverMode::Mutable {
                    self.check_mutable_receiver(module_index, value, name);
                }
            }
        }
    }

    /// The impls of `bound`'s trait for `ty` whose arguments may match.
    /// The impls of `bound`'s trait that `ty` and the bound's arguments
    /// match, each instantiated: a generic impl's parameters take what they matched, and must meet their own bounds, checked
    /// `depth` impls deep. A parameter left unmatched, because `ty` still
    /// holds an inference variable, becomes an error type, which unifies
    /// with anything.
    fn matching_implementations_at(
        &self,
        ty: &Type,
        bound: &Bound,
        depth: usize,
    ) -> Vec<Implementation> {
        self.instantiated_implementations(ty, &bound.trait_key, Some(&bound.arguments), depth)
    }

    /// The impls of `trait_key` whose target `ty` is an instance of, with
    /// the impl's type parameters replaced by what they matched and the
    /// impl's bounds met: `impl<T: Ord> Ord for Pair<T>` for `Pair<i32>`.
    /// With `arguments`, only the impls at those trait arguments.
    pub(crate) fn instantiated_implementations(
        &self,
        ty: &Type,
        trait_key: &SymbolKey,
        arguments: Option<&[Type]>,
        depth: usize,
    ) -> Vec<Implementation> {
        let mut matching = Vec::new();
        for implementation in &self.declarations.implementations {
            if implementation.trait_key != *trait_key
                || arguments.is_some_and(|wanted| implementation.arguments.len() != wanted.len())
            {
                continue;
            }
            let mut bindings = HashMap::new();
            let matched = match_pattern(
                &implementation.target,
                ty,
                &implementation.parameters,
                &mut bindings,
            ) && arguments
                .into_iter()
                .flatten()
                .zip(&implementation.arguments)
                .all(|(want, have)| {
                    match_pattern(
                        have,
                        &self.resolve_type(want),
                        &implementation.parameters,
                        &mut bindings,
                    )
                });
            if !matched {
                continue;
            }
            if implementation.parameters.is_empty() {
                matching.push(implementation.clone());
                continue;
            }
            // The bounds hold of an open type; the impl's types keep it open.
            let mut open = bindings.clone();
            super::generic_impls::bind_open_parameters(
                &implementation.target,
                &self.resolve_type(ty),
                &implementation.parameters,
                &mut open,
            );
            for parameter in &implementation.parameters {
                bindings.entry(*parameter).or_insert(Type::Error);
                open.entry(*parameter).or_insert(Type::Error);
            }
            if !self.impl_bounds_hold(&implementation.parameters, &bindings, depth) {
                continue;
            }
            let bindings = open;
            matching.push(Implementation {
                trait_key: implementation.trait_key.clone(),
                arguments: implementation
                    .arguments
                    .iter()
                    .map(|argument| substitute(argument, &bindings))
                    .collect(),
                target: substitute(&implementation.target, &bindings),
                associated: implementation
                    .associated
                    .iter()
                    .map(|(name, ty)| (name.clone(), substitute(ty, &bindings)))
                    .collect(),
                parameters: Vec::new(),
            });
        }
        matching
    }

    /// Whether each impl parameter, bound to a type, meets the parameter's
    /// bounds: `T: Show` in `impl<T: Show> Show for Pair<T>`.
    pub(crate) fn impl_bounds_hold(
        &self,
        parameters: &[NodeKey],
        bindings: &HashMap<NodeKey, Type>,
        depth: usize,
    ) -> bool {
        if depth >= IMPL_DEPTH {
            return false;
        }
        parameters.iter().all(|parameter| {
            let Some(ty) = bindings.get(parameter) else {
                return true;
            };
            let builtin = self
                .project
                .type_parameters
                .get(parameter)
                .map(|info| info.bounds.clone())
                .unwrap_or_default();
            let builtin_hold = builtin
                .iter()
                .filter(|bound| crate::resolver::BUILTIN_BOUNDS.contains(&bound.as_str()))
                .all(|bound| self.satisfies_builtin_bound(ty, bound));
            builtin_hold
                && self
                    .declarations
                    .parameter_bounds
                    .get(parameter)
                    .into_iter()
                    .flatten()
                    .all(|bound| {
                        self.satisfies_trait_bound_at(
                            ty,
                            &substitute_bound(bound, bindings),
                            depth + 1,
                        )
                    })
        })
    }

    /// The associated types and arguments `ty`'s one matching impl (or
    /// bound, for a type parameter) gives `bound`, as pairs to unify.
    fn bound_equations(&self, ty: &Type, bound: &Bound) -> Option<Vec<(Type, Type)>> {
        self.bound_equations_at(ty, bound, 0)
    }

    fn bound_equations_at(
        &self,
        ty: &Type,
        bound: &Bound,
        depth: usize,
    ) -> Option<Vec<(Type, Type)>> {
        let declared = match ty {
            Type::Parameter { .. } | Type::Projection { .. } => {
                // A projection's bounds are its declaration's (01 §05.06).
                let declared: Vec<Bound> = match ty {
                    Type::Parameter { node, .. } => self.held_bounds(*node),
                    _ => self.projection_bounds(ty),
                };
                let mut matching = declared.iter().filter(|declared| {
                    declared.trait_key == bound.trait_key
                        && declared.arguments.len() == bound.arguments.len()
                        && declared
                            .arguments
                            .iter()
                            .zip(&bound.arguments)
                            .all(|(have, want)| compatible(have, &self.resolve_type(want)))
                });
                match (matching.next(), matching.next()) {
                    (Some(one), None) => Some((one.arguments.clone(), one.associated.clone())),
                    (Some(_), Some(_)) => return None,
                    // A blanket impl may still cover it.
                    (None, _) => None,
                }
            }
            _ => None,
        };
        let (arguments, associated) = match declared {
            Some(found) => found,
            None => {
                let matching = self.matching_implementations_at(ty, bound, depth);
                match matching.as_slice() {
                    [one] => (one.arguments.clone(), one.associated.clone()),
                    // Numbers and the like have the operator traits built in.
                    [] if !matches!(ty, Type::Parameter { .. } | Type::Projection { .. }) => {
                        self.builtin_implementation(ty, &bound.trait_key)?
                    }
                    _ => return None,
                }
            }
        };
        let mut equations: Vec<(Type, Type)> =
            bound.arguments.iter().cloned().zip(arguments).collect();
        for (name, pinned) in &bound.associated {
            if let Some((_, have)) = associated.iter().find(|(have, _)| have == name) {
                equations.push((pinned.clone(), have.clone()));
            }
        }
        Some(equations)
    }

    /// The pairs to unify when `concrete` coerces to the `dyn Trait`
    /// `dynamic`: `None` when `concrete` has no impl of the trait, or more
    /// than one that could match.
    pub(crate) fn dynamic_trait_equations(
        &self,
        dynamic: &Type,
        concrete: &Type,
    ) -> Option<Vec<(Type, Type)>> {
        let Type::DynamicTrait {
            trait_key,
            arguments,
            associated,
            ..
        } = dynamic
        else {
            return None;
        };
        let bound = Bound {
            trait_key: trait_key.clone(),
            arguments: arguments.clone(),
            associated: associated.clone(),
        };
        self.bound_equations(&self.resolve_type(concrete), &bound)
    }

    /// Whether `ty` satisfies the trait bound `bound`, its parameters
    /// already substituted: an impl of the trait for `ty` with the bound's
    /// arguments and pinned associated types, or, for a type parameter, a
    /// bound of its own that says as much.
    pub(crate) fn satisfies_trait_bound(&self, ty: &Type, bound: &Bound) -> bool {
        self.satisfies_trait_bound_at(ty, bound, 0)
    }

    fn satisfies_trait_bound_at(&self, ty: &Type, bound: &Bound, depth: usize) -> bool {
        let ty = self.resolve_type(ty);
        if matches!(ty, Type::Variable(_) | Type::Error) {
            return true;
        }
        if !matches!(ty, Type::Parameter { .. } | Type::Projection { .. })
            && self.matching_implementations_at(&ty, bound, depth).len() > 1
        {
            // Arguments not yet known; another check fixes them.
            return true;
        }
        match self.bound_equations_at(&ty, bound, depth) {
            Some(equations) => equations
                .iter()
                .all(|(want, have)| compatible(&self.resolve_type(want), &self.resolve_type(have))),
            None => false,
        }
    }

    /// Unifies what the impls of the bounds of each pending instantiation
    /// from `since` on fix: `first(mut counter)` with
    /// `S: Sequence<Item = E>` makes `E` the `Item` of `Counter`. Equations
    /// that don't hold are left for `check_instantiations` to report.
    pub(crate) fn apply_bound_equations(&mut self, since: usize) {
        let pending: Vec<(Vec<NodeKey>, Vec<Type>, SourceRange)> = self
            .deferred
            .pending_instantiations
            .iter()
            .skip(since)
            .map(|pending| {
                (
                    pending.parameters.clone(),
                    pending.arguments.clone(),
                    pending.range.clone(),
                )
            })
            .collect();
        for (parameters, arguments, range) in pending {
            let map: HashMap<NodeKey, Type> = parameters
                .iter()
                .copied()
                .zip(arguments.iter().cloned())
                .collect();
            for (node, argument) in parameters.iter().zip(&arguments) {
                let argument = self.resolve_type(argument);
                if matches!(argument, Type::Variable(_) | Type::Error) {
                    continue;
                }
                let bounds = self
                    .declarations
                    .parameter_bounds
                    .get(node)
                    .cloned()
                    .unwrap_or_default();
                let mut all_equations: Vec<Vec<(Type, Type)>> = bounds
                    .iter()
                    .filter_map(|bound| {
                        self.bound_equations(&argument, &substitute_bound(bound, &map))
                    })
                    .collect();
                // An `Fn` bound fixes the types its signature names: `U` in
                // `F: Fn(T) -> U` is the closure's result.
                if let Some((parameters, result)) = self.declarations.fn_bounds.get(node) {
                    let bound = (
                        parameters.iter().map(|ty| substitute(ty, &map)).collect(),
                        substitute(result, &map),
                    );
                    all_equations.extend(self.fn_bound_equations(&argument, &bound));
                }
                for equations in all_equations {
                    for (want, have) in equations {
                        let (want, have) = (self.resolve_type(&want), self.resolve_type(&have));
                        if want != have && compatible(&want, &have) {
                            self.unify(want, have, range.clone(), "associated type");
                        }
                    }
                }
            }
        }
    }
}

/// `bound` with type parameters replaced through `map`.
pub(crate) fn substitute_bound(bound: &Bound, map: &HashMap<NodeKey, Type>) -> Bound {
    Bound {
        trait_key: bound.trait_key.clone(),
        arguments: bound
            .arguments
            .iter()
            .map(|argument| substitute(argument, map))
            .collect(),
        associated: bound
            .associated
            .iter()
            .map(|(name, ty)| (name.clone(), substitute(ty, map)))
            .collect(),
    }
}

/// An unsuffixed number literal, possibly negated, or a `$`.
pub(crate) fn argument_shape(argument: &Expression) -> Option<ArgumentShape> {
    let literal = match &argument.kind {
        ExpressionKind::Placeholder => return Some(ArgumentShape::Placeholder),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negative,
            operand,
        } => &operand.kind,
        kind => kind,
    };
    match literal {
        ExpressionKind::Literal(Literal::Integer(raw)) if integer_suffix(raw).is_none() => {
            Some(ArgumentShape::Integer)
        }
        ExpressionKind::Literal(Literal::Float(raw)) if float_suffix(raw).is_none() => {
            Some(ArgumentShape::Float)
        }
        _ => None,
    }
}
