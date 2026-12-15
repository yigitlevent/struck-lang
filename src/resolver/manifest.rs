//! The project manifest's checks: `struck.json` is
//! validated, a `binary` project must have `main` in `src/main.sr`, and the
//! project uses only the standard-library layers its `stl` enables.

use std::collections::BTreeSet;

use super::{ReferenceTarget, ResolvedModule, ResolvedProject};
use crate::ast::DeclarationKind;
use crate::diagnostic::Diagnostic;
use crate::project::manifest::{parse_manifest, ProjectKind, MANIFEST_FILE};
use crate::project::Project;
use crate::source::SourceRange;

/// Validates the manifest, if there is one, into `output.manifest`.
pub(super) fn check_manifest(
    project: &Project,
    invalid_modules: &BTreeSet<String>,
    output: &mut ResolvedProject,
) {
    let Some(file) = &project.manifest else {
        return;
    };
    let manifest = match parse_manifest(file.text()) {
        Ok(manifest) => manifest,
        Err(diagnostics) => {
            output.diagnostics.extend(diagnostics);
            return;
        }
    };
    let main_unparsed = invalid_modules.contains("src/main.sr");
    if manifest.kind == ProjectKind::Binary && !main_unparsed && !has_main(&output.modules) {
        output.diagnostics.push(Diagnostic::error(
            "M0006",
            "this project is a `binary`, so `src/main.sr` must declare `let main`; add it, or set `\"kind\": \"library\"` in `struck.json`",
            SourceRange {
                path: MANIFEST_FILE.to_owned(),
                start_byte: 0,
                end_byte: u32::from(!file.text().is_empty()),
            },
        ));
    }
    check_asset_files(project, &manifest, output);
    if let Some((line, range)) = &manifest.struck {
        let compiler = crate::project::packages::compiler_line();
        if *line != compiler {
            output.diagnostics.push(Diagnostic::error(
                "M0009",
                format!(
                    "the project is written for the compiler release line {line}, and this compiler ({}) is of the line {compiler}; run a compiler of the line {line}",
                    crate::VERSION
                ),
                range.clone(),
            ));
        }
    }
    output
        .diagnostics
        .extend(project.packages.diagnostics.iter().cloned());
    output.manifest = Some(manifest);
}

/// M0008 for each asset whose path names no file below `assets/`. Only
/// the file's metadata is read, never its bytes.
fn check_asset_files(
    project: &Project,
    manifest: &crate::project::manifest::Manifest,
    output: &mut ResolvedProject,
) {
    let folder = project.root.join(crate::project::manifest::ASSETS_FOLDER);
    for asset in &manifest.assets {
        if folder.join(&asset.path).is_file() {
            continue;
        }
        output.diagnostics.push(Diagnostic::error(
            "M0008",
            format!(
                "the asset `{}` names `{}/{}`, which isn't a file; add the file, or fix the path",
                asset.name,
                crate::project::manifest::ASSETS_FOLDER,
                asset.path
            ),
            asset.range.clone(),
        ));
    }
}

/// Whether `src/main.sr` declares a top-level function `main`.
fn has_main(modules: &[ResolvedModule]) -> bool {
    modules
        .iter()
        .filter(|module| module.source_path == "src/main.sr")
        .flat_map(|module| &module.ast.declarations)
        .any(|declaration| {
            matches!(&declaration.kind, DeclarationKind::Function(function) if function.name == "main")
        })
}

/// M0007 for each use of a prelude name whose layer the manifest's
/// `stl` leaves out. A project without a manifest has every layer.
pub(super) fn check_layers(output: &mut ResolvedProject) {
    let Some(manifest) = &output.manifest else {
        return;
    };
    let prelude = [crate::project::PRELUDE_MODULE.to_owned()];
    let mut diagnostics = Vec::new();
    for reference in &output.references {
        let ReferenceTarget::Global(key) = &reference.target else {
            continue;
        };
        if key.module != prelude || reference.range.path.starts_with('<') {
            continue;
        }
        // A method's key is `Type.method`; its layer is its type's.
        let owner = key
            .split_member()
            .map_or(key.name.as_str(), |(owner, _)| owner);
        let Some(layer) = crate::project::layer_of(owner) else {
            continue;
        };
        if manifest.stl.contains(&layer) {
            continue;
        }
        let message = crate::project::layer_message(owner, layer);
        // A string literal with parts names `String` once per piece, all
        // at the literal (06 §15.09): one report.
        if diagnostics.iter().any(|diagnostic: &Diagnostic| {
            diagnostic.primary == reference.range && diagnostic.message == message
        }) {
            continue;
        }
        diagnostics.push(Diagnostic::error("M0007", message, reference.range.clone()));
    }
    // A `parallel for` runs on the workers (03 §10.02).
    if !manifest
        .stl
        .contains(&crate::project::manifest::StlLayer::Concurrent)
    {
        for module in output
            .modules
            .iter()
            .filter(|module| module.module_path != prelude)
        {
            let mut loops = ParallelLoops(Vec::new());
            for declaration in &module.ast.declarations {
                use crate::ast::Visitor;
                match &declaration.kind {
                    DeclarationKind::Function(function) => loops.visit_function(function),
                    DeclarationKind::Impl(implementation) => {
                        implementation
                            .methods
                            .iter()
                            .for_each(|method| loops.visit_function(method));
                    }
                    DeclarationKind::Trait(declaration) => {
                        declaration
                            .methods
                            .iter()
                            .for_each(|method| loops.visit_function(method));
                    }
                    _ => {}
                }
            }
            for span in loops.0 {
                diagnostics.push(Diagnostic::error(
                    "M0007",
                    "`parallel for` is in the standard library's `concurrent` layer, which `struck.json` doesn't enable; add \"concurrent\" to its `stl`",
                    module.source.range(crate::source::Span {
                        start: span.start,
                        end: span.start + "parallel".len() as u32,
                    }),
                ));
            }
        }
    }
    // A layer left out is not loaded (02 §08.02), so its names don't
    // resolve: the unknown name is M0007 too.
    for diagnostic in &mut output.diagnostics {
        if !matches!(diagnostic.code.as_str(), "R0005" | "R0007") {
            continue;
        }
        let Some(name) = named(&output.modules, &diagnostic.primary) else {
            continue;
        };
        let Some(layer) = crate::project::layer_of(name) else {
            continue;
        };
        if manifest.stl.contains(&layer) {
            continue;
        }
        *diagnostic = Diagnostic::error(
            "M0007",
            crate::project::layer_message(name, layer),
            diagnostic.primary.clone(),
        );
    }
    output.diagnostics.extend(diagnostics);
}

/// The name a diagnostic's range starts with, in a module's source.
fn named<'a>(modules: &'a [ResolvedModule], range: &SourceRange) -> Option<&'a str> {
    let module = modules
        .iter()
        .find(|module| module.source_path == range.path)?;
    let text = module
        .source
        .text()
        .get(range.start_byte as usize..range.end_byte as usize)?;
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    (end > 0).then(|| &text[..end])
}

/// The span of each `parallel for` in a module.
struct ParallelLoops(Vec<crate::source::Span>);

impl<'ast> crate::ast::Visitor<'ast> for ParallelLoops {
    fn visit_statement(&mut self, statement: &'ast crate::ast::Statement) {
        if let crate::ast::Statement::ForEach {
            parallel: true,
            span,
            ..
        } = statement
        {
            self.0.push(*span);
        }
        crate::ast::walk_statement(self, statement);
    }
}
