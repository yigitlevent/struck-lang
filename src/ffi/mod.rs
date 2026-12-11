//! Extern/FFI validation for the single supported ABI, `"C"`.
//!
//! Runs after type checking and ownership analysis. Per `extern` block it
//! validates the ABI string (A0002), `@link_name` overrides (A0001), and the
//! C mapping of every item: scalars cross by value, records only as
//! references to a `@repr(C)` layout, `str` parameters as pointer-plus-length
//! but never as results (A0001/B0001), and parameter types must be
//! annotated (T0001). Every `export` item must match a source declaration
//! (R0005/T0002/T0013). A whole-program walk rejects foreign calls and
//! foreign data reads outside an `unsafe` block (U0001) and rejects
//! direct foreign calls and foreign data access in destructors (O0008).
//! Destructors may use `unsafe { ... }` blocks for raw/foreign teardown,
//! carrying the contract that teardown does not panic, allocate, or block.

use crate::ast::{
    DeclarationKind, Expression, ExpressionKind, ExternData, ExternDirection, ExternFunction,
    ExternItem, Function, ReceiverMode, Statement, TypeExpression,
};
use crate::diagnostic::Diagnostic;
use crate::layout::{primitive_type, type_name, RecordEntry, TypeTable};
use crate::resolver::{
    NodeKey, ReferenceTarget, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind,
};
use crate::source::Span;
use crate::typecheck::{Type, TypeCheckOutput};
use std::collections::{BTreeMap, BTreeSet};

/// Every `extern` declaration and foreign use of a project, for the
/// default target.
#[must_use]
pub fn validate_ffi(project: &ResolvedProject, checked: &TypeCheckOutput) -> Vec<Diagnostic> {
    validate_ffi_for(project, checked, crate::layout::default_target())
}

/// Every `extern` declaration and foreign use of a project, for `target`:
/// an `extern` names one of its C ABIs.
#[must_use]
pub fn validate_ffi_for(
    project: &ResolvedProject,
    checked: &TypeCheckOutput,
    target: &crate::layout::Target,
) -> Vec<Diagnostic> {
    let references = &project.reference_index;
    let layout = crate::layout::type_table(project, checked);
    let foreign = foreign_import_symbols(project);
    let mut diagnostics = Vec::new();

    for module in &project.modules {
        if checked.broken.file(&module.source_path) {
            continue;
        }
        for declaration in &module.ast.declarations {
            let DeclarationKind::Extern(extern_decl) = &declaration.kind else {
                continue;
            };
            check_extern_declaration(
                module,
                target,
                extern_decl,
                references,
                &layout,
                checked,
                &mut diagnostics,
            );
        }
        check_bodies(module, references, &foreign, &mut diagnostics);
    }

    // What an error switched off (04 §11.01): nothing is said of a
    // function the checker couldn't type.
    diagnostics.retain(|diagnostic| {
        !checked
            .broken
            .at(&diagnostic.primary.path, diagnostic.primary.start_byte)
    });
    crate::diagnostic::sort_diagnostics(&mut diagnostics);
    diagnostics
}

/// Imported foreign symbols: the only names that may appear in Struck code
/// and trigger the unsafe-boundary checks. Export items mark source
/// declarations, so they are not themselves foreign to Struck.
struct ForeignImports {
    functions: BTreeSet<SymbolKey>,
    data: BTreeSet<SymbolKey>,
}

fn foreign_import_symbols(project: &ResolvedProject) -> ForeignImports {
    let mut foreign = ForeignImports {
        functions: BTreeSet::new(),
        data: BTreeSet::new(),
    };
    for module in &project.modules {
        for declaration in &module.ast.declarations {
            let DeclarationKind::Extern(extern_decl) = &declaration.kind else {
                continue;
            };
            for item in &extern_decl.items {
                match item {
                    ExternItem::Function(function)
                        if function.direction == ExternDirection::Import =>
                    {
                        foreign.functions.insert(SymbolKey {
                            module: module.module_path.clone(),
                            name: function.name.clone(),
                            kind: SymbolKind::Function,
                        });
                    }
                    ExternItem::Data(data) if data.direction == ExternDirection::Import => {
                        foreign.data.insert(SymbolKey {
                            module: module.module_path.clone(),
                            name: data.name.clone(),
                            kind: SymbolKind::Value,
                        });
                    }
                    _ => {}
                }
            }
        }
    }
    foreign
}

mod bodies;
mod checkers;
mod rules;

use bodies::check_bodies;
use checkers::check_extern_declaration;

#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod tests;
