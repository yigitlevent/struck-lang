//! `struck inspect`. `performance` prints
//! `native::performance`'s report: guaranteed facts, estimates, optimizer
//! remarks and unavailable data, each in its own section, as text or JSON.

use std::path::PathBuf;
use std::process::ExitCode;

use super::{check, project_root, USAGE_ERROR};
use crate::diagnostic::{Diagnostic, Severity};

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
}

/// Why there is no report.
enum Failure {
    Diagnostics(Vec<Diagnostic>),
    Backend(String),
}

pub(super) fn run(what: What) -> ExitCode {
    let What::Performance {
        root,
        entry,
        level,
        json,
    } = what;
    let root = match project_root(root, "inspect performance") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let project = match crate::project::load_project(&root) {
        Ok(project) => project,
        Err(error) => {
            eprintln!("struck inspect performance: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let built = {
        let root = root.clone();
        crate::driver::on_large_stack(move || {
            let checked = crate::driver::check_project(project);
            let errors: Vec<Diagnostic> = checked
                .analysis
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .cloned()
                .collect();
            if !errors.is_empty() {
                return Err(Failure::Diagnostics(errors));
            }
            crate::native::performance(&checked, &entry, &level)
                .map_err(|error| Failure::Backend(super::build::native_error(&root, &error)))
        })
    };
    match built {
        Ok(report) if json => match serde_json::to_string(&report) {
            Ok(text) => {
                println!("{text}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("struck inspect performance: {error}");
                ExitCode::FAILURE
            }
        },
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(failure) if json => {
            let (diagnostics, errors) = match failure {
                Failure::Diagnostics(diagnostics) => (diagnostics, Vec::new()),
                Failure::Backend(message) => (Vec::new(), vec![message]),
            };
            println!(
                "{}",
                serde_json::json!({ "diagnostics": diagnostics, "errors": errors })
            );
            ExitCode::FAILURE
        }
        Err(Failure::Diagnostics(errors)) => {
            for diagnostic in &errors {
                println!("{}", check::render(&root, diagnostic));
            }
            println!("{}", check::summary(&errors));
            ExitCode::FAILURE
        }
        Err(Failure::Backend(message)) => {
            println!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
