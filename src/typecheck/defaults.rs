//! Trait default method bodies (01 §05.04). A trait method with a
//! body is checked once, in the trait, as a generic body: `Self`, the
//! trait's parameters and its associated types are its type parameters,
//! and `Self` is bound by the trait itself, so the body calls the trait's
//! other methods as generic code calls a bound's. An impl that leaves the
//! method out inherits it: the method is declared under the impl's key,
//! with the trait's parameters mapped to the impl's types.

use crate::ast::{Function, ImplDeclaration, ReceiverMode, TraitDeclaration, TypeParameter};
use crate::resolver::{NodeKey, SymbolKey, SymbolKind};
use std::collections::HashMap;

use super::bounds::Bound;
use super::*;

/// A method an impl inherits from its trait's default: the trait's module,
/// the method, and the impl's type for each of the trait's parameters
/// (`Self`, the trait's own, its associated types), in the order of
/// [`default_parameters`].
pub(crate) type Inherited = (usize, Function, Vec<(NodeKey, Type)>);

/// What a default body is generic in: `Self`, the trait's type parameters,
/// then its associated types, as type parameters of the trait's module.
pub(crate) fn default_parameters(trait_decl: &TraitDeclaration) -> Vec<TypeParameter> {
    let mut parameters = vec![TypeParameter {
        id: trait_decl.id,
        name: "Self".to_owned(),
        bounds: Vec::new(),
        default: None,
        span: trait_decl.span,
    }];
    parameters.extend(trait_decl.type_parameters.iter().cloned());
    parameters.extend(
        trait_decl
            .associated_types
            .iter()
            .map(|associated| TypeParameter {
                id: associated.id,
                name: format!("Self.{}", associated.name),
                bounds: Vec::new(),
                default: None,
                span: associated.span,
            }),
    );
    parameters
}

impl<'a> TypeChecker<'a> {
    /// Binds each trait's `Self` by the trait (`Self: Trait<its parameters>`)
    /// and declares each default body as a generic method of the trait's
    /// module, checked with the other functions.
    pub(crate) fn declare_default_bodies(&mut self) {
        let traits: Vec<(SymbolKey, (usize, TraitDeclaration))> = self
            .declarations
            .trait_definitions
            .iter()
            .filter(|(_, (_, trait_decl))| {
                trait_decl
                    .methods
                    .iter()
                    .any(|method| method.body.is_some())
            })
            .map(|(key, definition)| (key.clone(), definition.clone()))
            .collect();
        for (trait_key, (trait_module, trait_decl)) in traits {
            let module = &self.project.modules[trait_module];
            let self_node = module.key(trait_decl.id);
            let bound = Bound {
                trait_key: trait_key.clone(),
                arguments: trait_decl
                    .type_parameters
                    .iter()
                    .map(|parameter| self.parameter_type(module.key(parameter.id)))
                    .collect(),
                associated: trait_decl
                    .associated_types
                    .iter()
                    .map(|associated| {
                        (
                            associated.name.clone(),
                            self.parameter_type(module.key(associated.id)),
                        )
                    })
                    .collect(),
            };
            self.declarations
                .parameter_bounds
                .entry(self_node)
                .or_default()
                .push(bound);
            let parameters = default_parameters(&trait_decl);
            let self_type = self.parameter_type(self_node);
            for method in trait_decl
                .methods
                .iter()
                .filter(|method| method.body.is_some())
            {
                let node = module.key(method.id);
                let ty = self.trait_method_type(trait_module, method);
                self.declarations.method_node_types.insert(node, ty);
                let mut all = parameters.clone();
                all.extend(method.type_parameters.iter().cloned());
                self.declarations
                    .generic_functions
                    .insert(Generic::Method(node), (trait_module, all));
                self.declarations
                    .generic_nodes
                    .insert(Generic::Method(node), node);
                std::rc::Rc::make_mut(&mut self.declarations.functions).push(FunctionEntry {
                    module_index: trait_module,
                    function: method.clone(),
                    key: trait_key.member(&method.name, SymbolKind::Method),
                    receiver: Some(self_type.clone()),
                    receiver_mutable: matches!(
                        method.declared_receiver(),
                        Some(ReceiverMode::Mutable) | Some(ReceiverMode::Consume)
                    ),
                    exported: true,
                    impl_parameters: parameters.clone(),
                });
            }
        }
    }

    /// The methods the schema impl `implementation` inherits: its trait's
    /// methods with a default that the impl does not write, each with the
    /// impl's type for every trait parameter. `self_type` is the impl's
    /// target, in terms of the impl's own type parameters.
    pub(crate) fn inherited_methods(
        &mut self,
        module_index: usize,
        implementation: &ImplDeclaration,
        self_type: &Type,
    ) -> Vec<Inherited> {
        let module = &self.project.modules[module_index];
        if module.kind != crate::project::ModuleKind::Schema {
            return Vec::new();
        }
        let Some(trait_ref) = &implementation.trait_ref else {
            return Vec::new();
        };
        let project = self.project;
        let defaults: Vec<&Function> = self
            .inherited_defaults
            .get_or_init(|| {
                let mut by_impl: HashMap<usize, Vec<&Function>> = HashMap::new();
                for inherited in project.inherited_methods() {
                    by_impl
                        .entry(std::ptr::from_ref(inherited.implementation) as usize)
                        .or_default()
                        .push(inherited.method);
                }
                by_impl
            })
            .get(&(std::ptr::from_ref(implementation) as usize))
            .cloned()
            .unwrap_or_default();
        let Some(trait_key) = self
            .references
            .get(&module.key(trait_ref.id))
            .and_then(global_reference)
            .cloned()
        else {
            return Vec::new();
        };
        let Some((trait_module, trait_decl)) =
            self.declarations.trait_definitions.get(&trait_key).cloned()
        else {
            return Vec::new();
        };
        if defaults.is_empty() {
            return Vec::new();
        }
        let declaring = &self.project.modules[trait_module];
        let self_node = declaring.key(trait_decl.id);
        let arguments = self
            .impl_trait_arguments(module_index, implementation, self_type)
            .unwrap_or_default();
        let mut map = vec![(self_node, self_type.clone())];
        map.extend(
            trait_decl
                .type_parameters
                .iter()
                .map(|parameter| declaring.key(parameter.id))
                .zip(arguments),
        );
        for associated in &trait_decl.associated_types {
            let ty = match implementation
                .associated_types
                .iter()
                .find(|binding| binding.name == associated.name)
            {
                Some(binding) => self.declared_type(module_index, &binding.ty),
                None => Type::Error,
            };
            map.push((declaring.key(associated.id), ty));
        }
        defaults
            .into_iter()
            .map(|method| (trait_module, method.clone(), map.clone()))
            .collect()
    }

    /// The arguments `implementation` gives its trait, in terms of the
    /// impl's own type parameters, with the defaults it leaves out filled
    /// in. The impl's own check reports what is wrong with
    /// them, so this reports nothing.
    pub(crate) fn impl_trait_arguments(
        &mut self,
        module_index: usize,
        implementation: &ImplDeclaration,
        self_type: &Type,
    ) -> Option<Vec<Type>> {
        let project = self.project;
        let module = &project.modules[module_index];
        let trait_ref = implementation.trait_ref.as_ref()?;
        let trait_key = self
            .references
            .get(&module.key(trait_ref.id))
            .and_then(global_reference)
            .cloned()?;
        let (trait_module, trait_decl) = self
            .declarations
            .trait_definitions
            .get(&trait_key)
            .cloned()?;
        let self_node = project.modules[trait_module].key(trait_decl.id);
        let before = self.output.diagnostics.len();
        let written: Vec<Type> = trait_ref
            .arguments
            .iter()
            .map(|argument| self.type_from_expression(module, argument))
            .collect();
        let arguments = self
            .complete_arguments(
                trait_module,
                &trait_decl.type_parameters,
                written,
                Some((self_node, self_type.clone())),
            )
            .unwrap_or_else(|| vec![Type::Error; trait_decl.type_parameters.len()]);
        self.output.diagnostics.truncate(before);
        Some(arguments)
    }

    /// The type of an inherited method without `this`: the trait's
    /// signature with its parameters mapped to the impl's types.
    pub(crate) fn inherited_type(&mut self, inherited: &Inherited) -> Type {
        let (trait_module, method, map) = inherited;
        let declared = self.trait_method_type(*trait_module, method);
        let map: HashMap<NodeKey, Type> = map.iter().cloned().collect();
        substitute(&declared, &map)
    }
}
