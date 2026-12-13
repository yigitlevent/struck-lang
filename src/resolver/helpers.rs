use super::*;

pub(super) fn collect_module_symbols(
    module: &ResolvedModule,
    index: &mut SymbolIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // A schema's types and traits are importable anywhere in the package
    // (06 §15.12): `export` is not written on them.
    let schema = module.kind == ModuleKind::Schema;
    for declaration in &module.ast.declarations {
        match &declaration.kind {
            DeclarationKind::Type(type_decl) => {
                let symbol = Symbol {
                    key: SymbolKey {
                        module: module.module_path.clone(),
                        name: type_decl.name.clone(),
                        kind: SymbolKind::Type,
                    },
                    namespace: Namespace::Type,
                    exported: schema || declaration.exported,
                    declaration: Some(module.source.range(type_decl.span)),
                };
                insert_symbol(module, symbol, declaration.span, index, diagnostics);

                if let TypeDefinition::Union(variants) = &type_decl.definition {
                    // Anonymous record and literal variants have no name to
                    // write in a path.
                    for variant in variants.iter().filter(|variant| variant.is_named()) {
                        let name = SymbolKey::member_name(&type_decl.name, &variant.name);
                        let symbol = Symbol {
                            key: SymbolKey {
                                module: module.module_path.clone(),
                                name,
                                kind: SymbolKind::Variant,
                            },
                            namespace: Namespace::Variant,
                            exported: schema || declaration.exported,
                            declaration: Some(module.source.range(variant.span)),
                        };
                        insert_symbol(module, symbol, variant.span, index, diagnostics);
                    }
                }
            }
            DeclarationKind::Function(function) => {
                let symbol = Symbol {
                    key: SymbolKey {
                        module: module.module_path.clone(),
                        name: function.name.clone(),
                        kind: SymbolKind::Function,
                    },
                    namespace: Namespace::Value,
                    exported: declaration.exported,
                    declaration: Some(module.source.range(function.span)),
                };
                insert_symbol(module, symbol, declaration.span, index, diagnostics);
            }
            DeclarationKind::Binding(binding) => {
                let symbol = Symbol {
                    key: SymbolKey {
                        module: module.module_path.clone(),
                        name: binding.name.clone(),
                        kind: SymbolKind::Value,
                    },
                    namespace: Namespace::Value,
                    exported: declaration.exported,
                    declaration: Some(module.source.range(binding.span)),
                };
                insert_symbol(module, symbol, declaration.span, index, diagnostics);
            }
            DeclarationKind::Extern(extern_decl) => {
                // Foreign symbols are module-local: the `export` marker
                // denotes C export, not Struck module export, so they never
                // weaken the visibility of ordinary module symbols. Export
                // items mark an existing source declaration and name no new
                // symbol; only import items do.
                for item in &extern_decl.items {
                    let (name, kind, item_span) = match item {
                        ExternItem::Function(function)
                            if function.direction != ExternDirection::Export =>
                        {
                            (function.name.clone(), SymbolKind::Function, function.span)
                        }
                        ExternItem::Data(data) if data.direction != ExternDirection::Export => {
                            (data.name.clone(), SymbolKind::Value, data.span)
                        }
                        _ => continue,
                    };
                    let symbol = Symbol {
                        key: SymbolKey {
                            module: module.module_path.clone(),
                            name,
                            kind,
                        },
                        namespace: Namespace::Value,
                        exported: false,
                        declaration: Some(module.source.range(item_span)),
                    };
                    insert_symbol(module, symbol, item_span, index, diagnostics);
                }
            }
            DeclarationKind::Trait(trait_decl) => {
                let symbol = Symbol {
                    key: SymbolKey {
                        module: module.module_path.clone(),
                        name: trait_decl.name.clone(),
                        kind: SymbolKind::Trait,
                    },
                    namespace: Namespace::Type,
                    exported: schema || declaration.exported,
                    declaration: Some(module.source.range(trait_decl.span)),
                };
                insert_symbol(module, symbol, declaration.span, index, diagnostics);
            }
            DeclarationKind::Impl(_) | DeclarationKind::Import(_) => {}
        }
    }
}

pub(super) fn insert_symbol(
    module: &ResolvedModule,
    symbol: Symbol,
    duplicate_span: crate::source::Span,
    index: &mut SymbolIndex,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let key = (
        module_id(&symbol.key.module),
        symbol.namespace,
        symbol.key.name.clone(),
    );
    if let Some(previous) = index.get(&key) {
        let mut diagnostic = Diagnostic::error(
            "R0001",
            format!("duplicate declaration of `{}`", symbol.key.name),
            module.source.range(duplicate_span),
        );
        if let Some(range) = &previous.declaration {
            diagnostic.related.push(RelatedLocation {
                message: "first declaration is here".to_owned(),
                range: range.clone(),
            });
        }
        diagnostics.push(diagnostic);
    } else {
        index.insert(key, symbol);
    }
}

pub(super) fn collect_imports(
    modules: &[ResolvedModule],
    module_paths: &BTreeSet<String>,
    symbols: &SymbolIndex,
    diagnostics: &mut Vec<Diagnostic>,
) -> ImportIndex {
    let mut imports = ImportIndex::new();
    for module in modules {
        let current_module = module_id(&module.module_path);
        for declaration in &module.ast.declarations {
            let DeclarationKind::Import(import) = &declaration.kind else {
                continue;
            };
            let target_module = module_id(&import.module);
            if !module_paths.contains(&target_module) {
                diagnostics.push(Diagnostic::error(
                    "R0002",
                    format!("module `{target_module}` does not exist"),
                    module.source.range(import.span),
                ));
                continue;
            }

            for item in &import.items {
                let candidates = [Namespace::Type, Namespace::Value]
                    .into_iter()
                    .filter_map(|namespace| {
                        symbols.get(&(target_module.clone(), namespace, item.name.clone()))
                    })
                    .collect::<Vec<_>>();
                if candidates.is_empty() {
                    diagnostics.push(Diagnostic::error(
                        "R0003",
                        format!(
                            "`{}` is not declared in module `{target_module}`",
                            item.name
                        ),
                        module.source.range(item.span),
                    ));
                    continue;
                }
                if candidates.len() > 1 {
                    diagnostics.push(Diagnostic::error(
                        "R0006",
                        format!("imported name `{}` is ambiguous", item.name),
                        module.source.range(item.span),
                    ));
                    continue;
                }
                let symbol = candidates[0];
                if !symbol.exported {
                    let mut diagnostic = Diagnostic::error(
                        "R0004",
                        format!("`{}` is private in module `{target_module}`", item.name),
                        module.source.range(item.span),
                    );
                    if let Some(range) = &symbol.declaration {
                        diagnostic.related.push(RelatedLocation {
                            message: "private declaration is here".to_owned(),
                            range: range.clone(),
                        });
                    }
                    diagnostics.push(diagnostic);
                    continue;
                }

                let local_name = item.alias.as_deref().unwrap_or(&item.name).to_owned();
                let import_key = (current_module.clone(), symbol.namespace, local_name.clone());
                let local_key = (current_module.clone(), symbol.namespace, local_name.clone());
                if symbols.contains_key(&local_key) || imports.contains_key(&import_key) {
                    diagnostics.push(Diagnostic::error(
                        "R0001",
                        format!("duplicate declaration of imported name `{local_name}`"),
                        module.source.range(item.span),
                    ));
                    continue;
                }
                imports.insert(import_key, symbol.key.clone());
            }
        }
    }
    imports
}

/// The trait each method symbol came from, `None` for an inherent method,
/// to tell a clash from a second impl of one generic trait.
pub(super) type MethodTraits = BTreeMap<(String, Namespace, String), Option<SymbolKey>>;

/// Each trait's methods with a default body, keyed by the trait, with the
/// range of each method's declaration.
pub(super) type DefaultMethods = BTreeMap<SymbolKey, Vec<(String, SourceRange)>>;

/// Collects the methods each trait gives a default body, so an
/// impl that leaves one out still declares it on its target.
pub(super) fn collect_default_methods(modules: &[ResolvedModule]) -> DefaultMethods {
    let mut defaults = DefaultMethods::new();
    for module in modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Trait(trait_decl) = &declaration.kind else {
                continue;
            };
            let methods: Vec<_> = trait_decl
                .methods
                .iter()
                .filter(|method| method.body.is_some())
                .map(|method| (method.name.clone(), module.source.range(method.span)))
                .collect();
            if !methods.is_empty() {
                let key = SymbolKey {
                    module: module.module_path.clone(),
                    name: trait_decl.name.clone(),
                    kind: SymbolKind::Trait,
                };
                defaults.insert(key, methods);
            }
        }
    }
    defaults
}

/// Declares each `impl` method as a method of its target type. A type has
/// one method namespace: a trait's method may not reuse a name the type
/// already has, from another trait or its own `impl` (R0009). A method the
/// impl inherits from its trait's default counts as one of its methods.
pub(super) fn collect_methods(
    module: &ResolvedModule,
    imports: &ImportIndex,
    defaults: &DefaultMethods,
    index: &mut SymbolIndex,
    method_traits: &mut MethodTraits,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let module_imports = imports_for_module(imports, &module.module_path);
    for declaration in &module.ast.declarations {
        let DeclarationKind::Impl(implementation) = &declaration.kind else {
            continue;
        };
        // A blanket impl, `impl<T> Trait for T`, covers every type, the
        // toolchain's too, so the project must own the trait.
        let blanket = matches!(implementation.target.path.as_slice(), [name]
            if implementation.type_parameters.iter().any(|parameter| &parameter.name == name));
        // A block on a type parameter adds sections to every type its
        // bounds admit, and nothing else (01 §05.04.06).
        if blanket && implementation.trait_ref.is_none() {
            for method in &implementation.methods {
                diagnostics.push(Diagnostic::error(
                    "R0028",
                    format!(
                        "`{}` is a method on every type `{}` stands for; a block on a type parameter holds only `when` sections",
                        method.name,
                        implementation.target.written()
                    ),
                    module.source.range(method.span),
                ));
            }
            continue;
        }
        if blanket && module.kind == ModuleKind::Schema {
            let trait_key = implementation.trait_ref.as_ref().and_then(|trait_ref| {
                resolve_type_key(&module.module_path, &trait_ref.path, index, &module_imports)
            });
            if let (Some(trait_key), Some(trait_ref)) = (trait_key, &implementation.trait_ref) {
                if is_toolchain_module(&trait_key.module)
                    && !is_toolchain_module(&module.module_path)
                {
                    diagnostics.push(Diagnostic::error(
                        "R0021",
                        format!(
                            "`when {}` in a block on `{}` implements a toolchain trait for every type; the project implements its own traits that way",
                            trait_ref.written(),
                            implementation.target.written(),
                        ),
                        module.source.range(trait_ref.span),
                    ));
                }
            }
            continue;
        }
        let Some(target) = resolve_type_key(
            &module.module_path,
            &implementation.target.path,
            index,
            &module_imports,
        ) else {
            continue;
        };
        let trait_key = implementation.trait_ref.as_ref().and_then(|trait_ref| {
            resolve_type_key(&module.module_path, &trait_ref.path, index, &module_imports)
        });
        // The orphan rule, checked once, at the schema's impl.
        let orphan_check = module.kind == ModuleKind::Schema
            && !is_toolchain_module(&module.module_path)
            && is_toolchain_module(&target.module);
        if orphan_check && implementation.trait_ref.is_none() && !implementation.only_sections {
            diagnostics.push(Diagnostic::error(
                "R0021",
                format!(
                    "`impl {}` adds methods to a toolchain type; the project adds them through a trait of its own (`impl {} = {{ when MyTrait {{ … }} }}`)",
                    implementation.target.written(),
                    implementation.target.written(),
                ),
                module.source.range(implementation.target.span),
            ));
        }
        if let (Some(trait_key), Some(trait_ref)) = (&trait_key, &implementation.trait_ref) {
            let sealed = SEALED_TRAITS
                .iter()
                .find(|(name, _)| *name == trait_key.name);
            if let Some((_, why)) = sealed.filter(|_| {
                module.kind == ModuleKind::Schema
                    && !is_toolchain_module(&module.module_path)
                    && is_toolchain_module(&trait_key.module)
            }) {
                diagnostics.push(Diagnostic::error(
                    "R0022",
                    format!("`{}` is sealed: {why}", trait_ref.written()),
                    module.source.range(trait_ref.span),
                ));
            }
            if orphan_check && is_toolchain_module(&trait_key.module) {
                diagnostics.push(Diagnostic::error(
                    "R0021",
                    format!(
                        "`when {}` in `{}`'s block implements a toolchain trait for a toolchain type; the project must own the trait or the type, so wrap the type in one of its own (`type My{} = {{ value: {}; }};`)",
                        trait_ref.written(),
                        implementation.target.written(),
                        target.name,
                        implementation.target.written(),
                    ),
                    module.source.range(trait_ref.span),
                ));
            }
        }
        // The written methods, then the defaults the impl inherits, each
        // with the range a clash is reported at and its declaration's.
        let written = implementation.methods.iter().map(|method| {
            let range = module.source.range(method.span);
            (method.name.clone(), range.clone(), range)
        });
        let inherited = trait_key
            .as_ref()
            .and_then(|key| defaults.get(key))
            .into_iter()
            .flatten()
            .filter(|(name, _)| {
                !implementation
                    .methods
                    .iter()
                    .any(|method| &method.name == name)
            })
            .map(|(name, declaration)| {
                let at = implementation
                    .trait_ref
                    .as_ref()
                    .map_or(implementation.span, |r| r.span);
                (name.clone(), module.source.range(at), declaration.clone())
            });
        // Only the schema's impl declares methods; the `.sr` mirror would
        // inherit them a second time.
        let inherited: Vec<_> = if module.kind == ModuleKind::Schema {
            inherited.collect()
        } else {
            Vec::new()
        };
        for (method_name, at, declared) in written.chain(inherited) {
            let name = SymbolKey::member_name(&target.name, &method_name);
            let symbol = Symbol {
                key: SymbolKey {
                    module: target.module.clone(),
                    name: name.clone(),
                    kind: SymbolKind::Method,
                },
                namespace: Namespace::Method,
                exported: declaration.exported,
                declaration: Some(declared),
            };
            let key = (module_id(&target.module), Namespace::Method, name.clone());
            if let Some(previous) = index.get(&key) {
                let same_trait = trait_key.is_some()
                    && method_traits
                        .get(&key)
                        .is_some_and(|previous| previous == &trait_key);
                if same_trait {
                    // Another impl of the same generic trait, `From<f32>`
                    // beside `From<i32>`: a call picks one by its arguments.
                    continue;
                }
                // The prelude is loaded last: a project method that takes
                // one of its names (`i32.show`) is reported in the project.
                let in_prelude = |range: &SourceRange| {
                    range.path == crate::project::PRELUDE_PATH
                        || range.path == crate::project::PRELUDE_CODE_PATH
                };
                let (at, first, message) = match &previous.declaration {
                    Some(range) if in_prelude(&at) && !in_prelude(range) => (
                        range.clone(),
                        Some(at.clone()),
                        "the standard library declares it here",
                    ),
                    first => (
                        at.clone(),
                        first.clone(),
                        "first method declaration is here",
                    ),
                };
                let mut diagnostic =
                    Diagnostic::error("R0009", format!("duplicate method `{name}`"), at);
                if let Some(range) = first {
                    diagnostic.related.push(RelatedLocation {
                        message: message.to_owned(),
                        range,
                    });
                }
                diagnostics.push(diagnostic);
            } else {
                method_traits.insert(key.clone(), trait_key.clone());
                index.insert(key, symbol);
            }
        }
    }
}

/// Each impl's associated type bindings, keyed by trait, the trait as
/// written (`From<i32>`, so each impl of a generic trait has its own),
/// target type and name, mapped to the bound type expression.
pub(super) type AssociatedBindings = BTreeMap<(SymbolKey, String, SymbolKey, String), NodeKey>;

/// Collects `type Item = i32;` from every `impl Trait for Type` in a schema,
/// so `Self.Item` resolves in the impl's signatures and in its bodies.
pub(super) fn collect_associated_bindings(
    modules: &[ResolvedModule],
    index: &SymbolIndex,
    imports: &ImportIndex,
) -> AssociatedBindings {
    let mut bindings = AssociatedBindings::new();
    for module in modules {
        let module_imports = imports_for_module(imports, &module.module_path);
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let Some(trait_ref) = &implementation.trait_ref else {
                continue;
            };
            let resolve = |path: &[String]| {
                resolve_type_key(&module.module_path, path, index, &module_imports)
            };
            let (Some(trait_key), Some(target)) = (
                resolve(&trait_ref.path),
                resolve(&implementation.target.path),
            ) else {
                continue;
            };
            for binding in &implementation.associated_types {
                bindings
                    .entry((
                        trait_key.clone(),
                        trait_ref.written(),
                        target.clone(),
                        binding.name.clone(),
                    ))
                    .or_insert(module.key(binding.ty.id));
            }
        }
    }
    bindings
}

pub(super) fn imports_for_module(
    imports: &ImportIndex,
    module: &[String],
) -> BTreeMap<(Namespace, String), SymbolKey> {
    let id = module_id(module);
    imports
        .iter()
        .filter(|((module_id, _, _), _)| module_id == &id)
        .map(|((_, namespace, name), key)| ((*namespace, name.clone()), key.clone()))
        .collect()
}

pub(super) fn resolve_type_key(
    module: &[String],
    path: &[String],
    index: &SymbolIndex,
    imports: &BTreeMap<(Namespace, String), SymbolKey>,
) -> Option<SymbolKey> {
    if path.len() == 1 {
        let name = &path[0];
        let local = index
            .get(&(module_id(module), Namespace::Type, name.clone()))
            .map(|symbol| symbol.key.clone());
        return local
            .or_else(|| imports.get(&(Namespace::Type, name.clone())).cloned())
            // The prelude sees only its own types and the builtins.
            .or_else(|| {
                (module_id(module) != crate::project::PRELUDE_MODULE)
                    .then(|| schema_type(name, index))
                    .flatten()
            })
            .or_else(|| {
                index
                    .get(&(
                        crate::project::PRELUDE_MODULE.to_owned(),
                        Namespace::Type,
                        name.clone(),
                    ))
                    .map(|symbol| symbol.key.clone())
            })
            .or_else(|| {
                index
                    .get(&("builtin".to_owned(), Namespace::Type, name.clone()))
                    .map(|symbol| symbol.key.clone())
            });
    }
    if path.len() == 2 {
        let base = resolve_type_key(module, &path[..1], index, imports)?;
        return index
            .get(&(
                module_id(&base.module),
                Namespace::Variant,
                SymbolKey::member_name(&base.name, &path[1]),
            ))
            .map(|symbol| symbol.key.clone());
    }
    None
}

/// A type, trait or table any schema module of the project declares: they
/// are global within the package (06 §15.12), and their names are unique
/// (R0001 otherwise), so the first one found is the only one.
fn schema_type(name: &str, index: &SymbolIndex) -> Option<SymbolKey> {
    index
        .iter()
        .find(|((module, namespace, symbol), _)| {
            *namespace == Namespace::Type
                && symbol == name
                && module != crate::project::PRELUDE_MODULE
                && module != "builtin"
        })
        .map(|(_, symbol)| symbol.key.clone())
}

pub(super) fn builtin_symbols() -> SymbolIndex {
    let mut symbols = SymbolIndex::new();
    for name in [
        "unit", "never", "bool", "char", "str", "i8", "i16", "i32", "i64", "i128", "u8", "u16",
        "u32", "u64", "u128", "isize", "usize", "f16", "f32", "f64",
    ] {
        let symbol = Symbol {
            key: SymbolKey {
                module: vec!["builtin".to_owned()],
                name: name.to_owned(),
                kind: SymbolKind::Type,
            },
            namespace: Namespace::Type,
            exported: true,
            declaration: None,
        };
        symbols.insert(
            ("builtin".to_owned(), Namespace::Type, name.to_owned()),
            symbol,
        );
    }
    symbols
}

pub(super) fn module_id(path: &[String]) -> String {
    path.join(":")
}

/// The prelude and the builtin types belong to the toolchain; until packages
/// exist, every other module belongs to the project (the orphan rule).
fn is_toolchain_module(module: &[String]) -> bool {
    matches!(module, [name] if name == crate::project::PRELUDE_MODULE || name == "builtin")
}

/// Toolchain traits a project may not implement, each with who does:
/// `Allocator` (02 §06.03), `Number` (03 §09.04), `Float` and `Integer`
/// (01 §05.04.09) and `Rotate` (01 §05.04.08).
const SEALED_TRAITS: [(&str, &str); 5] = [
    (
        "Allocator",
        "only the toolchain's `Global` and `Arena` implement it",
    ),
    ("Number", "only the numeric types satisfy it"),
    ("Float", "only `f32` and `f64` satisfy it"),
    ("Integer", "only the integer types satisfy it"),
    ("Rotate", "only the integer types satisfy it"),
];
