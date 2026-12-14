//! `struck package`: adds, removes, updates and fetches the project's
//! packages (05 §14.01.10). The only commands that use the network.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};

use crate::project::packages::commands::{self, AddRequest, Change, CommandError, Mode};

#[derive(Subcommand)]
pub(crate) enum What {
    /// Add a package from a repository URL, a GitHub folder URL, or a path
    Add {
        /// A repository URL, a GitHub `tree/` or `blob/` URL, or a path to a
        /// package's folder or `struck.json`
        target: String,
        /// The version to take; the newest version tag by default
        #[arg(long, conflicts_with = "commit")]
        version: Option<String>,
        /// A full commit id, for a package with no release
        #[arg(long)]
        commit: Option<String>,
        /// Add it to `dev_dependencies`, which only `tests/` sees
        #[arg(long)]
        dev: bool,
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Remove a package, by its name, URL or path
    Remove {
        target: String,
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Raise the project's minimum versions, then select again
    Update {
        /// One package; every package by default
        name: Option<String>,
        /// `safe` (the newest patch), `minor` (the newest minor of the same
        /// major) or `breaking` (the newest version)
        #[arg(long, short = 'm', value_enum, default_value = "safe")]
        mode: UpdateMode,
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Fetch every package the lock file names into the cache
    Install {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum UpdateMode {
    #[value(alias = "s")]
    Safe,
    #[value(alias = "m")]
    Minor,
    #[value(alias = "b")]
    Breaking,
}

pub(super) fn run(what: What) -> ExitCode {
    let cache = crate::project::packages::default_cache();
    let (command, root, result) = match what {
        What::Add {
            target,
            version,
            commit,
            dev,
            root,
        } => {
            let request = AddRequest {
                target,
                version,
                commit,
                dev,
            };
            (
                "add",
                root,
                Box::new(move |root: &std::path::Path| commands::add(root, &request, &cache))
                    as Box<dyn FnOnce(&std::path::Path) -> Result<Vec<Change>, CommandError>>,
            )
        }
        What::Remove { target, root } => (
            "remove",
            root,
            Box::new(move |root: &std::path::Path| commands::remove(root, &target, &cache))
                as Box<_>,
        ),
        What::Update { name, mode, root } => {
            let mode = match mode {
                UpdateMode::Safe => Mode::Safe,
                UpdateMode::Minor => Mode::Minor,
                UpdateMode::Breaking => Mode::Breaking,
            };
            (
                "update",
                root,
                Box::new(move |root: &std::path::Path| {
                    commands::update(root, name.as_deref(), mode, &cache)
                }) as Box<_>,
            )
        }
        What::Install { root } => (
            "install",
            root,
            Box::new(move |root: &std::path::Path| commands::install(root, &cache)) as Box<_>,
        ),
    };
    let root = match super::project_root(root, &format!("package {command}")) {
        Ok(root) => root,
        Err(code) => return code,
    };
    match result(&root) {
        Ok(changes) => {
            if changes.is_empty() {
                outln!("no packages changed");
            }
            for change in changes {
                outln!("{change}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("struck package {command}: {error}");
            ExitCode::FAILURE
        }
    }
}
