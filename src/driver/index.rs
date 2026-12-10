//! The index of a checked program the backends share: where each function,
//! global and method is, and the type of every expression. The interpreter
//! and lowering both run from it, so a new kind of declaration is
//! registered once.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::CheckedProject;
use crate::ast::{
    Binding, DeclarationKind, ExternData, ExternDirection, ExternFunction, ExternItem, Function,
    ImplDeclaration, TypeDeclaration, TypeParameter,
};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedModule, SymbolKey, SymbolKind};
use crate::typecheck::Type;

/// A method with a body: where the body is, and its `.srd` signature when
/// it has one.
#[derive(Clone, Copy)]
pub(crate) struct Method<'a> {
    pub(crate) module: ModuleId,
    pub(crate) body: &'a Function,
    pub(crate) signature: Option<&'a Function>,
    /// Its impl's type parameters and target type expression (the
    /// checker's `impl_patterns` key), which bind them from the type the
    /// method is called on.
    pub(crate) impl_parameters: &'a [TypeParameter],
    pub(crate) target: NodeKey,
}

/// A method's owner (its type, or its trait for a blanket impl) and name.
pub(crate) type MethodKey = (SymbolKey, String);

pub(crate) struct ProgramIndex<'a> {
    pub(crate) references: &'a BTreeMap<NodeKey, ReferenceTarget>,
    /// The type of each expression, and of each local without one.
    pub(crate) types: HashMap<NodeKey, &'a Type>,
    pub(crate) functions: BTreeMap<SymbolKey, (ModuleId, &'a Function)>,
    pub(crate) globals: BTreeMap<SymbolKey, (ModuleId, &'a Binding)>,
    pub(crate) type_declarations: BTreeMap<SymbolKey, &'a TypeDeclaration>,
    /// Each imported C function and value (04 §12.05), by its symbol.
    pub(crate) foreign: BTreeMap<SymbolKey, (ModuleId, &'a ExternFunction)>,
    pub(crate) foreign_data: BTreeMap<SymbolKey, (ModuleId, &'a ExternData)>,
    /// The C name of each function and value an `extern` block exports.
    pub(crate) exports: BTreeMap<SymbolKey, String>,
    /// Each method with a body. An inherited default is here under the
    /// impl's key, with the trait's body.
    pub(crate) methods: BTreeMap<MethodKey, Method<'a>>,
    /// Every impl's method of a type and name, where more than one impl
    /// has it (`impl<T> Show for Tagged<T, i32>` and `… Tagged<T, bool>`):
    /// a call takes the one whose target its receiver's type matches.
    pub(crate) overloads: BTreeMap<MethodKey, Vec<Method<'a>>>,
    /// The trait of the blanket impl (`impl<T: Show> Describe for T`)
    /// that has each method name; its methods are keyed by the trait, as
    /// the checker names them.
    pub(crate) blankets: BTreeMap<String, SymbolKey>,
    /// Each method's `.srd` signature.
    pub(crate) signatures: BTreeMap<MethodKey, &'a Function>,
    /// The roots of the chains the effects pass fused (03 §09.04): consumer
    /// stages and `for` loop iterables.
    pub(crate) fused: HashSet<NodeKey>,
}

impl<'a> ProgramIndex<'a> {
    pub(crate) fn new(checked: &'a CheckedProject) -> Self {
        let resolved = &checked.resolved;
        let typed = &checked.analysis.types;
        let mut types: HashMap<NodeKey, &Type> = typed
            .expressions
            .iter()
            .map(|expression| (expression.node, &expression.ty))
            .collect();
        for (node, ty) in &typed.local_types {
            types.entry(*node).or_insert(ty);
        }
        let mut index = ProgramIndex {
            references: &resolved.reference_index,
            types,
            functions: BTreeMap::new(),
            globals: BTreeMap::new(),
            type_declarations: BTreeMap::new(),
            foreign: BTreeMap::new(),
            foreign_data: BTreeMap::new(),
            exports: BTreeMap::new(),
            methods: BTreeMap::new(),
            overloads: BTreeMap::new(),
            blankets: BTreeMap::new(),
            signatures: BTreeMap::new(),
            fused: checked
                .analysis
                .pipelines
                .iter()
                .filter(|pipeline| pipeline.fused)
                .map(|pipeline| pipeline.root)
                .collect(),
        };
        for module in &resolved.modules {
            index.declarations(module);
        }
        for (entry, method) in &mut index.methods {
            method.signature = index.signatures.get(entry).copied();
        }
        for (entry, methods) in &mut index.overloads {
            for method in methods {
                method.signature = index.signatures.get(entry).copied();
            }
        }
        // The defaults impls inherit: the trait's body under the impl's
        // key, with the trait's signature.
        for inherited in resolved.inherited_methods() {
            let Some(owner) = index.owner(inherited.module, inherited.implementation, true) else {
                continue;
            };
            if index.blankets_of(inherited.module, inherited.implementation) {
                index
                    .blankets
                    .insert(inherited.method.name.clone(), owner.clone());
            }
            let found = Method {
                module: inherited.trait_module.id,
                body: inherited.method,
                signature: Some(inherited.method),
                impl_parameters: &inherited.implementation.type_parameters,
                target: inherited.module.key(inherited.implementation.target.id),
            };
            let entry = (owner, inherited.method.name.clone());
            index
                .overloads
                .entry(entry.clone())
                .or_default()
                .push(found);
            index
                .signatures
                .entry(entry.clone())
                .or_insert(inherited.method);
            index.methods.entry(entry).or_insert(found);
        }
        index.overloads.retain(|_, methods| methods.len() > 1);
        index
    }

    fn declarations(&mut self, module: &'a ResolvedModule) {
        let key = |name: &str, kind| SymbolKey {
            module: module.module_path.clone(),
            name: name.to_owned(),
            kind,
        };
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) if function.body.is_some() => {
                    self.functions.insert(
                        key(&function.name, SymbolKind::Function),
                        (module.id, function),
                    );
                }
                DeclarationKind::Binding(binding) => {
                    self.globals
                        .insert(key(&binding.name, SymbolKind::Value), (module.id, binding));
                }
                DeclarationKind::Type(declaration) => {
                    self.type_declarations
                        .insert(key(&declaration.name, SymbolKind::Type), declaration);
                }
                DeclarationKind::Extern(block) => {
                    for item in &block.items {
                        match item {
                            ExternItem::Function(function) => {
                                let at = key(&function.name, SymbolKind::Function);
                                if function.direction == ExternDirection::Import {
                                    self.foreign.insert(at, (module.id, function));
                                } else {
                                    let name =
                                        function.link_name.as_ref().unwrap_or(&function.name);
                                    self.exports.insert(at, name.clone());
                                }
                            }
                            ExternItem::Data(data) => {
                                let at = key(&data.name, SymbolKind::Value);
                                if data.direction == ExternDirection::Import {
                                    self.foreign_data.insert(at, (module.id, data));
                                } else {
                                    let name = data.link_name.as_ref().unwrap_or(&data.name);
                                    self.exports.insert(at, name.clone());
                                }
                            }
                        }
                    }
                }
                DeclarationKind::Impl(implementation) => {
                    self.implementation(module, implementation)
                }
                _ => {}
            }
        }
    }

    fn implementation(&mut self, module: &'a ResolvedModule, implementation: &'a ImplDeclaration) {
        let Some(owner) = self.owner(module, implementation, false) else {
            return;
        };
        let blanket = self.blankets_of(module, implementation);
        let target = module.key(implementation.target.id);
        for method in &implementation.methods {
            if blanket {
                self.blankets.insert(method.name.clone(), owner.clone());
            }
            let entry = (owner.clone(), method.name.clone());
            if method.body.is_some() {
                let found = Method {
                    module: module.id,
                    body: method,
                    signature: None,
                    impl_parameters: &implementation.type_parameters,
                    target,
                };
                self.overloads.entry(entry.clone()).or_default().push(found);
                self.methods.entry(entry).or_insert(found);
            } else {
                self.signatures.entry(entry).or_insert(method);
            }
        }
    }

    /// Whether the impl's target is a type parameter: a blanket impl, or
    /// an impl whose target is some other local name.
    fn blankets_of(&self, module: &ResolvedModule, implementation: &ImplDeclaration) -> bool {
        matches!(
            self.references.get(&module.key(implementation.target.id)),
            Some(ReferenceTarget::Local { .. })
        )
    }

    /// The key an impl's methods are under: its target type, or its trait
    /// for a blanket impl. `any_local` takes any local target as a blanket
    /// impl's; otherwise the target must be one of the impl's own type
    /// parameters.
    fn owner(
        &self,
        module: &ResolvedModule,
        implementation: &ImplDeclaration,
        any_local: bool,
    ) -> Option<SymbolKey> {
        match self.references.get(&module.key(implementation.target.id)) {
            Some(ReferenceTarget::Global(target)) => Some(target.clone()),
            Some(ReferenceTarget::Local { node, .. })
                if any_local
                    || implementation
                        .type_parameters
                        .iter()
                        .any(|parameter| module.key(parameter.id) == *node) =>
            {
                let trait_ref = implementation.trait_ref.as_ref()?;
                Some(SymbolKey {
                    module: module.module_path.clone(),
                    name: trait_ref.path.join("."),
                    kind: SymbolKind::Type,
                })
            }
            _ => None,
        }
    }
}
