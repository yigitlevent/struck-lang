//! What an error switches off (04 §11.01): the code the later passes
//! (ownership, effects, FFI) skip, because what they would report about it
//! is not certain.
//!
//! - A function is skipped when an error lies inside it, or when the
//!   checker could not type something in it: an expression there has the
//!   error type, as a call of a function with a broken signature does. (A
//!   range `a..b` has no type of its own and does not count.)
//! - A file is skipped whole when it has a lexer or parse error (its tree
//!   is incomplete) or an error outside every function (a global, an
//!   import, a declaration: any function of the file may use it).
//!
//! A function here is a top-level function or a method; its nested
//! functions and lambdas are part of it.

use super::{Type, TypedExpression};
use crate::ast::DeclarationKind;
use crate::diagnostic::{Diagnostic, Severity};
use crate::resolver::{NodeKey, ResolvedProject};
use std::collections::{BTreeMap, BTreeSet};

/// The code the passes after the type checker skip.
#[derive(Clone, Debug, Default)]
pub struct Broken {
    /// Files skipped whole.
    files: BTreeSet<String>,
    /// Each file's skipped functions, as byte ranges, sorted.
    functions: BTreeMap<String, Vec<(u32, u32)>>,
}

impl Broken {
    /// Whether every function of the file at `path` is skipped.
    #[must_use]
    pub fn file(&self, path: &str) -> bool {
        self.files.contains(path)
    }

    /// Whether the code at byte `offset` of the file at `path` is skipped:
    /// its file is, or the function it is in.
    #[must_use]
    pub fn at(&self, path: &str, offset: u32) -> bool {
        self.file(path)
            || self
                .functions
                .get(path)
                .is_some_and(|spans| containing(spans, offset).is_some())
    }

    /// Finds the broken code of `project` from the resolver's and the
    /// checker's diagnostics and the types the checker gave.
    pub(super) fn find(
        project: &ResolvedProject,
        diagnostics: &[Diagnostic],
        expressions: &[TypedExpression],
        ranges: &BTreeSet<NodeKey>,
    ) -> Self {
        // Every function's range, by file.
        let mut spans: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
        for module in &project.modules {
            let found = spans.entry(module.source_path.as_str()).or_default();
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Function(function) => {
                        found.push((function.span.start, function.span.end));
                    }
                    DeclarationKind::Impl(implementation) => found.extend(
                        implementation
                            .methods
                            .iter()
                            .map(|method| (method.span.start, method.span.end)),
                    ),
                    _ => {}
                }
            }
            found.sort_unstable();
        }
        let mut broken = Broken::default();
        let mark = |broken: &mut Broken, path: &str, offset: u32, whole_file: bool| match spans
            .get(path)
            .and_then(|spans| containing(spans, offset))
        {
            Some(span) => {
                broken
                    .functions
                    .entry(path.to_owned())
                    .or_default()
                    .push(span);
            }
            None if whole_file => {
                broken.files.insert(path.to_owned());
            }
            None => {}
        };
        for diagnostic in project.diagnostics.iter().chain(diagnostics) {
            if diagnostic.severity != Severity::Error {
                continue;
            }
            let path = diagnostic.primary.path.as_str();
            if diagnostic.code.starts_with('L') || diagnostic.code.starts_with('P') {
                broken.files.insert(path.to_owned());
            } else if diagnostic.code.starts_with('O') {
                // An ownership rule the types decide (O0010 out of a view)
                // leaves the rest of the function to the ownership pass,
                // so its other errors show too (04 §11.01 "What an error
                // switches off").
            } else {
                mark(&mut broken, path, diagnostic.primary.start_byte, true);
            }
        }
        for expression in expressions {
            if contains_error(&expression.ty) && !ranges.contains(&expression.node) {
                let range = &expression.range;
                mark(&mut broken, &range.path, range.start_byte, false);
            }
        }
        for spans in broken.functions.values_mut() {
            spans.sort_unstable();
            spans.dedup();
        }
        broken
    }
}

/// The range of `spans` (sorted, not overlapping) that holds `offset`.
fn containing(spans: &[(u32, u32)], offset: u32) -> Option<(u32, u32)> {
    let after = spans.partition_point(|(start, _)| *start <= offset);
    let span = *spans.get(after.checked_sub(1)?)?;
    (offset < span.1).then_some(span)
}

/// Whether `ty` has the error type in it.
pub(super) fn contains_error(ty: &Type) -> bool {
    match ty {
        Type::Error => true,
        Type::Function(parameters, result)
        | Type::Closure {
            parameters, result, ..
        }
        | Type::DynamicFunction {
            parameters, result, ..
        } => parameters.iter().any(contains_error) || contains_error(result),
        Type::Reference { target, .. } => contains_error(target),
        Type::Named(_, arguments) | Type::Tuple(arguments) => arguments.iter().any(contains_error),
        Type::DynamicTrait { .. } => ty.dynamic_trait_types().into_iter().any(contains_error),
        _ => false,
    }
}
