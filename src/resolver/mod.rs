use crate::ast::*;
use crate::diagnostic::{Diagnostic, RelatedLocation};
use crate::parser::parse;
use crate::project::{ModuleKind, Project};
use crate::source::{SourceFile, SourceRange, Span};
use std::collections::{BTreeMap, BTreeSet};

/// Identifies a module of a resolved project: its index in
/// [`ResolvedProject::modules`].
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ModuleId(pub u32);

/// Identifies one syntax node in the project. Every analysis side table is
/// keyed by node, never by source span.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeKey {
    pub module: ModuleId,
    pub node: NodeId,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Namespace {
    Type,
    Value,
    Method,
    Variant,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SymbolKind {
    Type,
    Function,
    Value,
    Method,
    Variant,
    /// A `trait`; it shares the type namespace.
    Trait,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SymbolKey {
    pub module: Vec<String>,
    pub name: String,
    pub kind: SymbolKind,
}

/// A method's or a variant's key is its owner's with the name
/// `Owner.member`: `Vec.push`, `Shape.Circle`. These are the only places
/// that write or read that form.
impl SymbolKey {
    /// The name of `member` of the type, union or trait named `owner`.
    #[must_use]
    pub fn member_name(owner: &str, member: &str) -> String {
        format!("{owner}.{member}")
    }

    /// The key of this type's method or this union's variant `member`.
    #[must_use]
    pub fn member(&self, member: &str, kind: SymbolKind) -> SymbolKey {
        SymbolKey {
            module: self.module.clone(),
            name: SymbolKey::member_name(&self.name, member),
            kind,
        }
    }

    /// [`SymbolKey::member`], reusing this key's module path.
    #[must_use]
    pub fn into_member(self, member: &str, kind: SymbolKind) -> SymbolKey {
        SymbolKey {
            name: SymbolKey::member_name(&self.name, member),
            module: self.module,
            kind,
        }
    }

    /// The owner's name and the member's, when the name has both.
    #[must_use]
    pub fn split_member(&self) -> Option<(&str, &str)> {
        self.name.rsplit_once('.')
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Symbol {
    pub key: SymbolKey,
    pub namespace: Namespace,
    pub exported: bool,
    pub declaration: Option<SourceRange>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReferenceTarget {
    Global(SymbolKey),
    Local {
        name: String,
        /// Where the local is declared, for diagnostics.
        declaration: SourceRange,
        /// The node that declares the local; its identity.
        node: NodeKey,
    },
    /** Resolved as enum variant from module: qualified `Module.Variant`. */
    GlobalVariant(String, String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedReference {
    pub name: String,
    pub range: SourceRange,
    /// The node that makes the reference: a name expression, a type
    /// expression, a typed record expression or a pattern.
    pub node: NodeKey,
    pub target: ReferenceTarget,
}

/// A type parameter: its name and the bounds it declares, in its list or in
/// a `where` clause, as written (`Copy`, `From<i32>`) and sorted.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TypeParameterInfo {
    pub name: String,
    pub bounds: Vec<String>,
}

/// A variable a lambda uses from an enclosing scope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capture {
    pub name: String,
    pub kind: CaptureKind,
    /// The first reference to the variable inside the lambda.
    pub range: SourceRange,
    pub reference: NodeKey,
    /// The node that declares the captured variable.
    pub declaration: NodeKey,
    /// Whether the lambda's function owns the variable: a local, a loop
    /// variable, a match binding or a `move` parameter. A lambda that leaves
    /// moves such a capture in (03 §09.02 "How a closure captures").
    pub owned: bool,
}

/// How a closure captures an enclosing-scope variable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureKind {
    /// Shared borrow of the variable.
    Borrow,
    /// Mutable borrow of the variable.
    BorrowMutable,
    /// Value copy (the type is `Copy`).
    Copy,
    /// Move: the closure takes ownership (a `move` lambda).
    Move,
}

#[derive(Clone, Debug)]
pub struct ResolvedModule {
    pub id: ModuleId,
    pub source_path: String,
    pub module_path: Vec<String>,
    pub kind: ModuleKind,
    pub source: SourceFile,
    pub ast: Module,
}

impl ResolvedModule {
    /// The project-wide key of a node in this module.
    pub fn key(&self, node: NodeId) -> NodeKey {
        NodeKey {
            module: self.id,
            node,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ResolvedProject {
    pub modules: Vec<ResolvedModule>,
    pub symbols: Vec<Symbol>,
    pub references: Vec<ResolvedReference>,
    /// `references` by the node that makes each one. Built once here;
    /// every later stage looks a node's target up in it.
    pub reference_index: BTreeMap<NodeKey, ReferenceTarget>,
    /// Each lambda's captures, keyed by the lambda expression.
    pub captures: BTreeMap<NodeKey, Vec<Capture>>,
    /// The pipeline stages whose callee is an unqualified name found
    /// nowhere in scope, keyed by that name's node: the type checker looks
    /// each up in the namespace of the piped value's type (06 §15.08
    /// "Pipeline-directed names").
    pub open_stages: BTreeSet<NodeKey>,
    /// Each type parameter, keyed by its declaring node.
    pub type_parameters: BTreeMap<NodeKey, TypeParameterInfo>,
    /// `Self.Item` written in an `impl Trait for Type` block, keyed by the
    /// type expression, mapped to the type the impl binds (`type Item =
    /// i32;`), keyed by that binding's type expression.
    pub associated_types: BTreeMap<NodeKey, NodeKey>,
    /// `S.Item` written where `S` is a type parameter (01 §05.06), keyed by
    /// the type expression, mapped to the parameter's declaring node and
    /// the associated type's name. The checker finds the bound that
    /// declares it.
    pub projections: BTreeMap<NodeKey, (NodeKey, String)>,
    /// The type parameters, in order, of the generic impl a `Self.Item`
    /// in `associated_types` is written in. The binding is written in the
    /// schema's impl and names that impl's parameters; these stand for
    /// them.
    pub associated_type_parameters: BTreeMap<NodeKey, Vec<NodeKey>>,
    /// Each type parameter's trait bounds as written (`From<i32>`,
    /// `Sequence<Item = E>`), keyed by the parameter; each bound's node
    /// refers to its trait. `Copy` is only in `type_parameters`.
    pub trait_bounds: BTreeMap<NodeKey, Vec<crate::ast::TypeExpression>>,
    /// `Self` written in a generic impl (`impl<T> Pair<T>`), keyed by its
    /// type expression, mapped to the impl's target type expression.
    pub self_types: BTreeMap<NodeKey, NodeKey>,
    /// `where` predicates on types other than a plain type parameter
    /// (`where Pair<T>: Show`), keyed by the declaring function.
    pub where_predicates: BTreeMap<NodeKey, Vec<crate::ast::WherePredicate>>,
    /// The validated `struck.json`; `None` without one or when it has errors.
    pub manifest: Option<crate::project::manifest::Manifest>,
    /// Each `.sr` method body paired with its `.srd` signature, whose
    /// declaration leaves the schema's AST once matched (for `symbol.at`).
    pub method_signatures: Vec<(SourceRange, SourceRange)>,
    /// Every local with where it is visible, for `scope.names`.
    pub locals: Vec<LocalBinding>,
    pub diagnostics: Vec<Diagnostic>,
}

/// A local (parameter, `let`, loop variable, match binding, `this`) and
/// the byte where its scope ends: it is visible from the end of its
/// declaration up to there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalBinding {
    pub name: String,
    pub declaration: SourceRange,
    pub node: NodeKey,
    pub scope_end: u32,
}

type SymbolIndex = BTreeMap<(String, Namespace, String), Symbol>;
type ImportIndex = BTreeMap<(String, Namespace, String), SymbolKey>;

pub fn resolve_project(project: &Project) -> ResolvedProject {
    let mut output = ResolvedProject::default();
    let mut invalid_modules = BTreeSet::new();

    // The dependencies' modules and the prelude go last, so the project's
    // own modules keep their ids.
    let prelude = crate::project::prelude_modules(project);
    let mut scope = packages::PackageScope::new(&project.packages);
    for source_module in project
        .modules
        .iter()
        .chain(project.packages.modules())
        .chain(&prelude)
    {
        let parsed = parse(&source_module.source);
        if parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        {
            invalid_modules.insert(source_module.source_path.clone());
        }
        output.diagnostics.extend(parsed.diagnostics);
        output.modules.push(ResolvedModule {
            id: ModuleId(output.modules.len() as u32),
            source_path: source_module.source_path.clone(),
            module_path: source_module.module_path.clone(),
            kind: source_module.kind,
            source: source_module.source.clone(),
            ast: parsed.module,
        });
    }

    manifest::check_manifest(project, &invalid_modules, &mut output);
    schema::check_unique_type_names(&output.modules, &scope, &mut output.diagnostics);
    schema::check_prelude_names(&output.modules, &mut output.diagnostics);
    sections::qualify_imported_impls(&mut output.modules, &scope);
    let without_schema = sections::derive_section_signatures(
        &mut output.modules,
        &invalid_modules,
        &mut output.diagnostics,
    );
    output.method_signatures = schema::match_method_signatures(
        &mut output.modules,
        &invalid_modules,
        &without_schema,
        &mut output.diagnostics,
    );

    let module_paths: BTreeSet<String> = output
        .modules
        .iter()
        .map(|module| module_id(&module.module_path))
        .collect();
    let mut index = builtin_symbols();

    for module in &output.modules {
        collect_module_symbols(module, &mut index, &mut output.diagnostics);
    }
    scope.index_types(&index);

    let imports = collect_imports(
        &output.modules,
        &module_paths,
        &index,
        &scope,
        &mut output.diagnostics,
    );

    let mut method_traits = BTreeMap::new();
    let defaults = collect_default_methods(&output.modules);
    for module in &output.modules {
        collect_methods(
            module,
            &imports,
            &defaults,
            &mut index,
            &mut method_traits,
            &scope,
            &mut output.diagnostics,
        );
    }
    let bindings = collect_associated_bindings(&output.modules, &index, &imports, &scope);

    for module in &mut output.modules {
        let mut module_imports = imports_for_module(&imports, &module.module_path);
        // A test module sees its mirrored module's names, exported or not,
        // after its own and its imports (05 §13.08).
        if let Some(mirror) = crate::project::mirrored_module(&module.module_path) {
            let mirror = module_id(mirror);
            for ((owner, namespace, name), symbol) in &index {
                if *owner == mirror && matches!(namespace, Namespace::Value | Namespace::Type) {
                    module_imports
                        .entry((*namespace, name.clone()))
                        .or_insert_with(|| symbol.key.clone());
                }
            }
        }
        let mut resolver = ModuleResolver::new(module, &index, &module_imports, &bindings, &scope);
        resolver.resolve_module();
        output.diagnostics.extend(resolver.diagnostics);
        output.references.extend(resolver.references);
        output.locals.extend(resolver.locals);
        output.captures.extend(resolver.captures);
        output.open_stages.extend(resolver.open_stages);
        output.type_parameters.extend(resolver.type_parameter_info);
        output.associated_types.extend(resolver.associated_types);
        output.projections.extend(resolver.projections);
        output
            .associated_type_parameters
            .extend(resolver.associated_type_parameters);
        output.trait_bounds.extend(resolver.trait_bounds);
        output.self_types.extend(resolver.self_types);
        output.where_predicates.extend(resolver.where_predicates);
    }

    schema::check_raw_buffer_names(&output.modules, &output.references, &mut output.diagnostics);
    crate::diagnostic::drop_follow_on_errors(&mut output.diagnostics);
    manifest::check_layers(&mut output);
    output.symbols = index.into_values().collect();
    let mut placement = Vec::new();
    reserved::check_test_placement(&output, &mut placement);
    output.diagnostics.extend(placement);
    output.references.sort_by(|left, right| {
        (&left.range.path, left.range.start_byte, &left.name).cmp(&(
            &right.range.path,
            right.range.start_byte,
            &right.name,
        ))
    });
    output.reference_index = output
        .references
        .iter()
        .map(|reference| (reference.node, reference.target.clone()))
        .collect();
    aliases::check_alias_cycles(&mut output);
    aliases::check_alias_impls(&mut output);
    let mut naming = Vec::new();
    naming::check_name_case(&output, &mut naming);
    output.diagnostics.extend(naming);
    reserved::add_rename_repairs(&mut output);
    crate::diagnostic::sort_diagnostics(&mut output.diagnostics);
    output
}

mod aliases;
mod destructors;
pub use destructors::destructor_map;
mod helpers;
mod inherited;
mod manifest;
mod naming;
mod packages;
mod reserved;
pub use inherited::InheritedMethod;
mod schema;
mod sections;
mod symbols;

use helpers::{
    builtin_symbols, collect_associated_bindings, collect_default_methods, collect_imports,
    collect_methods, collect_module_symbols, imports_for_module, module_id, resolve_type_key,
    AssociatedBindings,
};

use symbols::ModuleResolver;
pub(crate) use symbols::BUILTIN_BOUNDS;

#[cfg(test)]
mod tests;
