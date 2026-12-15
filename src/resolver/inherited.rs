//! The methods impls inherit from their traits' default bodies (01 §05.04).
//! Every later stage asks this one place, so they agree on which
//! methods an impl has.

use super::{ReferenceTarget, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind};
use crate::ast::{DeclarationKind, Function, ImplDeclaration, TraitDeclaration};
use crate::project::ModuleKind;
use std::collections::BTreeMap;

/// The methods an impl's blocks write, keyed by module, target and trait
/// as written.
type WrittenMethods<'a> = BTreeMap<(&'a Vec<String>, String, Option<String>), Vec<&'a str>>;

/// A method an impl leaves out and inherits from its trait's default.
#[derive(Clone, Copy)]
pub struct InheritedMethod<'a> {
    /// The impl's schema module and block: the impl's declaration.
    pub module: &'a ResolvedModule,
    pub implementation: &'a ImplDeclaration,
    /// The trait, the module that declares it, and the default method.
    pub trait_key: &'a SymbolKey,
    pub trait_module: &'a ResolvedModule,
    pub trait_decl: &'a TraitDeclaration,
    pub method: &'a Function,
}

impl InheritedMethod<'_> {
    /// The inherited method's key, as the impl's own methods are keyed:
    /// the target type's (a builtin's by its written name), then the name.
    pub fn key(&self, project: &ResolvedProject) -> SymbolKey {
        let target = &self.implementation.target;
        let (module, name) = match project.reference_index.get(&self.module.key(target.id)) {
            Some(ReferenceTarget::Global(target)) => (target.module.clone(), target.name.clone()),
            _ => (self.module.module_path.clone(), target.written()),
        };
        SymbolKey {
            module,
            name: SymbolKey::member_name(&name, &self.method.name),
            kind: SymbolKind::Method,
        }
    }
}

impl ResolvedProject {
    /// The method `key` names, if an impl inherits it.
    pub fn inherited_method(&self, key: &SymbolKey) -> Option<InheritedMethod<'_>> {
        if key.kind != SymbolKind::Method {
            return None;
        }
        self.inherited_methods()
            .into_iter()
            .find(|inherited| inherited.key(self) == *key)
    }

    /// Each method an impl inherits: a trait method with a body that no
    /// block of the impl (its schema block, its mirror in `.sr`) writes.
    pub fn inherited_methods(&self) -> Vec<InheritedMethod<'_>> {
        let mut traits: BTreeMap<SymbolKey, (&ResolvedModule, &TraitDeclaration)> = BTreeMap::new();
        for module in &self.modules {
            for declaration in &module.ast.declarations {
                if let DeclarationKind::Trait(trait_decl) = &declaration.kind {
                    if trait_decl
                        .methods
                        .iter()
                        .any(|method| method.body.is_some())
                    {
                        let key = SymbolKey {
                            module: module.module_path.clone(),
                            name: trait_decl.name.clone(),
                            kind: SymbolKind::Trait,
                        };
                        traits.insert(key, (module, trait_decl));
                    }
                }
            }
        }
        if traits.is_empty() {
            return Vec::new();
        }
        let written = self.written_methods();
        let mut inherited = Vec::new();
        for module in &self.modules {
            if module.kind != ModuleKind::Schema {
                continue;
            }
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(implementation) = &declaration.kind else {
                    continue;
                };
                let Some(trait_ref) = &implementation.trait_ref else {
                    continue;
                };
                let Some(ReferenceTarget::Global(trait_key)) =
                    self.reference_index.get(&module.key(trait_ref.id))
                else {
                    continue;
                };
                let Some(&(trait_module, trait_decl)) = traits.get(trait_key) else {
                    continue;
                };
                let key = (
                    &module.module_path,
                    implementation.target.written(),
                    Some(trait_ref.written()),
                );
                let written = written.get(&key);
                for method in &trait_decl.methods {
                    if method.body.is_some()
                        && !written.is_some_and(|names| names.contains(&method.name.as_str()))
                    {
                        inherited.push(InheritedMethod {
                            module,
                            implementation,
                            trait_key,
                            trait_module,
                            trait_decl,
                            method,
                        });
                    }
                }
            }
        }
        inherited
    }

    /// The methods each impl writes in any of its blocks, keyed by the
    /// module, the target as written and the trait as written. A schema
    /// signature leaves the schema's tree once its `.sr` body is matched,
    /// so the mirror's block holds it then.
    fn written_methods(&self) -> WrittenMethods<'_> {
        let mut written: WrittenMethods<'_> = BTreeMap::new();
        for module in &self.modules {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Impl(block) = &declaration.kind else {
                    continue;
                };
                let key = (
                    &module.module_path,
                    block.target.written(),
                    block.trait_ref.as_ref().map(|t| t.written()),
                );
                written
                    .entry(key)
                    .or_default()
                    .extend(block.methods.iter().map(|method| method.name.as_str()));
            }
        }
        written
    }
}
