//! `struck explain`: SAI `code.explain` for one code.

use std::process::ExitCode;

use serde_json::json;

use super::{sai_error, USAGE_ERROR};
use crate::sai::{CodeExplainResult, Sai, SaiCallError};

pub(super) fn run(code: &str, as_json: bool) -> ExitCode {
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("struck explain: can't read the working directory: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let sai = Sai::new(root);
    let shown = if as_json {
        sai.dispatch("code.explain", json!({ "diagnostic_code": code }))
            .map(|result| result.to_string())
    } else {
        explanation(&sai, code)
    };
    match shown {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(SaiCallError::Operation(error)) if error.sai_code == "diagnostic.not_found" => {
            eprintln!(
                "struck explain: `{code}` isn't a diagnostic code in the catalog; codes look like `O0008`"
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("struck explain: {}", sai_error(&error));
            ExitCode::from(USAGE_ERROR)
        }
    }
}

/// `CODE: summary`, the rule, the cause, then the repairs if any.
pub(super) fn explanation(sai: &Sai, code: &str) -> Result<String, SaiCallError> {
    let value = sai.dispatch("code.explain", json!({ "diagnostic_code": code }))?;
    let result: CodeExplainResult =
        serde_json::from_value(value).map_err(|error| SaiCallError::Internal(error.to_string()))?;
    let mut text = format!(
        "{}: {}\nrule: {}\n\n{}",
        result.code, result.summary, result.rule, result.cause
    );
    if !result.repairs.is_empty() {
        text.push_str("\n\nrepairs:");
        for repair in &result.repairs {
            text.push_str(&format!("\n- {}", repair.label));
        }
    }
    Ok(text)
}
