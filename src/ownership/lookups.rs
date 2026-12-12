//! The project-wide lookups the ownership pass and the effects pass share.
//! The driver builds them once, after the type checker, and hands them to
//! both.

use super::setup::{destructor_map, written_type};
use crate::ast::{Expression, NodeId, TypeExpression};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, ResolvedProject, SymbolKey};
use crate::source::SourceRange;
use crate::typecheck::{Type, TypeCheckOutput};
use std::collections::BTreeMap;

pub(crate) struct Lookups<'a> {
    pub(crate) project: &'a ResolvedProject,
    pub(crate) types: &'a TypeCheckOutput,
    pub(crate) references: &'a BTreeMap<NodeKey, ReferenceTarget>,
    pub(crate) expression_types: BTreeMap<NodeKey, Type>,
    /// Types with a destructor mapped to the `drop` method span.
    pub(crate) destructors: BTreeMap<SymbolKey, SourceRange>,
}

impl<'a> Lookups<'a> {
    pub(crate) fn new(project: &'a ResolvedProject, types: &'a TypeCheckOutput) -> Self {
        Self {
            project,
            types,
            references: &project.reference_index,
            expression_types: types
                .expressions
                .iter()
                .map(|expression| (expression.node, expression.ty.clone()))
                .collect(),
            destructors: destructor_map(project),
        }
    }

    /// The file of `module`, for a diagnostic's range.
    pub(crate) fn path(&self, module: ModuleId) -> &'a str {
        &self.project.modules[module.0 as usize].source_path
    }

    /// Whether the passes skip the code at `offset` of `module`: an error
    /// makes what they would say of it uncertain (04 §11.01 "What an
    /// error switches off").
    pub(crate) fn skips(&self, module: ModuleId, offset: u32) -> bool {
        self.types.broken.at(self.path(module), offset)
    }

    /// The project-wide key of `node` in `module`.
    pub(crate) fn key(&self, module: ModuleId, node: NodeId) -> NodeKey {
        NodeKey { module, node }
    }

    /// The type a parameter or field writes (see [`setup::written_type`]).
    pub(crate) fn written_type(
        &self,
        module: ModuleId,
        expression: &TypeExpression,
    ) -> Option<Type> {
        written_type(
            self.project,
            self.references,
            &self.types.alias_expansions,
            module,
            expression,
        )
    }

    pub(crate) fn expression_type(
        &self,
        module: ModuleId,
        expression: &Expression,
    ) -> Option<&Type> {
        self.expression_types.get(&self.key(module, expression.id))
    }
}
