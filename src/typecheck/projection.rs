//! Projection types (01 §05.06): `S.Item`, the associated type `Item` that
//! the impl meeting a bound of the type parameter `S` binds. In the body
//! that declares `S` it is rigid; once `S` stands for a known type it is
//! that impl's binding.

use crate::ast::TypeExpression;
use crate::resolver::{NodeKey, ReferenceTarget, ResolvedModule, SymbolKey};
use crate::source::SourceRange;

use super::bounds::Bound;
use super::*;

/// A unification that waits for a projection's base: `first(&mut c)`
/// with an unknown `c` makes `S.Item` of a variable, which equals the
/// other side once the variable is known.
pub(crate) struct ProjectionEquation {
    pub(crate) projection: Type,
    pub(crate) other: Type,
    pub(crate) range: SourceRange,
    pub(crate) context: String,
}

/// A bound of a type parameter whose trait declares the associated type.
struct Declaring<'e> {
    bound: &'e TypeExpression,
    trait_key: SymbolKey,
}

impl<'a> TypeChecker<'a> {
    /// The type `S.Item` names, written in `module` at `expression`, where
    /// `S` is the type parameter declared at `parameter`. The bounds of
    /// `S` that declare `Item` decide it: none is T0074; one that pins it
    /// (`S: Stream<Item = E>`) makes it `E`; otherwise exactly one may
    /// declare it (T0075).
    pub(crate) fn projection_type(
        &mut self,
        module: &ResolvedModule,
        expression: &TypeExpression,
        parameter: NodeKey,
        name: &str,
    ) -> Type {
        let range = module.source.range(expression.path_span);
        let parameter_type = self.parameter_type(parameter);
        let parameter_name = display_type(&parameter_type);
        let Some(parameter_module) = self
            .project
            .modules
            .iter()
            .position(|module| module.id == parameter.module)
        else {
            return Type::Error;
        };
        let project = self.project;
        let bounds: &[TypeExpression] = project
            .trait_bounds
            .get(&parameter)
            .map_or(&[], Vec::as_slice);
        let declaring: Vec<Declaring<'_>> = bounds
            .iter()
            .filter(|bound| bound.callable.is_none())
            .filter_map(|bound| {
                let key = project.modules[parameter_module].key(bound.id);
                let Some(ReferenceTarget::Global(trait_key)) = self.references.get(&key) else {
                    return None;
                };
                let (_, trait_decl) = self.declarations.trait_definitions.get(trait_key)?;
                trait_decl
                    .associated_types
                    .iter()
                    .any(|associated| associated.name == name)
                    .then(|| Declaring {
                        bound,
                        trait_key: trait_key.clone(),
                    })
            })
            .collect();
        if declaring.is_empty() {
            let hint = self.declaring_traits_hint(&parameter_name, name);
            self.error(
                "T0074",
                format!(
                    "`{parameter_name}` has no associated type `{name}`: none of its bounds declares it{hint}"
                ),
                range,
            );
            return Type::Error;
        }
        // A pinned bound wins: `S.Item` with `S: Stream<Item = E>` is `E`.
        if let Some(pinned) = declaring.iter().find_map(|declaring| {
            declaring
                .bound
                .associated
                .iter()
                .find(|argument| argument.name == name)
        }) {
            return self.declared_type(parameter_module, &pinned.ty);
        }
        if declaring.len() > 1 {
            let traits: Vec<String> = declaring
                .iter()
                .map(|declaring| format!("`{}`", declaring.trait_key.name))
                .collect();
            self.error(
                "T0075",
                format!(
                    "`{parameter_name}.{name}` is ambiguous: {} each declare `{name}`; pin it in one bound, as in `{parameter_name}: {}<{name} = …>`",
                    traits.join(" and "),
                    declaring[0].trait_key.name
                ),
                range,
            );
            return Type::Error;
        }
        let declaring = &declaring[0];
        let Some((trait_module, trait_decl)) = self
            .declarations
            .trait_definitions
            .get(&declaring.trait_key)
            .cloned()
        else {
            return Type::Error;
        };
        let written: Vec<Type> = declaring
            .bound
            .arguments
            .iter()
            .map(|argument| self.declared_type(parameter_module, argument))
            .collect();
        let this_type = (
            self.project.modules[trait_module].key(trait_decl.id),
            parameter_type.clone(),
        );
        // A wrong number of trait arguments is the bound's T0035.
        let Some(arguments) = self.complete_arguments(
            trait_module,
            &trait_decl.type_parameters,
            written,
            Some(this_type),
        ) else {
            return Type::Error;
        };
        Type::Projection {
            base: Box::new(parameter_type),
            trait_key: declaring.trait_key.clone(),
            arguments,
            associated: name.to_owned(),
        }
    }

    /// `; add the bound …` naming the traits that declare an associated
    /// type `name`, or nothing when none does.
    fn declaring_traits_hint(&self, parameter: &str, name: &str) -> String {
        let declaring: Vec<String> = self
            .declarations
            .trait_definitions
            .values()
            .filter(|(_, trait_decl)| {
                trait_decl
                    .associated_types
                    .iter()
                    .any(|associated| associated.name == name)
            })
            .map(|(_, trait_decl)| trait_decl.name.clone())
            .collect();
        match declaring.as_slice() {
            [] => String::new(),
            [one] => format!("; add the bound `{parameter}: {one}`"),
            several => format!(
                "; add a bound naming one of the traits that declare it: {}",
                several
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// The type `base.associated` stands for, its parts resolved. A type
    /// parameter whose bound pins it gives the pinned type; one whose
    /// bound leaves it open keeps the projection. A known type gives what
    /// its one matching impl binds. An unknown base keeps it, to wait.
    pub(crate) fn normalize_projection(
        &self,
        base: Type,
        trait_key: &SymbolKey,
        arguments: Vec<Type>,
        associated: &str,
    ) -> Type {
        let projection = |base: Type, arguments: Vec<Type>| Type::Projection {
            base: Box::new(base),
            trait_key: trait_key.clone(),
            arguments,
            associated: associated.to_owned(),
        };
        match &base {
            Type::Error => return Type::Error,
            Type::Variable(_) => return projection(base, arguments),
            Type::Parameter { node, .. } => {
                let bounds = self.declarations.parameter_bounds.get(node);
                let mut bounded = false;
                for bound in bounds.into_iter().flatten() {
                    if bound.trait_key != *trait_key
                        || bound.arguments.len() != arguments.len()
                        || !bound
                            .arguments
                            .iter()
                            .zip(&arguments)
                            .all(|(have, want)| traits::compatible(&self.resolve_type(have), want))
                    {
                        continue;
                    }
                    bounded = true;
                    if let Some((_, pinned)) =
                        bound.associated.iter().find(|(name, _)| name == associated)
                    {
                        return self.resolve_type(pinned);
                    }
                }
                if bounded {
                    return projection(base, arguments);
                }
            }
            _ if contains_unresolved_variable(&base) => return projection(base, arguments),
            _ => {}
        }
        let implementations =
            self.instantiated_implementations(&base, trait_key, Some(&arguments), 0);
        let bindings = match implementations.as_slice() {
            [implementation] => implementation.associated.clone(),
            // Numbers and the like have the operator traits built in.
            [] if !matches!(base, Type::Parameter { .. }) => {
                match self.builtin_implementation(&base, trait_key) {
                    Some((_, associated)) => associated,
                    None => return projection(base, arguments),
                }
            }
            _ => return projection(base, arguments),
        };
        match bindings.iter().find(|(name, _)| name == associated) {
            Some((_, bound)) => self.resolve_type(bound),
            None => projection(base, arguments),
        }
    }

    /// The trait bounds the declaration of `projection`'s associated type
    /// gives it (`type Item: Show;`), with `Self`, the trait's parameters
    /// and its other associated types those of the projection's base.
    pub(crate) fn projection_bounds(&self, projection: &Type) -> Vec<Bound> {
        let Type::Projection {
            base,
            trait_key,
            arguments,
            associated,
        } = projection
        else {
            return Vec::new();
        };
        let Some((trait_module, trait_decl)) = self.declarations.trait_definitions.get(trait_key)
        else {
            return Vec::new();
        };
        let declaring = &self.project.modules[*trait_module];
        let Some(declaration) = trait_decl
            .associated_types
            .iter()
            .find(|declared| declared.name == *associated)
        else {
            return Vec::new();
        };
        let mut map: HashMap<NodeKey, Type> = HashMap::new();
        map.insert(declaring.key(trait_decl.id), (**base).clone());
        for (parameter, argument) in trait_decl.type_parameters.iter().zip(arguments) {
            map.insert(declaring.key(parameter.id), argument.clone());
        }
        for other in &trait_decl.associated_types {
            map.insert(
                declaring.key(other.id),
                Type::Projection {
                    base: base.clone(),
                    trait_key: trait_key.clone(),
                    arguments: arguments.clone(),
                    associated: other.name.clone(),
                },
            );
        }
        self.declarations
            .parameter_bounds
            .get(&declaring.key(declaration.id))
            .into_iter()
            .flatten()
            .map(|bound| bounds::substitute_bound(bound, &map))
            .collect()
    }

    /// Whether `ty` is a projection whose base still holds an inference
    /// variable, so whether it equals another type isn't known yet.
    pub(crate) fn projection_waits(ty: &Type) -> bool {
        matches!(ty, Type::Projection { base, arguments, .. }
            if contains_unresolved_variable(base) || arguments.iter().any(contains_unresolved_variable))
    }

    /// Unifies each projection equation whose base is now known; the
    /// others stay. A base never known is the instantiation's T0003.
    pub(crate) fn apply_projection_equations(&mut self) {
        let waiting = std::mem::take(&mut self.deferred.projection_equations);
        for equation in waiting {
            let projection = self.resolve_type(&equation.projection);
            if Self::projection_waits(&projection) {
                self.deferred.projection_equations.push(equation);
                continue;
            }
            self.unify(
                projection,
                equation.other,
                equation.range,
                &equation.context,
            );
        }
    }
}

impl TypeCheckOutput {
    /// `ty` with the type parameters `map` names replaced, then each
    /// projection whose base that made known replaced by what the
    /// matching impl binds (01 §05.06). The stages after the checker
    /// instantiate a generic body's types with it, never with
    /// `substitute` alone, so no projection reaches them.
    pub fn instantiate(&self, ty: &Type, map: &HashMap<NodeKey, Type>) -> Type {
        normalize_projections(&generics::substitute(ty, map), &self.implementations)
    }
}

/// `ty` with each projection whose base is known replaced by the type the
/// matching impl in `implementations` binds, or the operator trait a
/// builtin type has built in gives; a projection of a type parameter
/// stays.
pub(crate) fn normalize_projections(ty: &Type, implementations: &BTreeSet<Implementation>) -> Type {
    let all = |types: &[Type]| {
        types
            .iter()
            .map(|ty| normalize_projections(ty, implementations))
            .collect()
    };
    match ty {
        Type::Projection {
            base,
            trait_key,
            arguments,
            associated,
        } => {
            let base = normalize_projections(base, implementations);
            let arguments: Vec<Type> = all(arguments);
            match bound_by_impl(&base, trait_key, &arguments, associated, implementations) {
                Some(bound) => normalize_projections(&bound, implementations),
                None => Type::Projection {
                    base: Box::new(base),
                    trait_key: trait_key.clone(),
                    arguments,
                    associated: associated.clone(),
                },
            }
        }
        Type::Named(key, arguments) => Type::Named(key.clone(), all(arguments)),
        Type::Tuple(elements) => Type::Tuple(all(elements)),
        Type::Reference { mutable, target } => Type::Reference {
            mutable: *mutable,
            target: Box::new(normalize_projections(target, implementations)),
        },
        Type::Function(parameters, result) => Type::Function(
            all(parameters),
            Box::new(normalize_projections(result, implementations)),
        ),
        Type::Closure {
            lambda,
            parameters,
            result,
            generics,
        } => Type::Closure {
            lambda: *lambda,
            parameters: all(parameters),
            result: Box::new(normalize_projections(result, implementations)),
            generics: all(generics),
        },
        Type::DynamicFunction {
            parameters,
            result,
            effects,
            capabilities,
        } => Type::DynamicFunction {
            parameters: all(parameters),
            result: Box::new(normalize_projections(result, implementations)),
            effects: *effects,
            capabilities: *capabilities,
        },
        Type::DynamicTrait { .. } => {
            ty.map_dynamic_trait(|ty| normalize_projections(ty, implementations))
        }
        _ => ty.clone(),
    }
}

/// What the impl of `trait_key<arguments>` for the known type `base`
/// binds to `associated`. Impls don't overlap (T0047), so the first
/// whose target and arguments match is the one.
fn bound_by_impl(
    base: &Type,
    trait_key: &SymbolKey,
    arguments: &[Type],
    associated: &str,
    implementations: &BTreeSet<Implementation>,
) -> Option<Type> {
    if matches!(
        base,
        Type::Parameter { .. } | Type::Variable(_) | Type::Error
    ) || contains_unresolved_variable(base)
    {
        return None;
    }
    for implementation in implementations {
        if implementation.trait_key != *trait_key
            || implementation.arguments.len() != arguments.len()
        {
            continue;
        }
        let mut bindings = HashMap::new();
        let matched = generic_impls::match_pattern(
            &implementation.target,
            base,
            &implementation.parameters,
            &mut bindings,
        ) && implementation
            .arguments
            .iter()
            .zip(arguments)
            .all(|(have, want)| {
                generic_impls::match_pattern(have, want, &implementation.parameters, &mut bindings)
            });
        if !matched {
            continue;
        }
        let (_, bound) = implementation
            .associated
            .iter()
            .find(|(name, _)| name == associated)?;
        return Some(generics::substitute(bound, &bindings));
    }
    // Numbers and `bool` have the operator traits built in, with `Output`
    // the operand's type.
    let operators = ["Add", "Sub", "Mul", "Div", "Rem", "Neg", "Not"];
    (trait_key.module == [crate::project::PRELUDE_MODULE]
        && operators.contains(&trait_key.name.as_str())
        && associated == "Output"
        && matches!(
            base,
            Type::Integer { .. } | Type::Isize | Type::Usize | Type::Float { .. } | Type::Bool
        ))
    .then(|| base.clone())
}
