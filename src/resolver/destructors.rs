//! The types whose values run a destructor: one with a `drop` method.

use crate::ast::DeclarationKind;
use crate::source::SourceRange;
use std::collections::BTreeMap;

use super::{ReferenceTarget, ResolvedProject, SymbolKey};

/// Maps each type with a `drop` method to that method's span.
pub fn destructor_map(project: &ResolvedProject) -> BTreeMap<SymbolKey, SourceRange> {
    let mut destructors = BTreeMap::new();
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Impl(implementation) = &declaration.kind else {
                continue;
            };
            let Some(drop_span) = implementation
                .methods
                .iter()
                .find(|method| method.name == "drop")
                .map(|method| method.span)
            else {
                continue;
            };
            let Some(target) = project
                .references
                .iter()
                .find(|reference| reference.node == module.key(implementation.target.id))
                .and_then(|reference| match &reference.target {
                    ReferenceTarget::Global(key) => Some(key.clone()),
                    _ => None,
                })
            else {
                continue;
            };
            destructors.insert(
                target,
                SourceRange {
                    path: module.source_path.clone(),
                    start_byte: drop_span.start,
                    end_byte: drop_span.end,
                },
            );
        }
    }
    destructors
}
