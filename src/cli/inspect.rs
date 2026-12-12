//! `struck inspect`. `performance` prints SAI `performance.inspect`'s
//! report (04 §11.04): guaranteed facts, estimates, optimizer
//! remarks and unavailable data, each in its own section, as text or JSON.
//! `graph` prints SAI `symbol.graph` (05 §13.04 "Symbol graph").

use std::path::PathBuf;
use std::process::ExitCode;

use super::{check, project_root, USAGE_ERROR};
use crate::diagnostic::Diagnostic;
use crate::native::PerformanceReport;
use crate::sai::{
    OptimizationLevel, PerformanceInspectParams, PerformanceInspectResult, Sai, SaiCallError,
    SaiRequest, SaiResponse,
};

#[derive(clap::Subcommand)]
pub(super) enum What {
    /// Print the performance report of a native build of the project
    Performance {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// The entry function
        #[arg(long, default_value = "main")]
        entry: String,
        /// The optimization level
        #[arg(long, default_value = "-O0", allow_hyphen_values = true,
              value_parser = ["-O0", "-O2"])]
        level: String,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the symbol graph: a symbol's edges, a module's or the project's
    Graph(super::graph::GraphArgs),
}

/// Why there is no report.
enum Failure {
    Diagnostics(Vec<Diagnostic>),
    Backend(String),
}

pub(super) fn run(what: What) -> ExitCode {
    match what {
        What::Performance {
            root,
            entry,
            level,
            json,
        } => performance(root, entry, level, json),
        What::Graph(arguments) => super::graph::run(arguments),
    }
}

fn performance(root: Option<PathBuf>, entry: String, level: String, json: bool) -> ExitCode {
    let root = match project_root(root, "inspect performance") {
        Ok(root) => root,
        Err(code) => return code,
    };
    if let Err(error) = crate::project::load_project(&root) {
        eprintln!("struck inspect performance: {error}");
        return ExitCode::from(USAGE_ERROR);
    }
    let level = match level.as_str() {
        "-O2" => OptimizationLevel::O2,
        _ => OptimizationLevel::O0,
    };
    let params = PerformanceInspectParams {
        entry: Some(entry),
        level: Some(level),
        function: None,
        sources: None,
        output_budget: None,
        continuation: None,
        expected_snapshot: None,
    };
    let built = match whole(&Sai::newest(&root), params) {
        Ok(result) if result.diagnostics.is_empty() => Ok(PerformanceReport {
            entry: result.entry,
            level: result.level,
            guaranteed: result.guaranteed,
            estimates: result.estimates,
            optimizer: result.optimizer,
            unavailable: result.unavailable,
        }),
        Ok(result) => Err(Failure::Diagnostics(result.diagnostics)),
        Err(SaiCallError::Operation(error)) if error.sai_code == "build.failed" => {
            Err(Failure::Backend(
                error.details["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            ))
        }
        Err(error) => {
            eprintln!(
                "struck inspect performance: {}",
                crate::sai::sai_error(&error)
            );
            return ExitCode::FAILURE;
        }
    };
    match built {
        Ok(report) if json => match serde_json::to_string(&report) {
            Ok(text) => {
                outln!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("struck inspect performance: {error}");
                ExitCode::FAILURE
            }
        },
        Ok(report) => {
            out!("{report}");
            ExitCode::SUCCESS
        }
        Err(failure) if json => {
            let (diagnostics, errors) = match failure {
                Failure::Diagnostics(diagnostics) => (diagnostics, Vec::new()),
                Failure::Backend(message) => (Vec::new(), vec![message]),
            };
            outln!(
                "{}",
                serde_json::json!({ "diagnostics": diagnostics, "errors": errors })
            );
            ExitCode::FAILURE
        }
        Err(Failure::Diagnostics(errors)) => {
            for diagnostic in &errors {
                outln!("{}", check::render(&root, diagnostic));
            }
            outln!("{}", check::summary(&errors));
            ExitCode::FAILURE
        }
        Err(Failure::Backend(message)) => {
            outln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Every page of `performance.inspect`, joined.
fn whole(
    sai: &Sai,
    params: PerformanceInspectParams,
) -> Result<PerformanceInspectResult, SaiCallError> {
    let mut params = params;
    let mut joined: Option<PerformanceInspectResult> = None;
    loop {
        let page = match sai.call(SaiRequest::PerformanceInspect(params.clone()))? {
            SaiResponse::PerformanceInspect(page) => page,
            _ => {
                return Err(SaiCallError::Internal(
                    "SAI answered another method".to_owned(),
                ))
            }
        };
        let next = page.meta.continuation.clone();
        match &mut joined {
            Some(result) => {
                result.diagnostics.extend(page.diagnostics);
                result.guaranteed.extend(page.guaranteed);
                result.estimates.extend(page.estimates);
                result.optimizer.extend(page.optimizer);
                result.unavailable.extend(page.unavailable);
            }
            None => joined = Some(page),
        }
        match next {
            Some(token) => params.continuation = Some(token),
            None => break,
        }
    }
    Ok(joined.expect("one page at least"))
}
