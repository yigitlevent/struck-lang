//! `struck fmt`: SAI `code.format` on the project or on the files named.

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Value};

use super::{project_root, sai_error, USAGE_ERROR};
use crate::sai::{CodeFormatResult, Sai, SaiCallError};

pub(super) fn run(root: Option<PathBuf>, paths: &[String], check: bool) -> ExitCode {
    let root = match project_root(root, "fmt").and_then(|root| absolute(root, "fmt")) {
        Ok(root) => root,
        Err(code) => return code,
    };
    let sai = Sai::new(&root);
    let requests: Vec<Value> = if paths.is_empty() {
        vec![json!({ "dry_run": check })]
    } else {
        paths
            .iter()
            .map(|path| json!({ "path": path, "dry_run": check }))
            .collect()
    };
    let mut failed = false;
    for params in requests {
        let result = match format(&sai, params) {
            Ok(result) => result,
            Err(SaiCallError::Operation(error)) if error.sai_code == "format.unavailable" => {
                eprintln!(
                    "{}: not formatted ({})",
                    error.details["path"].as_str().unwrap_or_default(),
                    reason(error.details["reason"].as_str().unwrap_or_default())
                );
                failed = true;
                continue;
            }
            Err(error) => {
                eprintln!("struck fmt: {}", sai_error(&error));
                return ExitCode::from(USAGE_ERROR);
            }
        };
        for edit in &result.edits {
            if check {
                println!("{}: not formatted", edit.range.path);
                failed = true;
            } else {
                println!("{}", edit.range.path);
            }
        }
        for skipped in &result.skipped {
            eprintln!(
                "{}: not formatted ({})",
                skipped.path,
                reason(&skipped.reason)
            );
            failed = true;
        }
    }
    ExitCode::from(u8::from(failed))
}

/// SAI `code.format` with `params`.
pub(super) fn format(sai: &Sai, params: Value) -> Result<CodeFormatResult, SaiCallError> {
    let value = sai.dispatch("code.format", params)?;
    serde_json::from_value(value).map_err(|error| SaiCallError::Internal(error.to_string()))
}

/// The files of the project at `sai`'s root that are not formatted; a
/// file that doesn't parse is not among them, as its diagnostics say why.
pub(super) fn unformatted(sai: &Sai) -> Result<Vec<String>, SaiCallError> {
    let result = format(sai, json!({ "dry_run": true }))?;
    Ok(result
        .edits
        .into_iter()
        .map(|edit| edit.range.path)
        .collect())
}

fn reason(code: &str) -> &str {
    match code {
        "syntax_error" => "it has a syntax error",
        _ => "its layout would change the program; please report it",
    }
}

/// `root` made absolute, as SAI takes it.
pub(super) fn absolute(root: PathBuf, command: &str) -> Result<PathBuf, ExitCode> {
    std::path::absolute(&root).map_err(|error| {
        eprintln!(
            "struck {command}: can't resolve `{}`: {error}",
            root.display()
        );
        ExitCode::from(USAGE_ERROR)
    })
}
