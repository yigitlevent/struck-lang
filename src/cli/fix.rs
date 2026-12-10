//! `struck fix`: applies each proven repair through SAI `code.fix` (04
//! §11.03.10), round after round, until none is left.

use std::path::PathBuf;
use std::process::ExitCode;

use super::{project_root, USAGE_ERROR};

/// How many times `code.fix` runs at most: a repair whose edits overlap
/// another's waits for the next round.
const FIX_ROUNDS: usize = 8;

pub(super) fn run(root: Option<PathBuf>) -> ExitCode {
    let root = match project_root(root, "fix") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let sai = crate::sai::Sai::new(&root);
    let mut fixed = 0;
    let mut files = std::collections::BTreeSet::new();
    let mut left = 0;
    for _ in 0..FIX_ROUNDS {
        let request = crate::sai::SaiRequest::CodeFix(crate::sai::CodeFixParams {
            project_root: None,
            expected_snapshot: None,
        });
        let result = match sai.call(request) {
            Ok(crate::sai::SaiResponse::CodeFix(result)) => result,
            Ok(_) => return ExitCode::from(USAGE_ERROR),
            Err(error) => {
                eprintln!("struck fix: {error:?}");
                return ExitCode::from(USAGE_ERROR);
            }
        };
        fixed += result.fixed.len();
        files.extend(result.edits.iter().map(|edit| edit.range.path.clone()));
        left = result.diagnostics.len();
        if result.edits.is_empty() {
            break;
        }
    }
    for path in &files {
        println!("{path}: fixed");
    }
    println!("{fixed} fixed, {left} left");
    ExitCode::SUCCESS
}
