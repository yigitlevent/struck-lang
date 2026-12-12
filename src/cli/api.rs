//! `struck api diff`: SAI `change.analyze` between two states of the
//! project, each change with its compatibility rule (05 §13.07
//! "Compatibility"). Exits 0 when the API is compatible, 1 when a change
//! breaks it, 2 on a usage error or a base it can't read.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use super::{project_root, USAGE_ERROR};
use crate::sai::{
    ChangeAnalyzeParams, ChangeAnalyzeResult, ChangeBase, Sai, SaiRequest, SaiResponse,
};

#[derive(clap::Subcommand)]
pub(super) enum What {
    /// Print what changed between two states of the project and whether
    /// each change breaks its API
    Diff(DiffArgs),
}

#[derive(clap::Args)]
pub(super) struct DiffArgs {
    /// `base..head`, two git revisions; `base` alone compares it with the
    /// files on disk
    #[arg(conflicts_with = "base_root")]
    range: Option<String>,
    /// The project root; the working directory by default
    #[arg(long)]
    root: Option<PathBuf>,
    /// Compare with the project in this folder instead of a revision
    #[arg(long)]
    base_root: Option<PathBuf>,
    /// Print the SAI `change.analyze` result as JSON
    #[arg(long)]
    json: bool,
}

pub(super) fn run(what: What) -> ExitCode {
    match what {
        What::Diff(arguments) => diff(arguments),
    }
}

fn diff(arguments: DiffArgs) -> ExitCode {
    let root = match project_root(arguments.root.clone(), "api diff") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let root = root.canonicalize().unwrap_or(root);
    let mut copies = Vec::new();
    let states = match (&arguments.range, &arguments.base_root) {
        (Some(range), None) => {
            let (base, head) = match range.split_once("..") {
                Some((base, head)) => (base, (!head.is_empty()).then_some(head)),
                None => (range.as_str(), None),
            };
            let base_copy = match revision(&root, base) {
                Ok(copy) => copy,
                Err(error) => return usage(&error),
            };
            copies.push(base_copy.clone());
            let head_root = match head {
                Some(head) => match revision(&root, head) {
                    Ok(copy) => {
                        copies.push(copy.clone());
                        copy
                    }
                    Err(error) => {
                        remove(&copies);
                        return usage(&error);
                    }
                },
                None => root.clone(),
            };
            (base_copy, head_root)
        }
        (None, Some(base_root)) => {
            if !base_root.is_dir() {
                return usage(&format!(
                    "the base root `{}` is not a directory",
                    base_root.display()
                ));
            }
            let base_root = base_root.canonicalize().unwrap_or(base_root.clone());
            (base_root, root.clone())
        }
        _ => return usage("give a revision range (`main..feature`) or `--base-root`"),
    };
    let (base, head) = states;
    let result = whole(&Sai::newest(&head), &base);
    remove(&copies);
    let result = match result {
        Ok(result) => result,
        Err(error) => return usage(&error),
    };
    if arguments.json {
        match serde_json::to_string(&result) {
            Ok(text) => outln!("{text}"),
            Err(error) => return usage(&error.to_string()),
        }
    } else {
        out!("{}", render(&result));
    }
    if result.api_compatible {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!("struck api diff: {message}");
    ExitCode::from(USAGE_ERROR)
}

pub(super) fn remove(copies: &[PathBuf]) {
    for copy in copies {
        let _ = std::fs::remove_dir_all(copy);
    }
}

/// A copy of the project at `root` as the git revision `name` has it, in a
/// new temporary folder.
pub(super) fn revision(root: &Path, name: &str) -> Result<PathBuf, String> {
    let git = |arguments: &[&str]| -> Result<Vec<u8>, String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(arguments)
            .output()
            .map_err(|error| format!("can't run `git`: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "`git {}` failed: {}",
                arguments.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(output.stdout)
    };
    // Paths are listed relative to `root`, and only those under it.
    let listed = git(&["ls-tree", "-r", "--name-only", "-z", name])?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let copy = std::env::temp_dir().join(format!(
        "struck-api-{}-{stamp}-{}",
        std::process::id(),
        name.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
    ));
    let written = (|| {
        std::fs::create_dir_all(&copy).map_err(|error| error.to_string())?;
        for path in listed
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
        {
            let path = String::from_utf8_lossy(path).into_owned();
            let bytes = git(&["show", &format!("{name}:./{path}")])?;
            let target = copy.join(&path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&target, bytes).map_err(|error| error.to_string())?;
        }
        Ok::<(), String>(())
    })();
    match written {
        Ok(()) => Ok(copy),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&copy);
            Err(error)
        }
    }
}

/// Every page of `change.analyze` against `base`, joined.
fn whole(sai: &Sai, base: &Path) -> Result<ChangeAnalyzeResult, String> {
    let mut params = ChangeAnalyzeParams {
        base: Some(ChangeBase {
            root: Some(base.to_string_lossy().into_owned()),
            sources: None,
        }),
        symbols: None,
        sources: None,
        target: None,
        output_budget: None,
        continuation: None,
        expected_snapshot: None,
    };
    let mut joined: Option<ChangeAnalyzeResult> = None;
    loop {
        let page = match sai.call(SaiRequest::ChangeAnalyze(params.clone())) {
            Ok(SaiResponse::ChangeAnalyze(page)) => page,
            Ok(_) => return Err("SAI answered another method".to_owned()),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let next = page.meta.continuation.clone();
        match &mut joined {
            Some(result) => {
                result.base_diagnostics.extend(page.base_diagnostics);
                result.diagnostics.extend(page.diagnostics);
                result.changes.extend(page.changes);
                result.impact.extend(page.impact);
            }
            None => joined = Some(page),
        }
        match next {
            Some(token) => params.continuation = Some(token),
            None => break,
        }
    }
    let mut result = joined.ok_or("SAI gave no page")?;
    result.meta.truncated = false;
    result.meta.continuation = None;
    Ok(result)
}

/// One line per change, then the verdict.
fn render(result: &ChangeAnalyzeResult) -> String {
    let mut text = String::new();
    for change in &result.changes {
        let kind = serde_json::to_value(change.change)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        text.push_str(&format!(
            "{} {}:{} {kind} ({})\n",
            if change.breaking {
                "breaking  "
            } else {
                "compatible"
            },
            change.symbol.module,
            change.symbol.name,
            change.rule
        ));
    }
    if !result.base_diagnostics.is_empty() {
        text.push_str(&format!(
            "note: the base has {} errors; what they hide is not compared\n",
            result.base_diagnostics.len()
        ));
    }
    if !result.diagnostics.is_empty() {
        text.push_str(&format!(
            "note: the project has {} errors; what they hide is not compared\n",
            result.diagnostics.len()
        ));
    }
    let breaking = result
        .changes
        .iter()
        .filter(|change| change.breaking)
        .count();
    text.push_str(&format!(
        "{} changes, {breaking} breaking: the API is {}\n",
        result.changes.len(),
        if result.api_compatible {
            "compatible"
        } else {
            "broken"
        }
    ));
    text
}
