//! The nesting limit (06 §15.17): a function's blocks may nest 2
//! levels deep without comment; deeper is the warning W0003, and deeper
//! than 4 the error P0027. Each block of an `if`, an `else`, a loop, an
//! `unsafe`, a `match` arm, a lambda or a nested function is one level; a
//! function's own body, a block with no statements (`{ side * side }`), a
//! `match` and `? :` are none.

use crate::ast::{self, Block, DeclarationKind, Function, Module, Visitor};
use crate::diagnostic::{Diagnostic, Severity};
use crate::source::SourceFile;

/// Levels past which a block is the warning W0003.
const NESTING_WARNING: usize = 2;
/// Levels past which a block is the error P0027.
const NESTING_LIMIT: usize = 4;

/// One diagnostic per function of `module` that nests too deeply, at its
/// deepest block.
pub fn nesting_diagnostics(module: &Module, source: &SourceFile) -> Vec<Diagnostic> {
    let mut functions: Vec<&Function> = Vec::new();
    for declaration in &module.declarations {
        match &declaration.kind {
            DeclarationKind::Function(function) => functions.push(function),
            DeclarationKind::Impl(implementation) => functions.extend(&implementation.methods),
            _ => {}
        }
    }
    functions
        .into_iter()
        .filter_map(|function| {
            let body = function.body.as_ref()?;
            let mut depth = Depth::default();
            ast::walk_block(&mut depth, body);
            let (levels, block) = depth.deepest?;
            if levels <= NESTING_WARNING {
                return None;
            }
            let range = source.range(block);
            let name = &function.name;
            Some(if levels > NESTING_LIMIT {
                Diagnostic::error(
                    "P0027",
                    format!(
                        "this block is nested {levels} levels deep in `{name}`, past the limit of {NESTING_LIMIT}; move the inner part into a function, or return early"
                    ),
                    range,
                )
            } else {
                let mut diagnostic = Diagnostic::error(
                    "W0003",
                    format!(
                        "this block is nested {levels} levels deep in `{name}`; past {NESTING_WARNING}, move the inner part into a function, or return early"
                    ),
                    range,
                );
                diagnostic.severity = Severity::Warning;
                diagnostic
            })
        })
        .collect()
}

/// The current level and the first deepest block.
#[derive(Default)]
struct Depth {
    level: usize,
    deepest: Option<(usize, crate::source::Span)>,
}

impl<'ast> Visitor<'ast> for Depth {
    fn visit_block(&mut self, block: &'ast Block) {
        // A block that holds only a value nests nothing.
        let level = usize::from(!block.statements.is_empty());
        self.level += level;
        if self.deepest.is_none_or(|(levels, _)| self.level > levels) {
            self.deepest = Some((self.level, block.span));
        }
        ast::walk_block(self, block);
        self.level -= level;
    }
}
