use super::*;
use crate::driver::analyze;
use crate::project::{ModuleSource, Project};
use crate::resolver::resolve_project;
use std::path::PathBuf;

/// Runs the full pipeline (parse, resolve, type-check, ownership, FFI) on a
/// schema module and a code module and returns every diagnostic reported.
pub(crate) fn diagnostics(types: &str, code: &str) -> Vec<Diagnostic> {
    let mut modules = Vec::new();
    if !types.is_empty() {
        modules.push(ModuleSource::new("types/main.srd", types.to_owned()).unwrap());
    }
    modules.push(ModuleSource::new("src/main.sr", code.to_owned()).unwrap());
    let project = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: PathBuf::new(),
        modules,
    };
    let mut resolved = resolve_project(&project);
    analyze(&mut resolved).diagnostics
}

pub(crate) fn by_code<'a>(all: &'a [Diagnostic], code: &str) -> Vec<&'a Diagnostic> {
    all.iter()
        .filter(|diagnostic| diagnostic.code == code)
        .collect()
}

/// The FFI diagnostics of a code module checked for `target`.
pub(crate) fn ffi_diagnostics_for(code: &str, target: &crate::layout::Target) -> Vec<Diagnostic> {
    let project = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: PathBuf::new(),
        modules: vec![ModuleSource::new("src/main.sr", code.to_owned()).unwrap()],
    };
    let resolved = resolve_project(&project);
    let types = crate::typecheck::check_types(&resolved);
    validate_ffi_for(&resolved, &types, target)
}
