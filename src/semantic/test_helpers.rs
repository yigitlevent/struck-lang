use super::*;

use crate::driver::analyze;
use crate::project::{ModuleSource, Project};
use crate::resolver::resolve_project;
use crate::semantic::build_semantic_model;
/// The semantic model of a schema module and a code module.
pub(crate) fn checked_model(types: &str, code: &str) -> SemanticModel {
    let mut modules = Vec::new();
    if !types.is_empty() {
        modules.push(ModuleSource::new("types/main.srd", types.to_owned()).unwrap());
    }
    modules.push(ModuleSource::new("src/main.sr", code.to_owned()).unwrap());
    let project = Project {
        packages: Default::default(),
        prelude: Default::default(),
        manifest: None,
        root: std::path::PathBuf::new(),
        modules,
    };
    let mut resolved = resolve_project(&project);
    let analysis = analyze(&mut resolved);
    build_semantic_model(&resolved, analysis.checked())
}
