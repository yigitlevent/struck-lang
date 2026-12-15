use crate::ast::{DeclarationKind, Function, ReceiverMode, TypeDefinition, TypeExpression};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedProject, SymbolKey, SymbolKind};
use crate::typecheck::Type;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn declared_receiver_modes(
    project: &ResolvedProject,
) -> BTreeMap<(SymbolKey, String), ReceiverMode> {
    let mut modes = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let Some(target) = impl_target(project, module, implementation) else {
                continue;
            };
            for method in &implementation.methods {
                if let Some(mode) = method.declared_receiver() {
                    modes.insert((target.clone(), method.name.clone()), mode);
                }
            }
        }
    }
    modes
}

/// A record's type parameters and its fields in declaration order. Each
/// field is `(name, type, is_pub)`; a field type that is not a plain named
/// type or type parameter (a reference, a function) is `None`, and is torn
/// down as one value.
#[derive(Debug, Default)]
pub(crate) struct RecordFields {
    pub(crate) parameters: Vec<NodeKey>,
    pub(crate) fields: Vec<(String, Option<Type>, bool)>,
    /// Where each field of `fields` is declared, in the same order.
    pub(crate) declared: Vec<crate::source::SourceRange>,
}

/// The type `expression` writes, from what the resolver found for its names:
/// a named type with its arguments, a type parameter, or a `dyn` type with
/// the drop effects it states. `None` for a reference or anything else
/// teardown doesn't look into.
pub(crate) fn written_type(
    project: &ResolvedProject,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    aliases: &BTreeMap<NodeKey, Type>,
    module: ModuleId,
    expression: &TypeExpression,
) -> Option<Type> {
    if !expression.references.is_empty() {
        return None;
    }
    // An alias is the type it names (01 §05.08).
    let node = NodeKey {
        module,
        node: expression.id,
    };
    if let Some(ty) = aliases.get(&node) {
        return Some(ty.clone());
    }
    let written = |argument: &TypeExpression| {
        written_type(project, references, aliases, module, argument).unwrap_or(Type::Error)
    };
    if let Some(callable) = &expression.callable {
        return Some(Type::DynamicFunction {
            parameters: callable.parameters.iter().map(written).collect(),
            result: Box::new(written(&callable.result)),
            effects: callable.effects,
            capabilities: expression.capabilities,
        });
    }
    match references.get(&node)? {
        ReferenceTarget::Global(key) if key.kind == SymbolKind::Type => Some(Type::Named(
            key.clone(),
            expression.arguments.iter().map(written).collect(),
        )),
        // Teardown needs only what dropping it may do.
        ReferenceTarget::Global(key) if expression.dynamic => Some(Type::DynamicTrait {
            trait_key: key.clone(),
            arguments: Vec::new(),
            associated: Vec::new(),
            effects: expression.effects,
            capabilities: expression.capabilities,
        }),
        ReferenceTarget::Local { node, .. } => {
            let info = project.type_parameters.get(node)?;
            Some(Type::Parameter {
                node: *node,
                name: info.name.clone(),
                bounds: info.bounds.clone(),
            })
        }
        _ => None,
    }
}

/// Which of a generic function's type parameters, by position, its result
/// and each of its parameters mention (02 §06.01 rule 3). Positions, not
/// nodes, so a `.srd` signature and its `.sr` body agree.
#[derive(Debug, Default)]
pub(crate) struct GenericSignature {
    pub(crate) result: BTreeSet<usize>,
    pub(crate) parameters: Vec<BTreeSet<usize>>,
    /// Each `Fn` bound's type parameters: those its result mentions, and
    /// those its parameters mention. A callback whose result is a view
    /// gives a view of what it is given (02 §06.01.01 "3. Generic results").
    pub(crate) callbacks: Vec<(BTreeSet<usize>, BTreeSet<usize>)>,
}

/// The generic signature of every generic top-level function, keyed by
/// `(module, name)`.
pub(crate) fn generic_signatures(
    project: &ResolvedProject,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
) -> BTreeMap<(Vec<String>, String), GenericSignature> {
    let mut signatures = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Function(function) = &declaration.kind else {
                continue;
            };
            if function.type_parameters.is_empty() {
                continue;
            }
            let nodes: Vec<NodeKey> = function
                .type_parameters
                .iter()
                .map(|parameter| module.key(parameter.id))
                .collect();
            let mentions = |expression: Option<&TypeExpression>| {
                let mut found = BTreeSet::new();
                if let Some(expression) = expression {
                    mentioned_parameters(references, module.id, expression, &nodes, &mut found);
                }
                found
            };
            let bounds = function
                .type_parameters
                .iter()
                .flat_map(|parameter| &parameter.bounds)
                .chain(
                    function
                        .where_clause
                        .iter()
                        .flat_map(|predicate| &predicate.bounds),
                );
            let callbacks = bounds
                .filter_map(|bound| bound.callable.as_ref())
                .map(|callable| {
                    let given = callable
                        .parameters
                        .iter()
                        .flat_map(|parameter| mentions(Some(parameter)))
                        .collect();
                    (mentions(Some(&callable.result)), given)
                })
                .collect();
            signatures.insert(
                (module.module_path.clone(), function.name.clone()),
                GenericSignature {
                    callbacks,
                    result: mentions(function.result.as_ref()),
                    parameters: function
                        .parameters
                        .iter()
                        .map(|parameter| mentions(parameter.ty.as_ref()))
                        .collect(),
                },
            );
        }
    }
    signatures
}

/// The positions in `nodes` of the type parameters `expression` names.
fn mentioned_parameters(
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    module: ModuleId,
    expression: &TypeExpression,
    nodes: &[NodeKey],
    found: &mut BTreeSet<usize>,
) {
    let key = NodeKey {
        module,
        node: expression.id,
    };
    if let Some(ReferenceTarget::Local { node, .. }) = references.get(&key) {
        if let Some(position) = nodes.iter().position(|candidate| candidate == node) {
            found.insert(position);
        }
    }
    for argument in &expression.arguments {
        mentioned_parameters(references, module, argument, nodes, found);
    }
    if let Some(callable) = &expression.callable {
        for parameter in callable.parameters.iter().chain([&callable.result]) {
            mentioned_parameters(references, module, parameter, nodes, found);
        }
    }
}

pub(crate) fn record_field_map(
    project: &ResolvedProject,
    references: &BTreeMap<NodeKey, ReferenceTarget>,
    aliases: &BTreeMap<NodeKey, Type>,
) -> BTreeMap<SymbolKey, RecordFields> {
    let mut fields = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Type(type_decl) = &declaration.kind else {
                continue;
            };
            let TypeDefinition::Record(record_fields) = &type_decl.definition else {
                continue;
            };
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: type_decl.name.clone(),
                kind: SymbolKind::Type,
            };
            let mapped = record_fields
                .iter()
                .map(|field| {
                    let ty = written_type(project, references, aliases, module.id, &field.ty);
                    (field.name.clone(), ty, field.is_pub)
                })
                .collect();
            let declared = record_fields
                .iter()
                .map(|field| module.source.range(field.span))
                .collect();
            let parameters = type_decl
                .type_parameters
                .iter()
                .map(|parameter| module.key(parameter.id))
                .collect();
            fields.insert(
                key,
                RecordFields {
                    parameters,
                    fields: mapped,
                    declared,
                },
            );
        }
    }
    fields
}

pub(crate) use crate::resolver::destructor_map;

/// Whether parameter `index` of `function` is a borrow: a type that holds
/// a view (`View<P>`, or `Option<View<P>>` by value), or a
/// `this` or `mut this` receiver.
pub(crate) fn is_borrowed_parameter(function: &Function, index: usize) -> bool {
    if index == 0
        && matches!(
            function.declared_receiver(),
            Some(ReceiverMode::Shared | ReceiverMode::Mutable)
        )
    {
        return true;
    }
    function.parameters[index]
        .ty
        .as_ref()
        .is_some_and(holds_reference)
}

/// Whether a written type holds a reference: is one, or has one among its
/// type arguments or tuple elements (`Option<View<P>>`, `(View<P>, i32)`). A
/// callable type's parameters are not values it holds.
pub(crate) fn holds_reference(ty: &crate::ast::TypeExpression) -> bool {
    !ty.references.is_empty()
        || (ty.callable.is_none()
            && (is_view_path(&ty.path) || ty.arguments.iter().any(holds_reference)))
}

/// The prelude's view types: each holds a borrow of what it views, as a
/// reference does (02 §07.02). Their names are reserved (R0017).
pub(crate) const VIEW_TYPES: [&str; 8] = [
    "Row",
    "RowMut",
    "Sequence",
    "Ref",
    "RefMut",
    "MutexGuard",
    "ReadGuard",
    "WriteGuard",
];

fn is_view_path(path: &[String]) -> bool {
    matches!(path, [name] if VIEW_TYPES.contains(&name.as_str()))
}

/// Whether `function` returns a borrow: a reference, or a value that
/// holds one (02 §07.03).
pub(crate) fn returns_borrow(function: &Function) -> bool {
    function
        .result
        .as_ref()
        .is_some_and(holds_reference)
        // A `Box<dyn Fn>` may keep borrows of parameters (02 §06.01 rule 5).
        || returns_boxed_callable(function)
}

/// Whether the function returns a box that may keep borrows: a
/// `Box<dyn Fn(..)>`, or a box in an `Arena` (02 §06.03).
pub(crate) fn returns_boxed_callable(function: &Function) -> bool {
    function.result.as_ref().is_some_and(|ty| {
        ty.references.is_empty()
            && ty.path == ["Box"]
            && (ty
                .arguments
                .first()
                .is_some_and(|argument| argument.callable.is_some())
                || ty
                    .arguments
                    .get(1)
                    .is_some_and(|allocator| allocator.path == ["Arena"]))
    })
}

/// The parameters a function's returned view may view, by index: every
/// borrowed parameter. The ownership pass narrows them to those the body's
/// returns use (02 §06.01.01 rule 1). Empty when the result isn't a view.
pub(crate) fn result_sources(function: &Function) -> Vec<usize> {
    if !returns_borrow(function) {
        return Vec::new();
    }
    (0..function.parameters.len())
        .filter(|index| is_borrowed_parameter(function, *index))
        .collect()
}

/// The result sources of every function, keyed by `(module, name)`, and of
/// every method, keyed by its type and name. A method's index 0 is its
/// receiver when it declares one. A schema signature and its
/// implementation share a key; one with a `from` clause wins.
#[allow(clippy::type_complexity)]
pub(crate) fn declared_result_sources(
    project: &ResolvedProject,
) -> (
    BTreeMap<(Vec<String>, String), Vec<usize>>,
    BTreeMap<(SymbolKey, String), Vec<usize>>,
) {
    let mut functions = BTreeMap::new();
    let mut methods = BTreeMap::new();
    fn insert<K: Ord>(map: &mut BTreeMap<K, Vec<usize>>, key: K, function: &Function) {
        map.entry(key).or_insert_with(|| result_sources(function));
    }
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) => insert(
                    &mut functions,
                    (module.module_path.clone(), function.name.clone()),
                    function,
                ),
                DeclarationKind::Impl(implementation) => {
                    let Some(target) = impl_target(project, module, implementation) else {
                        continue;
                    };
                    for method in &implementation.methods {
                        insert(&mut methods, (target.clone(), method.name.clone()), method);
                    }
                }
                _ => {}
            }
        }
    }
    (functions, methods)
}

/// The type an impl's methods belong to.
pub(crate) fn impl_target(
    project: &ResolvedProject,
    module: &crate::resolver::ResolvedModule,
    implementation: &crate::ast::ImplDeclaration,
) -> Option<SymbolKey> {
    match project
        .reference_index
        .get(&module.key(implementation.target.id))
    {
        Some(ReferenceTarget::Global(key)) => Some(key.clone()),
        _ => None,
    }
}

/// Where a function's result sources are kept: by module path and name,
/// or by type and name for a method.
#[derive(Clone)]
pub(crate) enum SourcesKey {
    Function((Vec<String>, String)),
    Method((SymbolKey, String)),
}

/// The functions whose result's source is inferred from the body (02
/// §06.01.01 rule 1): those with a body that return a view and have a
/// parameter it could view, or return a `Box<dyn Fn>`, which may keep
/// none. A body whose returns are all static text views no parameter.
pub(crate) fn inferred_source_candidates(
    project: &ResolvedProject,
) -> Vec<(
    &crate::resolver::ResolvedModule,
    &Function,
    bool,
    SourcesKey,
)> {
    let wanted = |function: &Function| {
        function.body.is_some()
            && returns_borrow(function)
            && (returns_boxed_callable(function)
                || (0..function.parameters.len())
                    .any(|index| is_borrowed_parameter(function, index)))
    };
    let receiver = |function: &Function| {
        function
            .parameters
            .first()
            .is_some_and(|parameter| parameter.name == "this")
    };
    let mut candidates = Vec::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) if wanted(function) => {
                    candidates.push((
                        module,
                        function,
                        false,
                        SourcesKey::Function((module.module_path.clone(), function.name.clone())),
                    ));
                }
                DeclarationKind::Impl(implementation) => {
                    let Some(target) = impl_target(project, module, implementation) else {
                        continue;
                    };
                    for method in implementation
                        .methods
                        .iter()
                        .filter(|method| wanted(method))
                    {
                        candidates.push((
                            module,
                            method,
                            receiver(method),
                            SourcesKey::Method((target.clone(), method.name.clone())),
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    candidates
}
