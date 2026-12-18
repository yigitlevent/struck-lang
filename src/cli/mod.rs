//! The `struck` command line. Each command is an adapter over
//! SAI operations (05 §14.01): it adds no checking of its own, and anything
//! that checks source runs on `driver::on_large_stack` through `Sai::call`.

/// `print!` to stdout that ends the process quietly when the reader has
/// closed the pipe (`struck … | head`), where `print!` would panic.
macro_rules! out {
    ($($argument:tt)*) => {
        $crate::cli::write_stdout(format_args!($($argument)*))
    };
}

/// `println!` with [`out!`]'s handling of a closed pipe.
macro_rules! outln {
    () => {
        out!("\n")
    };
    ($($argument:tt)*) => {
        out!("{}\n", format_args!($($argument)*))
    };
}

mod api;
mod build;
mod check;
mod context;
mod explain;
mod fix;
mod fmt;
mod graph;
mod init;
mod inspect;
mod package;
mod run;
mod test;

use clap::{ArgAction, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

/// The exit code of a usage or project error.
pub(crate) const USAGE_ERROR: u8 = 2;

#[derive(Parser)]
#[command(
    name = "struck",
    version = crate::VERSION,
    about = "The Struck language compiler",
    arg_required_else_help = true,
    disable_version_flag = true,
    args_conflicts_with_subcommands = true
)]
pub(crate) struct Cli {
    /// Print version
    // clap's own flag prints the version before it checks the other
    // arguments; this one keeps `struck --version extra` a usage error.
    #[arg(short = 'V', long, action = ArgAction::SetTrue, conflicts_with_all = ["stdio", "lsp"])]
    version: bool,

    /// Serve the semantic model (SAI) as newline-delimited JSON-RPC on
    /// stdin/stdout, with the working directory as the project root
    #[arg(long)]
    stdio: bool,

    /// Serve the Language Server Protocol on stdin/stdout, for editors
    #[arg(long, conflicts_with = "stdio")]
    lsp: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Check the project and print its diagnostics (SAI `code.check`)
    Check {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// Print the SAI `code.check` result as JSON
        #[arg(long)]
        json: bool,
        /// Also list the files that are not formatted, and fail on any
        #[arg(long)]
        format: bool,
    },
    /// Apply each proven repair and print the files it changed (SAI
    /// `code.fix`)
    Fix {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Lay out the project's `.sr` and `.srd` files in the canonical style
    /// and print the files it changed (SAI `code.format`)
    Fmt {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// Files to format, relative to the root; every file by default
        paths: Vec<String>,
        /// Write nothing; list each file that is not formatted and exit 1
        #[arg(long)]
        check: bool,
    },
    /// Create a project directory with a manifest, an agent guide and `main`
    Init {
        /// The project's name, which is also its directory
        name: String,
        /// `binary`, a program with `main`, or `library`, a package
        #[arg(short, long, value_enum, default_value_t = init::Kind::Binary)]
        kind: init::Kind,
        /// Also write `.github/workflows/release.yml`, which tags and
        /// releases each new `version` of a library
        #[arg(short = 'g', long)]
        github_workflow: bool,
    },
    /// Check the project and compile it into `.out/<target>/<mode>/`
    Build {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// The target triple; the manifest's `target` by default
        #[arg(long)]
        target: Option<String>,
        /// The build mode: `debug` (`-O0`, with DWARF), `release` (`-O2`)
        /// or `small` (`-Oz`)
        #[arg(long, value_enum, default_value = "debug")]
        mode: crate::native::Mode,
        /// What to write; `exe` for a binary project, `obj` for a library
        #[arg(long, value_enum)]
        emit: Option<build::Emit>,
        /// Where to write it, instead of under `.out/`
        #[arg(long)]
        out: Option<PathBuf>,
        /// A C source or object to link (repeatable)
        #[arg(long = "link", value_name = "FILE")]
        link: Vec<PathBuf>,
        /// A library to link, such as `m` for `-lm` (repeatable)
        #[arg(short = 'l', value_name = "LIBRARY")]
        libraries: Vec<String>,
        /// Print one JSON object: diagnostics, errors, artifact, rebuilt
        #[arg(long)]
        json: bool,
        /// Remove `.out/` first
        #[arg(long)]
        clean: bool,
    },
    /// Compare the project's API with another state of it (SAI
    /// `change.analyze`)
    Api {
        #[command(subcommand)]
        what: api::What,
    },
    /// Print the context of a path, module, symbol or change: each
    /// declaration as written, with the facts it doesn't write (SAI
    /// `context.render`)
    Context(context::ContextArgs),
    /// Inspect a fact the compiler knows about the project
    Inspect {
        #[command(subcommand)]
        what: inspect::What,
    },
    /// Add, remove, update and fetch the project's packages
    Package {
        #[command(subcommand)]
        what: package::What,
    },
    /// Run a script from the nearest `struck.json`, with any extra arguments
    Run {
        /// The script's name in `scripts`
        script: String,
        /// Passed on to the script, each as one argument
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
    /// Check the project and run its tests, or those under PATH
    Test {
        /// The project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// A test file or folder, relative to the root; every test by default
        path: Option<String>,
        /// Print one JSON object: diagnostics, each test's result, the counts
        #[arg(long)]
        json: bool,
        /// Build the tests and run every one natively, not in the interpreter
        #[arg(long)]
        native: bool,
        /// A C source or object a native run links (repeatable)
        #[arg(long = "link", value_name = "FILE")]
        link: Vec<PathBuf>,
        /// A library a native run links, such as `m` for `-lm` (repeatable)
        #[arg(short = 'l', value_name = "LIBRARY")]
        libraries: Vec<String>,
    },
    /// Explain a diagnostic code from the catalog (SAI `code.explain`),
    /// or a symbol with `symbol NAME` (SAI `symbol.inspect`)
    Explain {
        /// The code, such as `O0008`, or `symbol`
        code: String,
        /// With `symbol`: the symbol (`scale`, `Square.area`, `geo:scale`,
        /// `Vec.push`)
        name: Option<String>,
        /// With `symbol`: add a checked usage example, common mistakes and
        /// related symbols
        #[arg(long)]
        examples: bool,
        /// With `symbol`: the project root; the working directory by default
        #[arg(long)]
        root: Option<PathBuf>,
        /// Print the SAI result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the text of the stages up to NAME on each file, after a
    /// `== <file>` line, as `compiler/`'s `stage` command does (tests only)
    #[command(hide = true)]
    Stage {
        /// The last stage: `lex`, `parse`, `format`, or `project`,
        /// `resolve` or `typecheck`, which read project folders
        name: String,
        /// The input files, or project folders
        files: Vec<PathBuf>,
    },
}

/// Runs the command line and returns the process's exit code.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.version {
        outln!("struck {}", crate::VERSION);
        return ExitCode::SUCCESS;
    }
    if cli.stdio {
        return serve_stdio();
    }
    if cli.lsp {
        return crate::lsp::run_stdio();
    }
    match cli.command {
        Some(Command::Build {
            root,
            target,
            mode,
            emit,
            out,
            link,
            libraries,
            json,
            clean,
        }) => build::run(build::Request {
            root,
            target,
            mode,
            emit,
            out,
            link,
            libraries,
            json,
            clean,
        }),
        Some(Command::Check { root, json, format }) => check::run(root, json, format),
        Some(Command::Fix { root }) => fix::run(root),
        Some(Command::Fmt { root, paths, check }) => fmt::run(root, &paths, check),
        Some(Command::Explain {
            code,
            name,
            examples,
            root,
            json,
        }) => match (code.as_str(), name) {
            ("symbol", Some(name)) => explain::symbol(root, &name, examples, json),
            ("symbol", None) => explain::usage("`struck explain symbol` needs a symbol name"),
            (_, Some(_)) => {
                explain::usage("a symbol name follows `symbol`: `struck explain symbol NAME`")
            }
            (code, None) => explain::run(code, json),
        },
        Some(Command::Init {
            name,
            kind,
            github_workflow,
        }) => init::run(&name, kind, github_workflow),
        Some(Command::Api { what }) => api::run(what),
        Some(Command::Context(arguments)) => context::run(arguments),
        Some(Command::Inspect { what }) => inspect::run(what),
        Some(Command::Package { what }) => package::run(what),
        Some(Command::Run { script, arguments }) => run::run(&script, &arguments),
        Some(Command::Stage { name, files }) => stage(&name, &files),
        Some(Command::Test {
            root,
            path,
            json,
            native,
            link,
            libraries,
        }) => test::run(
            root,
            path.as_deref(),
            json,
            &test::Options {
                native,
                link,
                libraries,
            },
        ),
        None => ExitCode::SUCCESS,
    }
}

/// `struck stage`: the text of the stages up to `name` on each file, as
/// `compiler/` prints it (04 §11.01.01).
fn stage(name: &str, files: &[PathBuf]) -> ExitCode {
    for file in files {
        let path = file.display().to_string();
        // The project loader's, the resolver's, the type checker's, the
        // ownership pass's, the effects pass's, the whole check's, lowering's,
        // LLVM text's, native run's and interpreter's stages read a
        // project's folder; SAI's reads a transcript.
        if matches!(
            name,
            "project"
                | "resolve"
                | "typecheck"
                | "ownership"
                | "effects"
                | "check"
                | "lower"
                | "llvm"
                | "native"
                | "test"
                | "sai"
        ) {
            let printed = match name {
                "project" => crate::driver::stage::project_text(file),
                "resolve" => {
                    crate::driver::on_large_stack(|| crate::driver::stage::resolve_text(file))
                }
                "ownership" => {
                    crate::driver::on_large_stack(|| crate::driver::stage::ownership_text(file))
                }
                "effects" => {
                    crate::driver::on_large_stack(|| crate::driver::stage::effects_text(file))
                }
                "check" => crate::driver::on_large_stack(|| crate::stage::check_text(file)),
                "lower" => crate::driver::on_large_stack(|| crate::stage::lower_text(file)),
                "llvm" => crate::driver::on_large_stack(|| crate::stage::llvm_text(file)),
                "native" => crate::driver::on_large_stack(|| crate::stage::native_text(file)),
                "test" => crate::driver::on_large_stack(|| crate::stage::test_text(file)),
                "sai" => crate::driver::on_large_stack(|| crate::stage::sai_text(file)),
                _ => crate::driver::on_large_stack(|| crate::driver::stage::typecheck_text(file)),
            };
            write_stdout(format_args!("== {path}\n{printed}\n"));
            continue;
        }
        let Ok(text) = std::fs::read_to_string(file) else {
            eprintln!("struck stage: can't read `{path}`");
            return ExitCode::from(USAGE_ERROR);
        };
        let Ok(source) = crate::source::SourceFile::new(path.clone(), text) else {
            eprintln!("struck stage: `{path}` is 4 GiB or more");
            return ExitCode::from(USAGE_ERROR);
        };
        let Some(printed) = crate::driver::stage::stage_text(name, &source) else {
            eprintln!("struck stage: no stage `{name}`");
            return ExitCode::from(USAGE_ERROR);
        };
        write_stdout(format_args!("== {path}\n{printed}\n"));
    }
    ExitCode::SUCCESS
}

/// The project root a command works on: `--root`, or the working directory.
pub(crate) fn project_root(root: Option<PathBuf>, command: &str) -> Result<PathBuf, ExitCode> {
    let root = match root {
        Some(root) => root,
        None => std::env::current_dir().map_err(|error| {
            eprintln!("struck {command}: can't read the working directory: {error}");
            ExitCode::from(USAGE_ERROR)
        })?,
    };
    if !root.is_dir() {
        eprintln!(
            "struck {command}: the project root `{}` is not a directory",
            root.display()
        );
        return Err(ExitCode::from(USAGE_ERROR));
    }
    // SAI takes an absolute root (04 §11.03.05).
    Ok(root.canonicalize().unwrap_or(root))
}

pub(crate) use crate::sai::sai_error;

/// Writes `text` to stdout. A reader that stopped reading ends the
/// process with status 0: what it read is all it wanted.
pub(crate) fn write_stdout(text: std::fmt::Arguments) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    if stdout
        .write_fmt(text)
        .and_then(|()| stdout.flush())
        .is_err()
    {
        std::process::exit(0);
    }
}

fn serve_stdio() -> ExitCode {
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("failed to determine project root: {error}");
            return ExitCode::FAILURE;
        }
    };
    let sai = crate::sai::Sai::new(root);
    match crate::jsonrpc::serve(std::io::stdin().lock(), std::io::stdout().lock(), &sai) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("JSON-RPC stdio failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
