//! Traits (01 §05.04): each `impl Trait for Type` is checked
//! against its trait. It binds every associated type and implements every
//! method (T0040), declares nothing else (T0041), and gives each method the
//! trait's signature with `Self`, the trait's arguments and its associated
//! types substituted (T0042). A type has one impl of a trait at each set of
//! arguments (T0047); impls never specialize.

use crate::diagnostic::{Diagnostic, RelatedLocation};
use crate::resolver::{NodeKey, ReferenceTarget, SymbolKey, SymbolKind, BUILTIN_BOUNDS};
use std::collections::{BTreeMap, HashMap};

use super::*;

/// One `impl Trait for Type`: the trait, its arguments, the type and the
/// types it binds to the trait's associated types, by name.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Implementation {
    pub trait_key: SymbolKey,
    pub arguments: Vec<Type>,
    pub target: Type,
    pub associated: Vec<(String, Type)>,
    /// The impl's type parameters: `T` in
    /// `impl<T: Show> Show for Pair<T>`, which `arguments`, `target` and
    /// `associated` may name. A type matches the impl when it is an
    /// instance of `target` whose parameters meet their bounds.
    pub parameters: Vec<NodeKey>,
}

/// A type an impl gives a trait parameter or an associated type, to check
/// against that declaration's bounds once every impl is known.
pub(crate) struct ImplBoundCheck {
    /// The trait parameter's or associated type's node.
    declaration: NodeKey,
    /// How the bound reads in messages: `Item`, `T`.
    name: String,
    ty: Type,
    trait_name: String,
    /// The trait's parameters and associated types, for bounds that name them.
    map: HashMap<NodeKey, Type>,
    range: crate::source::SourceRange,
}

/// The `impl` blocks of one implementation: its schema block first, then
/// the code blocks that hold its bodies.
/// What makes an impl unique: its trait, the trait's arguments and the type.
type ImplKey = (SymbolKey, Vec<Type>, Type);

struct ImplGroup {
    trait_key: SymbolKey,
    /// The target as written, `Pair<T>`.
    target_name: String,
    blocks: Vec<(usize, ImplDeclaration)>,
}

impl<'a> TypeChecker<'a> {
    /// Records each trait, and the type each impl binds to an associated
    /// type, so `Self.Item` in the impl converts to it.
    pub(crate) fn collect_traits(&mut self) {
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Trait(trait_decl) => {
                        let key = SymbolKey {
                            module: module.module_path.clone(),
                            name: trait_decl.name.clone(),
                            kind: SymbolKind::Trait,
                        };
                        if declaration
                            .attributes
                            .iter()
                            .any(|attribute| attribute.name == "dyn")
                        {
                            self.declarations.dyn_traits.insert(key.clone());
                        }
                        self.declarations
                            .trait_definitions
                            .insert(key, (module_index, trait_decl.clone()));
                    }
                    DeclarationKind::Impl(implementation) => {
                        let parameters: Vec<NodeKey> = implementation
                            .type_parameters
                            .iter()
                            .map(|parameter| module.key(parameter.id))
                            .collect();
                        for binding in &implementation.associated_types {
                            self.declarations.associated_bindings.insert(
                                module.key(binding.ty.id),
                                (module_index, binding.ty.clone(), parameters.clone()),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Checks each `@dyn trait` where it is declared (01 §05.04): every
    /// method takes `this` by reference, names `Self` in no other parameter
    /// and not in its result, and is not generic (T0050).
    pub(crate) fn check_dyn_traits(&mut self) {
        let dyn_traits: Vec<SymbolKey> = self.declarations.dyn_traits.iter().cloned().collect();
        for key in dyn_traits {
            let Some((trait_module, trait_decl)) =
                self.declarations.trait_definitions.get(&key).cloned()
            else {
                continue;
            };
            let self_node = self.project.modules[trait_module].key(trait_decl.id);
            for method in &trait_decl.methods {
                let reason = match method.declared_receiver() {
                    _ if !method.type_parameters.is_empty() => Some(
                        "is generic, and a `dyn` value's table holds one entry per method, not one per type argument",
                    ),
                    None => Some("takes no `this`, so there is no value to dispatch on"),
                    Some(ReceiverMode::Consume) => Some(
                        "takes `this` by value, and a `dyn` value has no size of its own; take `this` or `mut this`",
                    ),
                    Some(ReceiverMode::Shared | ReceiverMode::Mutable) => {
                        let declared = self.trait_method_type(trait_module, method);
                        let open = HashMap::from([(self_node, Type::Error)]);
                        (generics::substitute(&declared, &open) != declared).then_some(
                            "names `Self` outside `this`, and behind `dyn` the type `Self` stands for is unknown",
                        )
                    }
                };
                if let Some(reason) = reason {
                    let module = &self.project.modules[trait_module];
                    self.error(
                        "T0050",
                        format!(
                            "`{}` in `@dyn trait {}` {reason}",
                            method.name, trait_decl.name
                        ),
                        module.source.range(method.span),
                    );
                }
            }
        }
    }

    /// The type an impl binds to the `Self.Item` written at `site`.
    pub(crate) fn associated_type_at(&mut self, site: NodeKey) -> Option<Type> {
        let binding = *self.project.associated_types.get(&site)?;
        let (module_index, ty, parameters) =
            self.declarations.associated_bindings.get(&binding)?.clone();
        let ty = self.declared_type(module_index, &ty);
        // Written in a code module's generic impl, the schema impl's
        // parameters stand for the code impl's.
        let Some(site_parameters) = self.project.associated_type_parameters.get(&site) else {
            return Some(ty);
        };
        if site_parameters.len() != parameters.len() {
            return Some(ty);
        }
        let map: HashMap<NodeKey, Type> = parameters
            .iter()
            .zip(site_parameters)
            .map(|(schema, code)| (*schema, self.parameter_type(*code)))
            .collect();
        Some(generics::substitute(&ty, &map))
    }

    /// Checks every `impl` block's associated types, and each
    /// `impl Trait for Type` against its trait.
    pub(crate) fn check_trait_impls(&mut self) {
        let mut groups: BTreeMap<(SymbolKey, String, String), ImplGroup> = BTreeMap::new();
        for (module_index, module) in self.project.modules.iter().enumerate() {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(implementation) = &declaration.kind else {
                    continue;
                };
                let Some(trait_ref) = &implementation.trait_ref else {
                    if implementation.is_unsafe {
                        self.error(
                            "T0080",
                            "`unsafe` goes on a `when Send` or `when Sync` section; a block is written without it",
                            module.source.range(implementation.span),
                        );
                    }
                    // An inherent impl has no trait to take associated types from.
                    for binding in &implementation.associated_types {
                        self.error(
                            "T0041",
                            format!(
                                "`type {}` belongs to a trait; an `impl` without a trait has no associated types",
                                binding.name
                            ),
                            module.source.range(binding.span),
                        );
                    }
                    continue;
                };
                if self
                    .declarations
                    .invalid_impls
                    .contains(&(module_index, implementation.span.start))
                {
                    continue;
                }
                let global = |node: NodeId| match self.references.get(&module.key(node)) {
                    Some(ReferenceTarget::Global(key)) => Some(key.clone()),
                    _ => None,
                };
                // A blanket impl's target is its own type parameter.
                let target_known = global(implementation.target.id).is_some()
                    || matches!(
                        self.references.get(&module.key(implementation.target.id)),
                        Some(ReferenceTarget::Local { .. })
                    );
                let Some(trait_key) = global(trait_ref.id) else {
                    continue;
                };
                if trait_key.kind != SymbolKind::Trait || !target_known {
                    continue;
                }
                self.check_capability_impl(module_index, implementation, trait_ref, &trait_key);
                let target_name = implementation.target.written();
                let group = groups
                    .entry((trait_key.clone(), target_name.clone(), trait_ref.written()))
                    .or_insert_with(|| ImplGroup {
                        trait_key,
                        target_name: target_name.clone(),
                        blocks: Vec::new(),
                    });
                let block = (module_index, implementation.clone());
                // The schema block declares the impl; it goes first.
                if module.kind == crate::project::ModuleKind::Schema {
                    let first = group.blocks.first().filter(|(index, _)| {
                        self.project.modules[*index].kind == crate::project::ModuleKind::Schema
                    });
                    if let Some((first_module, first)) = first {
                        let first_range = self.project.modules[*first_module]
                            .source
                            .range(first.trait_ref.as_ref().map_or(first.span, |t| t.span));
                        self.output.diagnostics.push(repeated_impl(
                            &trait_ref.written(),
                            &target_name,
                            module.source.range(trait_ref.span),
                            first_range,
                        ));
                        continue;
                    }
                    group.blocks.insert(0, block);
                } else {
                    group.blocks.push(block);
                }
            }
        }
        // In source order, so the later of two equal impls is the one reported.
        let mut groups: Vec<ImplGroup> = groups.into_values().collect();
        groups.sort_by_key(|group| (group.blocks[0].0, group.blocks[0].1.span.start));
        let mut declared: BTreeMap<ImplKey, SourceRange> = BTreeMap::new();
        let mut records = Vec::new();
        for group in groups {
            let Some((key, written, range, parameters)) = self.check_implementation(group) else {
                continue;
            };
            records.push(generic_impls::ImplRecord {
                trait_key: key.0.clone(),
                arguments: key.1.clone(),
                target: key.2.clone(),
                parameters: parameters.clone(),
                written: written.clone(),
                range: range.clone(),
            });
            if !parameters.is_empty() {
                continue;
            }
            if let Some(first) = declared.get(&key) {
                // `Pair<i32>` and `Pair<i32, i32>` name one impl.
                self.output.diagnostics.push(repeated_impl(
                    &written,
                    &display_type(&key.2),
                    range,
                    first.clone(),
                ));
            } else {
                declared.insert(key, range);
            }
        }
        self.check_overlapping_impls(&records);
        self.check_copy_impls();
        self.check_impl_bounds();
    }

    /// T0037 for a trait argument or an associated type binding that
    /// misses its declaration's bounds (`type Item: Copy;`).
    fn check_impl_bounds(&mut self) {
        for check in std::mem::take(&mut self.deferred.impl_bound_checks) {
            let Some(info) = self.project.type_parameters.get(&check.declaration) else {
                continue;
            };
            let mut missed: Vec<String> = info
                .bounds
                .iter()
                .filter(|bound| BUILTIN_BOUNDS.contains(&bound.as_str()))
                .cloned()
                .collect();
            missed.retain(|bound| !self.satisfies_builtin_bound(&check.ty, bound));
            let trait_bounds = self
                .declarations
                .parameter_bounds
                .get(&check.declaration)
                .cloned()
                .unwrap_or_default();
            for bound in trait_bounds {
                let bound = bounds::substitute_bound(&bound, &check.map);
                if !self.satisfies_trait_bound(&check.ty, &bound) {
                    missed.push(self.bound_text(&bound));
                }
            }
            for bound in missed {
                self.error(
                    "T0037",
                    format!(
                        "`{}` does not satisfy the bound `{}: {bound}` of trait `{}`",
                        display_type(&self.resolve_type(&check.ty)),
                        check.name,
                        check.trait_name
                    ),
                    check.range.clone(),
                );
            }
        }
    }

    /// Checks one impl and records it. Returns its trait, arguments and
    /// target, the trait as written and where, and its type parameters,
    /// for the uniqueness and overlap checks.
    fn check_implementation(
        &mut self,
        group: ImplGroup,
    ) -> Option<(ImplKey, String, SourceRange, Vec<NodeKey>)> {
        let (trait_module, trait_decl) = self
            .declarations
            .trait_definitions
            .get(&group.trait_key)
            .cloned()?;
        let (primary_module, primary) = group.blocks[0].clone();
        let module = &self.project.modules[primary_module];
        let trait_ref = primary.trait_ref.clone()?;
        // An impl the orphan rule rejects (R0021) is one error: its missing
        // methods aren't reported as well (01 §05.04.03).
        let orphan = {
            let range = module.source.range(trait_ref.span);
            self.project
                .diagnostics
                .iter()
                .any(|seen| seen.code == "R0021" && seen.primary == range)
        };
        let written: Vec<Type> = trait_ref
            .arguments
            .iter()
            .map(|argument| self.type_from_expression(module, argument))
            .collect();
        let target = self.impl_target_type(module, &primary.target);
        let parameters: Vec<NodeKey> = primary
            .type_parameters
            .iter()
            .map(|parameter| module.key(parameter.id))
            .collect();
        let this_type = (
            self.project.modules[trait_module].key(trait_decl.id),
            target.clone(),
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
                    trait_ref.arguments.len(),
                ),
                module.source.range(trait_ref.span),
            );
            return None;
        };
        let declaring = &self.project.modules[trait_module];
        let impl_name = format!("`{}` for `{}`", trait_ref.written(), group.target_name);

        // `Self`, the trait's parameters and its associated types.
        let mut map: HashMap<NodeKey, Type> = HashMap::new();
        map.insert(declaring.key(trait_decl.id), target.clone());
        for (parameter, argument) in trait_decl.type_parameters.iter().zip(&arguments) {
            map.insert(declaring.key(parameter.id), argument.clone());
        }
        let mut bound_checks: Vec<(NodeKey, String, Type)> = trait_decl
            .type_parameters
            .iter()
            .zip(&arguments)
            .map(|(parameter, argument)| {
                (
                    declaring.key(parameter.id),
                    parameter.name.clone(),
                    argument.clone(),
                )
            })
            .collect();
        let mut associated_types: Vec<(String, Type)> = Vec::new();
        for binding in &primary.associated_types {
            match trait_decl
                .associated_types
                .iter()
                .find(|associated| associated.name == binding.name)
            {
                Some(associated) => {
                    let ty = self.declared_type(primary_module, &binding.ty);
                    map.insert(declaring.key(associated.id), ty.clone());
                    bound_checks.push((
                        declaring.key(associated.id),
                        associated.name.clone(),
                        ty.clone(),
                    ));
                    associated_types.push((binding.name.clone(), ty));
                }
                None => self.error(
                    "T0041",
                    format!(
                        "trait `{}` declares no associated type `{}`",
                        trait_decl.name, binding.name
                    ),
                    module.source.range(binding.span),
                ),
            }
        }
        for associated in &trait_decl.associated_types {
            if !primary
                .associated_types
                .iter()
                .any(|binding| binding.name == associated.name)
            {
                // Methods that mention it are not compared again.
                map.insert(declaring.key(associated.id), Type::Error);
                self.error(
                    "T0040",
                    format!(
                        "impl {impl_name} does not bind associated type `{}`; add `type {} = …;`",
                        associated.name, associated.name
                    ),
                    module.source.range(primary.target.span),
                );
            }
        }

        // Each method, from any block of the impl, with the block's own
        // type parameters in place of the schema block's.
        let mut methods: BTreeMap<String, (usize, Function, HashMap<NodeKey, Type>)> =
            BTreeMap::new();
        for (module_index, block) in &group.blocks {
            let block_module = &self.project.modules[*module_index];
            let renamed: HashMap<NodeKey, Type> = parameters
                .iter()
                .zip(&block.type_parameters)
                .map(|(primary, own)| (*primary, self.parameter_type(block_module.key(own.id))))
                .collect();
            for method in &block.methods {
                methods.entry(method.name.clone()).or_insert((
                    *module_index,
                    method.clone(),
                    renamed.clone(),
                ));
            }
        }
        for (name, (module_index, method, _)) in &methods {
            if !trait_decl
                .methods
                .iter()
                .any(|expected| &expected.name == name)
            {
                let module = &self.project.modules[*module_index];
                self.error(
                    "T0041",
                    format!(
                        "trait `{}` declares no method `{name}`; move it to an `impl {}` block",
                        trait_decl.name, group.target_name
                    ),
                    module.source.range(method.span),
                );
            }
        }
        self.restated_signatures(&group, trait_module, &trait_decl, &parameters, &map);
        for expected in &trait_decl.methods {
            match methods.get(&expected.name) {
                Some((module_index, method, renamed)) => {
                    let adopted = self.compare_with_trait(
                        trait_module,
                        expected,
                        *module_index,
                        method,
                        &map,
                        renamed,
                    );
                    if let Some(ty) = adopted {
                        self.adopt_method_type(&group, &expected.name, ty);
                    }
                }
                // The impl inherits the trait's default.
                None if expected.body.is_some() || orphan => {}
                None => {
                    let mut diagnostic = Diagnostic::error(
                        "T0040",
                        format!(
                            "impl {impl_name} does not implement method `{}`",
                            expected.name
                        ),
                        module.source.range(primary.target.span),
                    );
                    diagnostic.related.push(RelatedLocation {
                        message: "the trait declares it here".to_owned(),
                        range: declaring.source.range(expected.span),
                    });
                    diagnostic.repairs.extend(self.missing_method_repair(
                        &group,
                        &trait_ref.written(),
                        expected,
                    ));
                    self.output.diagnostics.push(diagnostic);
                }
            }
        }

        for (declaration, name, ty) in bound_checks {
            self.deferred.impl_bound_checks.push(ImplBoundCheck {
                declaration,
                name,
                ty,
                trait_name: trait_decl.name.clone(),
                map: map.clone(),
                range: module.source.range(trait_ref.span),
            });
        }
        associated_types.sort();
        if group.trait_key == operators::prelude_trait("Copy") {
            self.deferred.copy_impls.push((
                target.clone(),
                parameters.clone(),
                module.source.range(trait_ref.span),
            ));
        }
        let arguments: Vec<Type> = arguments.iter().map(|ty| self.resolve_type(ty)).collect();
        self.declarations.implementations.insert(Implementation {
            trait_key: group.trait_key.clone(),
            arguments: arguments.clone(),
            target: target.clone(),
            associated: associated_types
                .into_iter()
                .map(|(name, ty)| (name, self.resolve_type(&ty)))
                .collect(),
            parameters: parameters.clone(),
        });
        Some((
            (group.trait_key, arguments, target),
            trait_ref.written(),
            module.source.range(trait_ref.span),
            parameters,
        ))
    }

    /// Gives every block's `name` method the type `ty`.
    fn adopt_method_type(&mut self, group: &ImplGroup, name: &str, ty: Type) {
        for (module_index, block) in &group.blocks {
            let module = &self.project.modules[*module_index];
            for method in block.methods.iter().filter(|method| method.name == name) {
                let node = module.key(method.id);
                self.declarations.method_node_types.insert(node, ty.clone());
                let Some(methods) = self.declarations.impl_methods.get_mut(name) else {
                    continue;
                };
                for entry in methods.iter_mut().filter(|entry| entry.node == node) {
                    let old = std::mem::replace(&mut entry.ty, ty.clone());
                    // The type a call by name finds, when it is this one's.
                    if let Type::Named(owner, _) = &entry.self_type {
                        let key = owner.member(name, SymbolKind::Method);
                        if let Some(global) = self.declarations.global_types.get_mut(&key) {
                            if *global == old {
                                *global = ty.clone();
                            }
                        }
                    }
                }
            }
        }
    }

    /// T0042 when `method` does not take its receiver the trait's way or its
    /// type differs from the trait's signature under `map`. Gives the
    /// method's type when it takes the trait's reads of `Copy` types.
    fn compare_with_trait(
        &mut self,
        trait_module: usize,
        expected: &Function,
        module_index: usize,
        method: &Function,
        map: &HashMap<NodeKey, Type>,
        renamed: &HashMap<NodeKey, Type>,
    ) -> Option<Type> {
        let mut adopted = None;
        let declaring = &self.project.modules[trait_module];
        let module = &self.project.modules[module_index];
        let expected_receiver = expected.declared_receiver();
        let receiver = method.declared_receiver();
        // A generic trait method's parameters are the impl method's, in order.
        let mut map = map.clone();
        for (declared, own) in expected.type_parameters.iter().zip(&method.type_parameters) {
            map.insert(
                declaring.key(declared.id),
                self.parameter_type(module.key(own.id)),
            );
        }
        let reason = if expected.type_parameters.len() != method.type_parameters.len() {
            Some(format!(
                "it takes {} type parameters, but the trait's takes {}",
                method.type_parameters.len(),
                expected.type_parameters.len()
            ))
        } else if expected_receiver != receiver {
            Some(format!(
                "it takes {}, but the trait's takes {}",
                describe_receiver(receiver),
                describe_receiver(expected_receiver)
            ))
        } else {
            let declared = self.trait_method_type(trait_module, expected);
            let wanted = substitute(&substitute(&declared, &map), renamed);
            let wanted = self.resolve_type(&wanted);
            let actual = self
                .declarations
                .method_node_types
                .get(&module.key(method.id))
                .map(|ty| self.resolve_type(ty))
                .unwrap_or(Type::Error);
            let actual = match self.copy_reads_of_the_trait(&wanted, &actual, method) {
                Some(ty) => {
                    adopted = Some(ty.clone());
                    ty
                }
                None => actual,
            };
            if compatible(&wanted, &actual) {
                // Types the impl leaves out take the trait's.
                self.unify(
                    wanted,
                    actual,
                    module.source.range(method.span),
                    "trait method",
                );
                None
            } else {
                Some(format!(
                    "it has type `{}`, but the trait's signature is `{}`",
                    display_type(&actual),
                    display_type(&wanted)
                ))
            }
        };
        if let Some(reason) = reason {
            let mut diagnostic = Diagnostic::error(
                "T0042",
                format!(
                    "method `{}` does not match its trait: {reason}",
                    method.name
                ),
                module.source.range(method.span),
            );
            diagnostic.related.push(RelatedLocation {
                message: "the trait declares it here".to_owned(),
                range: declaring.source.range(expected.span),
            });
            self.output.diagnostics.push(diagnostic);
        }
        adopted
    }

    /// W0007 at each signature a `.srd` section writes that T0042 accepts:
    /// once `Self`, the trait's arguments and the section's associated
    /// types are in place, it says what the trait's does; and W0009 at each
    /// type or mode the `.sr` section's body writes for such a method
    /// (01 §05.04.06).
    fn restated_signatures(
        &mut self,
        group: &ImplGroup,
        trait_module: usize,
        trait_decl: &TraitDeclaration,
        parameters: &[NodeKey],
        map: &HashMap<NodeKey, Type>,
    ) {
        for (module_index, block) in &group.blocks {
            let module = &self.project.modules[*module_index];
            if module.kind != crate::project::ModuleKind::Code || !block.section {
                continue;
            }
            let renamed: HashMap<NodeKey, Type> = parameters
                .iter()
                .zip(&block.type_parameters)
                .map(|(primary, own)| (*primary, self.parameter_type(module.key(own.id))))
                .collect();
            for method in &block.methods {
                let Some(site) = method.signature.as_ref() else {
                    continue;
                };
                let Some(expected) = trait_decl
                    .methods
                    .iter()
                    .find(|expected| expected.name == method.name)
                else {
                    continue;
                };
                if !self.says_what_the_trait_does(
                    trait_module,
                    expected,
                    *module_index,
                    method,
                    map,
                    &renamed,
                ) {
                    continue;
                }
                let written = block
                    .trait_ref
                    .as_ref()
                    .map_or_else(String::new, |trait_ref| trait_ref.written());
                let module = &self.project.modules[*module_index];
                let body_types = restated_types(module, method, &written);
                self.output.diagnostics.extend(body_types);
                // A body whose `.srd` section writes its signature.
                if site.derived {
                    continue;
                }
                let Some(schema) = self
                    .project
                    .modules
                    .iter()
                    .find(|schema| schema.source_path == site.path)
                else {
                    continue;
                };
                let diagnostic = restated_signature(schema, &method.name, site, &written);
                self.output.diagnostics.push(diagnostic);
            }
        }
    }

    /// Whether `method` has the type the trait's `expected` gives it, as
    /// T0042 compares them, with no type parameters of its own.
    fn says_what_the_trait_does(
        &mut self,
        trait_module: usize,
        expected: &Function,
        module_index: usize,
        method: &Function,
        map: &HashMap<NodeKey, Type>,
        renamed: &HashMap<NodeKey, Type>,
    ) -> bool {
        if !expected.type_parameters.is_empty()
            || !method.type_parameters.is_empty()
            || expected.declared_receiver() != method.declared_receiver()
        {
            return false;
        }
        let declared = self.trait_method_type(trait_module, expected);
        let wanted = self.resolve_type(&substitute(&substitute(&declared, map), renamed));
        let module = &self.project.modules[module_index];
        let Some(actual) = self
            .declarations
            .method_node_types
            .get(&module.key(method.id))
            .map(|ty| self.resolve_type(ty))
        else {
            return false;
        };
        let actual = self
            .copy_reads_of_the_trait(&wanted, &actual, method)
            .unwrap_or(actual);
        !super::broken::contains_error(&wanted)
            && !super::broken::contains_error(&actual)
            && compatible(&wanted, &actual)
    }

    /// The impl method's type `actual` with each parameter written by value
    /// with no mode, where the trait reads a `Copy` type, taken as the
    /// trait's read: one trait method has one way to be called, through a
    /// bound, a `dyn` value or a method value (02 §06.01.06 "Modes").
    /// `None` when there is none.
    fn copy_reads_of_the_trait(
        &self,
        wanted: &Type,
        actual: &Type,
        method: &Function,
    ) -> Option<Type> {
        let (Type::Function(wanted, _), Type::Function(given, result)) = (wanted, actual) else {
            return None;
        };
        let written = method
            .parameters
            .iter()
            .skip(usize::from(method.declared_receiver().is_some()));
        let mut changed = false;
        let parameters = given
            .iter()
            .zip(written.map(Some).chain(std::iter::repeat(None)))
            .enumerate()
            .map(|(index, (given, written))| {
                let bare = written.is_some_and(|parameter| {
                    parameter.mode == ParameterMode::Read
                        && parameter
                            .ty
                            .as_ref()
                            .is_some_and(|ty| ty.references.is_empty())
                });
                match wanted.get(index) {
                    Some(
                        read @ Type::Reference {
                            mutable: false,
                            target,
                        },
                    ) if bare
                        && **target == *given
                        && closures::is_copy_type(given, &self.declarations.copy_types) =>
                    {
                        changed = true;
                        read.clone()
                    }
                    _ => given.clone(),
                }
            })
            .collect();
        changed.then(|| Type::Function(parameters, result.clone()))
    }
}

fn describe_receiver(receiver: Option<ReceiverMode>) -> &'static str {
    match receiver {
        None => "no `this`",
        Some(ReceiverMode::Shared) => "`this`",
        Some(ReceiverMode::Mutable) => "`mut this`",
        Some(ReceiverMode::Consume) => "`move this`",
    }
}

/// Whether two types are equal where both are known: an inference variable
/// matches anything.
pub(super) fn compatible(left: &Type, right: &Type) -> bool {
    let all = |left: &[Type], right: &[Type]| {
        left.len() == right.len() && left.iter().zip(right).all(|(l, r)| compatible(l, r))
    };
    match (left, right) {
        (Type::Variable(_), _) | (_, Type::Variable(_)) => true,
        (Type::Error, _) | (_, Type::Error) => true,
        (Type::Named(left_key, left_args), Type::Named(right_key, right_args)) => {
            left_key == right_key && all(left_args, right_args)
        }
        (
            Type::Reference {
                mutable: left_mutable,
                target: left_target,
            },
            Type::Reference {
                mutable: right_mutable,
                target: right_target,
            },
        ) => left_mutable == right_mutable && compatible(left_target, right_target),
        (Type::Function(left_params, left_result), Type::Function(right_params, right_result)) => {
            all(left_params, right_params) && compatible(left_result, right_result)
        }
        (Type::Tuple(left), Type::Tuple(right)) => all(left, right),
        _ => left == right,
    }
}

/// T0047: a second impl of one trait, at the same arguments, for one type.
fn repeated_impl(
    trait_written: &str,
    target: &str,
    range: SourceRange,
    first: SourceRange,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::error(
        "T0047",
        format!(
            "`{target}` already implements `{trait_written}`; a type has one impl of a trait at each set of arguments"
        ),
        range,
    );
    diagnostic.related.push(RelatedLocation {
        message: "the first impl is here".to_owned(),
        range: first,
    });
    diagnostic
}

/// W0007 at a section signature that repeats the trait's, with a repair
/// that removes it with its attributes, or, for its section's one member,
/// rewrites the section as `when Trait;` (01 §05.04.06).
fn restated_signature(
    schema: &crate::resolver::ResolvedModule,
    name: &str,
    site: &crate::ast::SignatureSite,
    trait_written: &str,
) -> Diagnostic {
    let range = schema.source.range(site.span);
    let mut diagnostic = Diagnostic::error(
        "W0007",
        format!("`{name}` is the signature `{trait_written}` gives; leave it out"),
        range.clone(),
    );
    diagnostic.severity = crate::diagnostic::Severity::Warning;
    let (label, edit) = match &site.alone_in {
        Some((section, written)) => (
            format!("write the section as `when {written};`"),
            crate::diagnostic::TextEdit {
                range: schema.source.range(*section),
                replacement: format!("when {written};"),
            },
        ),
        None => (
            "remove the signature".to_owned(),
            crate::diagnostic::TextEdit {
                range,
                replacement: String::new(),
            },
        ),
    };
    diagnostic.repairs.push(crate::diagnostic::Repair {
        label,
        certainty: crate::diagnostic::RepairCertainty::Proven,
        edits: vec![edit],
    });
    diagnostic
}

/// W0009 at each parameter of a section's body that writes its type or
/// mode, and at its written result type, with a repair that removes them
/// (01 §05.04.06). A `move mut` parameter is kept as written: its mode
/// says the body may change it.
fn restated_types(
    module: &crate::resolver::ResolvedModule,
    method: &Function,
    trait_written: &str,
) -> Vec<Diagnostic> {
    let source = &module.source;
    let text = source.text();
    let mut found = Vec::new();
    let mut push = |message: String, range: Span, edit: Span, replacement: &str| {
        let mut diagnostic = Diagnostic::error("W0009", message, source.range(range));
        diagnostic.severity = crate::diagnostic::Severity::Warning;
        diagnostic.repairs.push(crate::diagnostic::Repair {
            label: "leave it out".to_owned(),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit {
                range: source.range(edit),
                replacement: replacement.to_owned(),
            }],
        });
        found.push(diagnostic);
    };
    for parameter in &method.parameters {
        let written = source.slice(parameter.span).unwrap_or_default();
        if parameter.mutable || written.trim() == parameter.name {
            continue;
        }
        push(
            format!(
                "`{written}`: `{trait_written}` gives `{name}` its type and mode; write `{name}`",
                name = parameter.name
            ),
            parameter.span,
            parameter.span,
            &parameter.name,
        );
    }
    // A result the body leaves out is a copy anchored at the method's start.
    if let Some(result) = method
        .result
        .as_ref()
        .filter(|result| result.span.start < result.span.end)
    {
        let close = text[..result.span.start as usize]
            .rfind(')')
            .map_or(result.span.start, |at| at as u32 + 1);
        push(
            format!(
                "`{}`'s result type is the one `{trait_written}` gives; leave it out",
                method.name
            ),
            result.span,
            Span {
                start: close,
                end: result.span.end,
            },
            "",
        );
    }
    found
}

impl TypeChecker<'_> {
    /// The repair of T0040 for a method the impl lacks: a stub in the
    /// `.sr` beside the `.srd` that holds the impl, with the trait's
    /// parameter names and a body that panics. It goes in the `when`
    /// section, which it adds with the `impl` block when the `.sr` has
    /// neither (01 §05.04.06). No `.sr` file, no repair.
    fn missing_method_repair(
        &self,
        group: &ImplGroup,
        trait_written: &str,
        expected: &Function,
    ) -> Option<crate::diagnostic::Repair> {
        use crate::project::ModuleKind;
        let modules = &self.project.modules;
        let (schema_index, schema_block) = group
            .blocks
            .iter()
            .find(|(index, _)| modules[*index].kind == ModuleKind::Schema)?;
        let schema = &modules[*schema_index];
        let (code_index, code) = modules.iter().enumerate().find(|(_, module)| {
            module.kind == ModuleKind::Code && module.module_path == schema.module_path
        })?;
        let text = code.source.text();
        let type_name = group
            .target_name
            .split('<')
            .next()
            .unwrap_or_default()
            .trim();
        let parameters: Vec<&str> = expected
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect();
        let stub = format!(
            "let {name}({}) {{\n  panic(\"not implemented: {type_name}.{name}\");\n}}",
            parameters.join(", "),
            name = expected.name,
        );
        let section = format!("when {trait_written} {{\n{}\n}}", indented(&stub, "  "));
        let written_target = |span: Span| -> String {
            code.source
                .slice(span)
                .unwrap_or_default()
                .split_whitespace()
                .collect()
        };
        let (at, replacement) = if let Some((_, block)) = group
            .blocks
            .iter()
            .find(|(index, block)| *index == code_index && block.section)
        {
            if text[..block.span.end as usize].ends_with(';') {
                // `when Trait;` becomes a section with a body.
                let indent = line_indent(text, block.span.start as usize);
                let end = block.span.end as usize;
                (
                    end - 1..end,
                    format!(
                        " {{\n{}\n{indent}}}",
                        indented(&stub, &format!("{indent}  "))
                    ),
                )
            } else {
                insert_before_close(text, block.span, &stub)?
            }
        } else if let Some(block) =
            code.ast
                .declarations
                .iter()
                .find_map(|declaration| match &declaration.kind {
                    crate::ast::DeclarationKind::Impl(block)
                        if !block.section
                            && block.trait_ref.is_none()
                            && written_target(block.target.span)
                                == group.target_name.split_whitespace().collect::<String>() =>
                    {
                        Some(block)
                    }
                    _ => None,
                })
        {
            insert_before_close(text, block.span, &section)?
        } else {
            let slice = |span: Span| schema.source.slice(span).unwrap_or_default();
            let parameters = match (
                schema_block.type_parameters.first(),
                schema_block.type_parameters.last(),
            ) {
                (Some(first), Some(last)) => format!(
                    "<{}>",
                    slice(Span {
                        start: first.span.start,
                        end: last.span.end,
                    })
                ),
                _ => String::new(),
            };
            let before = match text {
                "" => "",
                _ if text.ends_with('\n') => "\n",
                _ => "\n\n",
            };
            (
                text.len()..text.len(),
                format!(
                    "{before}impl{parameters} {} = {{\n{}\n}}\n",
                    slice(schema_block.target.span),
                    indented(&section, "  ")
                ),
            )
        };
        Some(crate::diagnostic::Repair {
            label: format!("add a stub for `{}`", expected.name),
            certainty: crate::diagnostic::RepairCertainty::Proven,
            edits: vec![crate::diagnostic::TextEdit {
                range: code.source.range(Span {
                    start: at.start as u32,
                    end: at.end as u32,
                }),
                replacement,
            }],
        })
    }
}

/// `member` placed as the last member of the braced block at `span`, one
/// level deeper than the line the block starts on: the byte range the
/// edit replaces and its text.
fn insert_before_close(
    text: &str,
    span: Span,
    member: &str,
) -> Option<(std::ops::Range<usize>, String)> {
    let start = span.start as usize;
    let close = start + text[start..span.end as usize].rfind('}')?;
    let indent = line_indent(text, start);
    let inner = format!("{indent}  ");
    let line_start = text[..close].rfind('\n').map_or(0, |at| at + 1);
    if text[line_start..close].trim().is_empty() {
        // The `}` is on its own line: the member goes on the lines above
        // it, after a blank line when another member comes before it.
        let after_open = text[..line_start].trim_end().ends_with('{');
        let gap = if after_open { "" } else { "\n" };
        Some((
            line_start..line_start,
            format!("{gap}{}\n", indented(member, &inner)),
        ))
    } else {
        let open = start + text[start..close].rfind('{')?;
        let inside = text[open + 1..close].trim();
        let kept = if inside.is_empty() {
            String::new()
        } else {
            format!("{}\n\n", indented(inside, &inner))
        };
        Some((
            open + 1..close,
            format!("\n{kept}{}\n{indent}", indented(member, &inner)),
        ))
    }
}

/// The white space that starts the line holding byte `at`.
fn line_indent(text: &str, at: usize) -> &str {
    let line_start = text[..at].rfind('\n').map_or(0, |found| found + 1);
    let line = &text[line_start..];
    &line[..line.len() - line.trim_start().len()]
}

/// Each non-empty line of `text` with `indent` in front.
fn indented(text: &str, indent: &str) -> String {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{indent}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
