//! The check the stages' tests share: a schema module and a code module
//! in, the diagnostics of the full pipeline out.

use crate::diagnostic::Diagnostic;
use crate::project::load_project;
use crate::resolver::resolve_project;
use crate::test_support::TempProject;

/// Every diagnostic of a project whose modules are `types/main.srd` (left
/// out when `types` is empty) and `src/main.sr`. The project must
/// resolve.
pub(crate) fn check_source(types: &str, source: &str) -> Vec<Diagnostic> {
    check_source_allowing(types, source, "")
}

/// `check_source` for a program whose resolution gives one expected
/// `allowed` code (the name-case rule of a binding the test names on
/// purpose); the other resolution diagnostics still fail the test.
pub(crate) fn check_source_allowing(types: &str, source: &str, allowed: &str) -> Vec<Diagnostic> {
    let project = TempProject::with_files("check", types, source);
    let loaded = load_project(project.path()).unwrap();
    let mut resolved = resolve_project(&loaded);
    assert!(
        resolved.diagnostics.iter().all(|d| d.code == allowed),
        "{:?}",
        resolved.diagnostics
    );
    resolved.diagnostics.clear();
    super::analyze(&mut resolved).diagnostics
}

/// The codes `check_source` gives, in order.
pub(crate) fn check_codes(types: &str, source: &str) -> Vec<String> {
    check_source(types, source)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The codes of `diagnostics`, in order.
pub(crate) fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

/// Whether `diagnostics` has one with `code`.
pub(crate) fn has_code(diagnostics: &[Diagnostic], code: &str) -> bool {
    diagnostics.iter().any(|diagnostic| diagnostic.code == code)
}
