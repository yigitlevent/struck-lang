//! `code.format`: lays out the project's `.sr` and `.srd` files in the
//! canonical style (06 §15.15) and writes them, or with `dry_run`
//! returns the edits for an editor to apply.

use super::*;
use crate::diagnostic::TextEdit;
use crate::format::{format, FormatError};
use crate::source::SourceRange;

pub(crate) fn code_format(
    session: &Session,
    params: CodeFormatParams,
) -> Result<CodeFormatResult, SaiCallError> {
    let project_root = session.root();
    super::handlers::check_requested_root(project_root, params.project_root.as_deref())?;
    let mut project = session.load_project()?;
    let mut sources = params.sources.clone();
    let alone = alone(&params, &mut sources);
    if let Some(overlays) = sources {
        if !params.dry_run {
            return Err(SaiCallError::InvalidParams(
                "`sources` needs `dry_run`: formatting writes files only from the disk's text"
                    .to_owned(),
            ));
        }
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let before = super::helpers::snapshot(&project);
    super::helpers::expect_snapshot(params.expected_snapshot.as_deref(), &before)?;
    if let Some(overlay) = alone {
        return format_alone(session, overlay, before);
    }
    let wanted = match &params.path {
        Some(path) => {
            let normalized = normalize_source_path(path)
                .map_err(|error| SaiCallError::Operation(super::helpers::project_error(error)))?;
            if !project
                .modules
                .iter()
                .any(|module| module.source_path == normalized)
            {
                return Err(SaiCallError::Operation(SaiError::new(
                    "module.not_found",
                    json!({ "path": path }),
                )));
            }
            Some(normalized)
        }
        None => None,
    };
    let mut edits = Vec::new();
    let mut skipped = Vec::new();
    let mut changed = Vec::new();
    for module in &project.modules {
        if wanted
            .as_ref()
            .is_some_and(|path| *path != module.source_path)
        {
            continue;
        }
        let text = module.source.text();
        let reason = match format(&module.source) {
            Ok(formatted) if formatted == text => continue,
            Ok(formatted) => {
                edits.push(TextEdit {
                    range: SourceRange {
                        path: module.source_path.clone(),
                        start_byte: 0,
                        end_byte: text.len() as u32,
                    },
                    replacement: formatted.clone(),
                });
                changed.push((module.source_path.clone(), formatted));
                continue;
            }
            Err(FormatError::Syntax(_)) => "syntax_error",
            Err(FormatError::Mismatch(_)) => "mismatch",
        };
        if wanted.is_some() {
            return Err(SaiCallError::Operation(SaiError::new(
                "format.unavailable",
                json!({ "path": module.source_path, "reason": reason }),
            )));
        }
        skipped.push(FormatSkipped {
            path: module.source_path.clone(),
            reason: reason.to_owned(),
        });
    }
    let snapshot = if params.dry_run || changed.is_empty() {
        before
    } else {
        for (path, text) in &changed {
            fs::write(project_root.join(path), text).map_err(|_| {
                SaiCallError::Operation(SaiError::new(
                    "io.failure",
                    json!({ "operation": "write source", "path": path }),
                ))
            })?;
        }
        super::helpers::snapshot(&session.load_project()?)
    };
    Ok(CodeFormatResult {
        edits,
        skipped,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
        snapshot,
    })
}

/// The overlay that `path` names when `path` is no project source path,
/// taken out of `sources`: with `dry_run` its text is formatted alone
/// (04 §11.03.10), as a layer file of the compiler's prelude is
/// (05 §14.01.06).
fn alone(
    params: &CodeFormatParams,
    sources: &mut Option<Vec<SourceOverlay>>,
) -> Option<SourceOverlay> {
    let path = params.path.as_ref()?;
    let overlays = sources.as_mut()?;
    if !params.dry_run || ModuleSource::new(path, String::new()).is_ok() {
        return None;
    }
    let index = overlays.iter().position(|overlay| overlay.path == *path)?;
    Some(overlays.remove(index))
}

fn format_alone(
    session: &Session,
    overlay: SourceOverlay,
    snapshot: String,
) -> Result<CodeFormatResult, SaiCallError> {
    let source = SourceFile::new(overlay.path.clone(), overlay.source).map_err(|_| {
        SaiCallError::InvalidParams(format!("overlay `{}` is too large", overlay.path))
    })?;
    let text = source.text();
    let mut edits = Vec::new();
    match format(&source) {
        Ok(formatted) if formatted == text => {}
        Ok(formatted) => edits.push(TextEdit {
            range: SourceRange {
                path: overlay.path,
                start_byte: 0,
                end_byte: text.len() as u32,
            },
            replacement: formatted,
        }),
        Err(error) => {
            let reason = match error {
                FormatError::Syntax(_) => "syntax_error",
                FormatError::Mismatch(_) => "mismatch",
            };
            return Err(SaiCallError::Operation(SaiError::new(
                "format.unavailable",
                json!({ "path": overlay.path, "reason": reason }),
            )));
        }
    }
    Ok(CodeFormatResult {
        edits,
        skipped: Vec::new(),
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
        snapshot,
    })
}
