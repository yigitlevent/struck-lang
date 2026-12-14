//! The members the pass checks: functions, methods, inherited methods and
//! foreign items.

use crate::ast::{DeclarationKind, Effects, ExternDirection, ExternItem, TypeDefinition};
use crate::ownership::Lookups as Context;
use crate::resolver::{NodeKey, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind};
use crate::typecheck::Type;
use std::collections::BTreeMap;

/// A type's parameters, each with its default, and its field types.
pub(super) type Contents = (Vec<(NodeKey, Option<Type>)>, Vec<Type>);

/// The type parameters and field types of every record and union.
pub(super) fn contents(
    context: &Context,
    project: &ResolvedProject,
) -> BTreeMap<SymbolKey, Contents> {
    let mut found = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Type(declaration) = &declaration.kind else {
                continue;
            };
            let fields: Vec<&crate::ast::TypeExpression> = match &declaration.definition {
                TypeDefinition::Record(fields) => fields.iter().map(|field| &field.ty).collect(),
                TypeDefinition::Union(variants) => variants
                    .iter()
                    .flat_map(|variant| variant.fields.iter().flatten())
                    .map(|field| &field.ty)
                    .collect(),
                TypeDefinition::Nominal(base) => vec![base],
                TypeDefinition::Schema(_) | TypeDefinition::Alias(_) => continue,
            };
            let key = SymbolKey {
                module: module.module_path.clone(),
                name: declaration.name.clone(),
                kind: SymbolKind::Type,
            };
            let parameters = declaration
                .type_parameters
                .iter()
                .map(|parameter| {
                    let default = parameter
                        .default
                        .as_ref()
                        .and_then(|ty| context.written_type(module.id, ty));
                    (module.key(parameter.id), default)
                })
                .collect();
            let types = fields
                .iter()
                .filter_map(|ty| context.written_type(module.id, ty))
                .collect();
            found.insert(key, (parameters, types));
        }
    }
    found
}

/// The imported foreign functions and data of `module`, with their
/// `@effects` (data has none to declare).
pub(super) fn foreign_items(module: &ResolvedModule) -> Vec<(SymbolKey, Option<&Effects>)> {
    let mut items = Vec::new();
    for declaration in &module.ast.declarations {
        let DeclarationKind::Extern(block) = &declaration.kind else {
            continue;
        };
        for item in &block.items {
            let (name, kind, effects) = match item {
                ExternItem::Function(function) if function.direction == ExternDirection::Import => {
                    (
                        &function.name,
                        SymbolKind::Function,
                        function.effects.as_ref(),
                    )
                }
                ExternItem::Data(data) if data.direction == ExternDirection::Import => {
                    (&data.name, SymbolKind::Value, None)
                }
                _ => continue,
            };
            items.push((
                SymbolKey {
                    module: module.module_path.clone(),
                    name: name.clone(),
                    kind,
                },
                effects,
            ));
        }
    }
    items
}
