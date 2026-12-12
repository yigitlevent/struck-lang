//! Aliases that reach themselves (01 §05.08).

use super::{NodeKey, ReferenceTarget, ResolvedProject, SymbolKey, SymbolKind};
use crate::ast::{DeclarationKind, TypeDefinition, TypeExpression};
use crate::diagnostic::Diagnostic;
use crate::source::Span;
use std::collections::BTreeMap;

/// Reports each cycle of aliases once, on the first alias of the cycle in
/// declaration order (R0029): an alias that names itself, directly or
/// through other aliases, names no type.
pub(super) fn check_alias_cycles(output: &mut ResolvedProject) {
    // Each alias, in declaration order, with the aliases its type names.
    let mut order = Vec::new();
    let mut edges: BTreeMap<SymbolKey, Vec<SymbolKey>> = BTreeMap::new();
    let mut places: BTreeMap<SymbolKey, (usize, Span)> = BTreeMap::new();
    for (module_index, module) in output.modules.iter().enumerate() {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Type(declaration) = &declaration.kind else {
                continue;
            };
            if !matches!(declaration.definition, TypeDefinition::Alias(_)) {
                continue;
            }
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: declaration.name.clone(),
                kind: SymbolKind::Type,
            };
            order.push(key.clone());
            places.insert(key, (module_index, declaration.span));
        }
    }
    for (module_index, module) in output.modules.iter().enumerate() {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Type(declaration) = &declaration.kind else {
                continue;
            };
            let TypeDefinition::Alias(target) = &declaration.definition else {
                continue;
            };
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: declaration.name.clone(),
                kind: SymbolKind::Type,
            };
            let mut named = Vec::new();
            names(output, module_index, target, &mut named);
            named.retain(|name| places.contains_key(name));
            edges.insert(key, named);
        }
    }
    let mut reported: Vec<SymbolKey> = Vec::new();
    for start in &order {
        if reported.contains(start) {
            continue;
        }
        let Some(path) = cycle_from(start, &edges) else {
            continue;
        };
        reported.extend(path.iter().cloned());
        let (module_index, span) = places[start];
        let written = path
            .iter()
            .chain(std::iter::once(start))
            .map(|key| format!("`{}`", key.name))
            .collect::<Vec<_>>()
            .join(" → ");
        output.diagnostics.push(Diagnostic::error(
            "R0029",
            format!(
                "the alias `{}` names itself ({written}), so it names no type; an alias names another type",
                start.name
            ),
            output.modules[module_index].source.range(span),
        ));
    }
}

/// Reports each impl whose target is an alias (R0030): the impl names the
/// type itself.
pub(super) fn check_alias_impls(output: &mut ResolvedProject) {
    let mut found = Vec::new();
    for module in &output.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let target = &implementation.target;
            let Some(ReferenceTarget::Global(key)) =
                output.reference_index.get(&module.key(target.id))
            else {
                continue;
            };
            let Some(named) = alias_target(output, key) else {
                continue;
            };
            found.push(Diagnostic::error(
                "R0030",
                format!(
                    "`{}` is an alias of `{named}`; an impl names the type itself: `impl {named}`",
                    key.name
                ),
                module.source.range(target.span),
            ));
        }
    }
    output.diagnostics.extend(found);
}

/// The type the alias `key` names, as written, if `key` is an alias.
pub(super) fn alias_target(output: &ResolvedProject, key: &SymbolKey) -> Option<String> {
    // A module's `.srd` and `.sr` files share its path.
    output
        .modules
        .iter()
        .filter(|module| module.module_path == key.module)
        .flat_map(|module| {
            module
                .ast
                .declarations
                .iter()
                .map(move |declaration| (module, declaration))
        })
        .find_map(|(module, declaration)| {
            let DeclarationKind::Type(declaration) = &declaration.kind else {
                return None;
            };
            let TypeDefinition::Alias(target) = &declaration.definition else {
                return None;
            };
            (declaration.name == key.name).then(|| {
                module
                    .source
                    .slice(target.span)
                    .unwrap_or_default()
                    .to_owned()
            })
        })
}

/// The aliases on a path from `start` back to `start`, `start` first, if
/// there is one.
fn cycle_from(
    start: &SymbolKey,
    edges: &BTreeMap<SymbolKey, Vec<SymbolKey>>,
) -> Option<Vec<SymbolKey>> {
    let mut path = vec![start.clone()];
    let mut seen = vec![start.clone()];
    fn walk(
        start: &SymbolKey,
        edges: &BTreeMap<SymbolKey, Vec<SymbolKey>>,
        path: &mut Vec<SymbolKey>,
        seen: &mut Vec<SymbolKey>,
    ) -> bool {
        let last = path.last().expect("the path starts at `start`").clone();
        for next in edges.get(&last).into_iter().flatten() {
            if next == start {
                return true;
            }
            if seen.contains(next) {
                continue;
            }
            seen.push(next.clone());
            path.push(next.clone());
            if walk(start, edges, path, seen) {
                return true;
            }
            path.pop();
        }
        false
    }
    walk(start, edges, &mut path, &mut seen).then_some(path)
}

/// Every type `expression` names, its arguments' included.
fn names(
    output: &ResolvedProject,
    module_index: usize,
    expression: &TypeExpression,
    found: &mut Vec<SymbolKey>,
) {
    let module = &output.modules[module_index];
    let node = NodeKey {
        module: module.id,
        node: expression.id,
    };
    if let Some(ReferenceTarget::Global(key)) = output.reference_index.get(&node) {
        found.push(key.clone());
    }
    for argument in &expression.arguments {
        names(output, module_index, argument, found);
    }
    if let Some(callable) = &expression.callable {
        for parameter in &callable.parameters {
            names(output, module_index, parameter, found);
        }
        names(output, module_index, &callable.result, found);
    }
}
