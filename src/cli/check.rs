//! `struck check`: SAI `code.check` on the project.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Value};

use super::{project_root, sai_error, USAGE_ERROR};
use crate::diagnostic::{render_human, Diagnostic, Severity};
use crate::sai::{CodeCheckResult, Sai};
use crate::source::{SourceFile, SourceMap};

pub(super) fn run(root: Option<PathBuf>, as_json: bool, format: bool) -> ExitCode {
    let root = match project_root(root, "check") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let sai = Sai::new(&root);
    let unformatted = if format {
        let absolute = match super::fmt::absolute(root.clone(), "check") {
            Ok(absolute) => absolute,
            Err(code) => return code,
        };
        match super::fmt::unformatted(&Sai::new(absolute)) {
            Ok(paths) => paths,
            Err(error) => return fail(&error),
        }
    } else {
        Vec::new()
    };
    if as_json {
        return match sai.dispatch("code.check", json!({})) {
            Ok(mut result) => {
                if format {
                    result["format"] = json!(unformatted);
                }
                outln!("{result}");
                let errors = result["diagnostics"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|d| d["severity"] == "error"));
                ExitCode::from(u8::from(errors || !unformatted.is_empty()))
            }
            Err(error) => fail(&error),
        };
    }
    let (diagnostics, tests_left) = match all_diagnostics(&sai) {
        Ok(found) => found,
        Err(error) => return fail(&error),
    };
    for diagnostic in &diagnostics {
        outln!("{}", render(&root, diagnostic));
    }
    for path in &unformatted {
        outln!("{path}: not formatted");
    }
    outln!("{}", summary(&diagnostics));
    if tests_left > 0 {
        let tests = if tests_left == 1 { "test" } else { "tests" };
        outln!("{tests_left} {tests} left to `struck test`");
    }
    let errors = diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error);
    ExitCode::from(u8::from(errors || !unformatted.is_empty()))
}

fn fail(error: &crate::sai::SaiCallError) -> ExitCode {
    eprintln!("struck check: {}", sai_error(error));
    ExitCode::from(USAGE_ERROR)
}

/// Every diagnostic, following `code.check`'s continuations past its
/// output budget, and the pure tests left to `struck test`.
fn all_diagnostics(sai: &Sai) -> Result<(Vec<Diagnostic>, usize), crate::sai::SaiCallError> {
    let mut diagnostics = Vec::new();
    let mut continuation = Value::Null;
    loop {
        let value = sai.dispatch("code.check", json!({ "continuation": continuation }))?;
        let result: CodeCheckResult = serde_json::from_value(value)
            .map_err(|error| crate::sai::SaiCallError::Internal(error.to_string()))?;
        diagnostics.extend(result.diagnostics);
        match result.meta.continuation {
            Some(next) if result.meta.truncated => continuation = Value::String(next),
            _ => return Ok((diagnostics, result.tests_left)),
        }
    }
}

/// The diagnostic as `diagnostic::render_human` writes it, from the files
/// on disk; when a file can't be read, its location is `path@byte`.
pub(super) fn render(root: &Path, diagnostic: &Diagnostic) -> String {
    let mut sources = SourceMap::default();
    for range in std::iter::once(&diagnostic.primary)
        .chain(diagnostic.related.iter().map(|related| &related.range))
    {
        if sources.get(&range.path).is_none() {
            // A prelude place reads the prelude's text, whose positions
            // every set of layers keeps (02 §08.02).
            let text = match crate::project::prelude_text(&range.path) {
                Some(text) => Some(text.to_owned()),
                None => std::fs::read_to_string(root.join(&range.path)).ok(),
            };
            if let Some(file) = text.and_then(|text| SourceFile::new(range.path.clone(), text).ok())
            {
                let _ = sources.insert(file);
            }
        }
    }
    // A related place that still can't be read is left out.
    let readable = |range: &crate::source::SourceRange| sources.slice(range).is_some();
    let mut shown = diagnostic.clone();
    if readable(&shown.primary) {
        shown.related.retain(|related| readable(&related.range));
    }
    render_human(&shown, &sources).unwrap_or_else(|_| {
        let severity = match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        };
        let at =
            |range: &crate::source::SourceRange| format!("{}@{}", range.path, range.start_byte);
        // A diagnostic about the command line (`struck build --target`)
        // has no file.
        let place = if diagnostic.primary.path.is_empty() {
            String::new()
        } else {
            format!("{}: ", at(&diagnostic.primary))
        };
        let mut text = format!(
            "{place}{severity}[{}]: {}",
            diagnostic.code, diagnostic.message
        );
        for related in &diagnostic.related {
            text.push_str(&format!(
                "\n  = {}: {}",
                at(&related.range),
                related.message
            ));
        }
        text
    })
}

/// `no errors`, or `N errors`, with the warnings counted when there are any.
pub(super) fn summary(diagnostics: &[Diagnostic]) -> String {
    let count = |severity: Severity| {
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    };
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let errors = match count(Severity::Error) {
        0 => "no errors".to_owned(),
        n => plural(n, "error"),
    };
    match count(Severity::Warning) {
        0 => errors,
        n => format!("{errors}, {}", plural(n, "warning")),
    }
}
