//! `struck context`: SAI `context.render` with every page joined, as
//! Struck source or SAI's JSON (05 §13.04 "Project context").

use std::path::PathBuf;
use std::process::ExitCode;

use super::graph::{target_of, Target};
use super::{project_root, USAGE_ERROR};
use crate::sai::{
    ChangeBase, ContextFormat, ContextRenderParams, ContextRenderResult, OutputBudget,
    OutputBudgetRequest, Sai, SaiRequest, SaiResponse,
};

#[derive(clap::Args)]
pub(super) struct ContextArgs {
    /// A source file or folder of the project (`src/`)
    path: Option<String>,
    /// The project root; the working directory by default
    #[arg(long)]
    root: Option<PathBuf>,
    /// A symbol's declarations instead (`Player`, `physics:integrate`)
    #[arg(long)]
    symbol: Option<String>,
    /// A module's declarations instead (`physics`)
    #[arg(long)]
    module: Option<String>,
    /// The declarations that changed since this git revision (`HEAD` when
    /// no revision is given), compared with the files on disk
    #[arg(long, num_args = 0..=1, default_missing_value = "HEAD")]
    changed: Option<String>,
    /// Print the SAI `context.render` result as JSON
    #[arg(long)]
    json: bool,
}

pub(super) fn run(arguments: ContextArgs) -> ExitCode {
    let root = match project_root(arguments.root.clone(), "context") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let given = [
        arguments.path.is_some(),
        arguments.symbol.is_some(),
        arguments.module.is_some(),
        arguments.changed.is_some(),
    ];
    if given.iter().filter(|given| **given).count() != 1 {
        return usage("give one of a path, `--symbol`, `--module` and `--changed`");
    }
    let sai = Sai::newest(&root);
    let mut params = ContextRenderParams {
        path: arguments.path.clone(),
        module: arguments.module.clone(),
        format: Some(if arguments.json {
            ContextFormat::Json
        } else {
            ContextFormat::Struck
        }),
        output_budget: Some(OutputBudgetRequest {
            max_bytes: Some(OutputBudget::MAXIMUM.max_bytes),
            max_items: Some(OutputBudget::MAXIMUM.max_items),
        }),
        ..ContextRenderParams::default()
    };
    if let Some(name) = &arguments.symbol {
        match target_of(&sai, &root, name) {
            Ok(Target::Symbol(symbol)) => params.symbol = Some(symbol),
            Ok(_) => return usage(&format!("`{name}` is not a symbol")),
            Err(message) => return usage(&message),
        }
    }
    let mut copy = None;
    if let Some(revision) = &arguments.changed {
        match super::api::revision(&root, revision) {
            Ok(path) => {
                params.base = Some(ChangeBase {
                    root: Some(path.to_string_lossy().into_owned()),
                    sources: None,
                });
                copy = Some(path);
            }
            Err(message) => return usage(&message),
        }
    }
    let result = whole(&sai, params);
    super::api::remove(copy.as_slice());
    let result = match result {
        Ok(result) => result,
        Err(message) => return usage(&message),
    };
    if arguments.json {
        match serde_json::to_string(&result) {
            Ok(text) => outln!("{text}"),
            Err(error) => return usage(&error.to_string()),
        }
    } else {
        out!("{}", render(&result));
    }
    ExitCode::SUCCESS
}

fn usage(message: &str) -> ExitCode {
    eprintln!("struck context: {message}");
    ExitCode::from(USAGE_ERROR)
}

/// Every page of `context.render`, joined.
fn whole(sai: &Sai, params: ContextRenderParams) -> Result<ContextRenderResult, String> {
    let mut params = params;
    let mut joined: Option<ContextRenderResult> = None;
    loop {
        let page = match sai.call(SaiRequest::ContextRender(params.clone())) {
            Ok(SaiResponse::ContextRender(page)) => page,
            Ok(_) => return Err("SAI answered another method".to_owned()),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let next = page.meta.continuation.clone();
        match &mut joined {
            Some(result) => {
                result.items.extend(page.items);
                result.diagnostics.extend(page.diagnostics);
                result.meta = page.meta;
            }
            None => joined = Some(page),
        }
        match next {
            Some(token) => params.continuation = Some(token),
            None => break,
        }
    }
    joined.ok_or_else(|| "no result".to_owned())
}

/// The items as source: each file's path as a comment above its first
/// item, and a blank line between items.
fn render(result: &ContextRenderResult) -> String {
    let mut text = String::new();
    let mut path: Option<&str> = None;
    for item in &result.items {
        if path != Some(item.path.as_str()) {
            if path.is_some() {
                text.push('\n');
            }
            text.push_str(&format!("// {}\n", item.path));
            path = Some(&item.path);
        } else {
            text.push('\n');
        }
        text.push_str(&item.text);
        text.push('\n');
    }
    text
}
