//! Names across packages (06 §15.12 "Names from other packages"): which
//! package each module of the build belongs to, and which packages it may
//! name. A dependency's modules have its name as their first segment.

use std::collections::BTreeMap;

use crate::project::packages::Packages;

/// Who owns a module, for the orphan rule (01 §05.04.03) and for the
/// type namespace (06 §15.12).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Owner<'a> {
    /// The prelude and the builtin types.
    Toolchain,
    /// The project being checked.
    Project,
    /// A dependency, by name.
    Package(&'a str),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PackageScope {
    /// Each package's name and the names of its own dependencies.
    packages: BTreeMap<String, Vec<String>>,
    direct: Vec<String>,
    direct_dev: Vec<String>,
    /// The types outside the prelude and the builtins, by name, in module
    /// order, once the project's symbols are collected: a lookup by name
    /// reads it instead of walking every symbol (04 §11.01.03 "What the
    /// numbers say").
    types: Option<BTreeMap<String, Vec<crate::resolver::SymbolKey>>>,
}

impl PackageScope {
    pub(crate) fn new(packages: &Packages) -> Self {
        Self {
            packages: packages
                .packages
                .iter()
                .map(|package| (package.name.clone(), package.dependencies.clone()))
                .collect(),
            direct: packages.direct.clone(),
            direct_dev: packages.direct_dev.clone(),
            types: None,
        }
    }

    /// Keeps the type symbols of `index` by name, for [`Self::types_named`].
    pub(super) fn index_types(&mut self, index: &super::SymbolIndex) {
        let mut types: BTreeMap<String, Vec<crate::resolver::SymbolKey>> = BTreeMap::new();
        for ((module, namespace, name), symbol) in index {
            if *namespace == super::Namespace::Type
                && module != crate::project::PRELUDE_MODULE
                && module != "builtin"
            {
                types
                    .entry(name.clone())
                    .or_default()
                    .push(symbol.key.clone());
            }
        }
        self.types = Some(types);
    }

    /// The types named `name` outside the prelude and the builtins, in
    /// module order; `None` before [`Self::index_types`].
    pub(super) fn types_named(&self, name: &str) -> Option<&[crate::resolver::SymbolKey]> {
        let types = self.types.as_ref()?;
        Some(types.get(name).map_or(&[], Vec::as_slice))
    }

    /// The owner of a module, by its path.
    pub(super) fn owner<'a>(&'a self, module: &'a [String]) -> Owner<'a> {
        match module {
            [name] if name == crate::project::PRELUDE_MODULE || name == "builtin" => {
                Owner::Toolchain
            }
            [first, ..] if self.packages.contains_key(first) => Owner::Package(first),
            _ => Owner::Project,
        }
    }

    /// Whether `module` belongs to a package other than `from`'s.
    pub(super) fn foreign(&self, module: &[String], from: &[String]) -> bool {
        self.owner(module) != self.owner(from)
    }

    /// The packages `from` may name, sorted.
    pub(super) fn visible(&self, from: &[String]) -> Vec<&str> {
        self.packages
            .keys()
            .filter(|name| self.sees(from, name))
            .map(String::as_str)
            .collect()
    }

    /// Whether a package of this name is in the build.
    pub(super) fn is_package(&self, name: &str) -> bool {
        self.packages.contains_key(name)
    }

    /// Whether a module may name the package `name`: its package's own
    /// dependency, or the project's, and in `tests/` its dev dependency.
    pub(super) fn sees(&self, from: &[String], name: &str) -> bool {
        match self.owner(from) {
            Owner::Package(package) => self
                .packages
                .get(package)
                .is_some_and(|dependencies| dependencies.iter().any(|d| d == name)),
            Owner::Project => {
                let test = crate::project::mirrored_module(from).is_some();
                self.direct.iter().any(|d| d == name)
                    || (test && self.direct_dev.iter().any(|d| d == name))
            }
            Owner::Toolchain => false,
        }
    }

    /// The module path `written` in an import names, seen from `from`: a
    /// module of the importer's own package first, then a module of a
    /// package it may name. `None` when it names a package it can't see.
    pub(super) fn module_of_import(&self, from: &[String], written: &[String]) -> ModuleTarget {
        let own = match self.owner(from) {
            Owner::Package(package) => {
                let mut path = vec![package.to_owned()];
                path.extend(written.iter().cloned());
                path
            }
            _ => written.to_vec(),
        };
        match written.first() {
            Some(first)
                if self.is_package(first)
                    && !matches!(self.owner(from), Owner::Package(p) if p == first) =>
            {
                if self.sees(from, first) {
                    ModuleTarget::Module(written.to_vec(), Some(own))
                } else {
                    ModuleTarget::Unseen(first.clone())
                }
            }
            _ => ModuleTarget::Module(own, None),
        }
    }
}

/// What an import's module path names.
pub(super) enum ModuleTarget {
    /// A module path in the build; with the importer's own reading of it,
    /// tried first, when the path starts with a dependency's name.
    Module(Vec<String>, Option<Vec<String>>),
    /// A package of the build the importer doesn't depend on.
    Unseen(String),
}
