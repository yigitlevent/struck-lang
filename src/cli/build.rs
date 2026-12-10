//! `struck build`: checks the project, then compiles it
//! with `native::compile` into `<root>/.out/<triple>/<mode>/`.
//!
//! The build is incremental: next to the artifact, a stamp records the
//! compiler and `clang` versions, the target, the build mode and its optimization level, the
//! output kind and a hash of everything `clang` reads (the LLVM IR, the
//! runtime, the link inputs). A build whose stamp matches, with the artifact present,
//! skips `clang`; any difference rebuilds. Artifacts of other targets and
//! levels live in their own folders, so they are never reused.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::json;

use super::{check, project_root, USAGE_ERROR};
use crate::diagnostic::{Diagnostic, Severity};
use crate::native::{BuildOptions, Link, Mode, NativeError, Output};
use crate::source::SourceRange;

/// The build output folder under the project root.
pub(crate) const OUT_DIR: &str = ".out";

/// What `--emit` writes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub(super) enum Emit {
    /// An executable that runs `main`
    Exe,
    /// An object file, with the runtime but no `main`, for C to link
    Obj,
}

/// `struck build`'s options.
pub(super) struct Request {
    pub root: Option<PathBuf>,
    pub target: Option<String>,
    pub mode: Mode,
    pub emit: Option<Emit>,
    pub out: Option<PathBuf>,
    pub link: Vec<PathBuf>,
    pub libraries: Vec<String>,
    pub json: bool,
    pub clean: bool,
}

/// How a build ended.
pub(super) struct Outcome {
    pub diagnostics: Vec<Diagnostic>,
    /// Build failures that aren't diagnostics: a construct the backend
    /// can't compile yet, or `clang` failing for another reason.
    pub errors: Vec<String>,
    pub artifact: Option<PathBuf>,
    pub rebuilt: bool,
}

impl Outcome {
    fn failed(diagnostics: Vec<Diagnostic>, errors: Vec<String>) -> Self {
        Self {
            diagnostics,
            errors,
            artifact: None,
            rebuilt: false,
        }
    }
}

pub(super) fn run(request: Request) -> ExitCode {
    let root = match project_root(request.root.clone(), "build") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let project = match crate::project::load_project(&root) {
        Ok(project) => project,
        Err(error) => {
            eprintln!("struck build: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let as_json = request.json;
    let outcome = build(&root, project, request);
    let failed = !outcome.errors.is_empty()
        || outcome
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error);
    if as_json {
        let result = json!({
            "diagnostics": outcome.diagnostics,
            "errors": outcome.errors,
            "artifact": outcome.artifact,
            "rebuilt": outcome.rebuilt,
        });
        println!("{result}");
    } else {
        for diagnostic in &outcome.diagnostics {
            println!("{}", check::render(&root, diagnostic));
        }
        for error in &outcome.errors {
            println!("error: {error}");
        }
        if failed || !outcome.diagnostics.is_empty() {
            println!("{}", summary(&outcome));
        }
        if let Some(artifact) = &outcome.artifact {
            let verb = if outcome.rebuilt {
                "built"
            } else {
                "up to date"
            };
            println!("{verb} {}", artifact.display());
        }
    }
    ExitCode::from(u8::from(failed))
}

/// The summary line: the diagnostics' counts, with build errors counted
/// as errors.
pub(super) fn summary(outcome: &Outcome) -> String {
    if outcome.errors.is_empty() {
        return check::summary(&outcome.diagnostics);
    }
    let errors = outcome.errors.len()
        + outcome
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count();
    format!("{errors} error{}", if errors == 1 { "" } else { "s" })
}

/// A backend failure as one line; a construct the backend can't lower
/// yet is placed at its line and column.
pub(super) fn native_error(root: &Path, error: &NativeError) -> String {
    if let NativeError::Lower(lower) = error {
        if let Some(range) = &lower.range {
            let position = std::fs::read_to_string(root.join(&range.path))
                .ok()
                .and_then(|text| crate::source::SourceFile::new(range.path.clone(), text).ok())
                .and_then(|file| file.line_column(range.start_byte));
            if let Some(position) = position {
                let without = NativeError::Lower(crate::lower::LowerError {
                    range: None,
                    message: lower.message.clone(),
                });
                return format!(
                    "{}:{}:{}: {without}",
                    range.path, position.line, position.column
                );
            }
        }
    }
    error.to_string()
}

/// A diagnostic about the command line, which has no source file.
fn command_line(code: &str, message: String) -> Diagnostic {
    let nowhere = SourceRange {
        path: String::new(),
        start_byte: 0,
        end_byte: 0,
    };
    Diagnostic::error(code, message, nowhere)
}

fn build(root: &Path, project: crate::project::Project, request: Request) -> Outcome {
    let target = match &request.target {
        Some(triple) => match crate::layout::target(triple) {
            Some(target) => Some(target),
            None => {
                let message = format!(
                    "the target `{triple}` isn't supported; the supported targets are {}",
                    crate::layout::supported_triples().join(", ")
                );
                return Outcome::failed(vec![command_line("A0002", message)], Vec::new());
            }
        },
        None => None,
    };
    if request.clean {
        let out = root.join(OUT_DIR);
        if out.exists() {
            if let Err(error) = std::fs::remove_dir_all(&out) {
                return Outcome::failed(
                    Vec::new(),
                    vec![format!("couldn't remove `{}`: {error}", out.display())],
                );
            }
        }
    }
    crate::driver::on_large_stack(move || {
        let checked = crate::verify::check_project_for(project, target);
        let diagnostics = checked.analysis.diagnostics.clone();
        if diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
        {
            return Outcome::failed(diagnostics, Vec::new());
        }
        let manifest = checked.resolved.manifest.as_ref();
        let target = target
            .or_else(|| manifest.and_then(|manifest| crate::layout::target(&manifest.target)))
            .unwrap_or_else(crate::layout::default_target);
        let library = manifest.is_some_and(|manifest| {
            manifest.kind == crate::project::manifest::ProjectKind::Library
        });
        let emit = request
            .emit
            .unwrap_or(if library { Emit::Obj } else { Emit::Exe });
        let options = BuildOptions {
            target,
            output: match emit {
                Emit::Exe => Output::Executable,
                Emit::Obj => Output::Object,
            },
            link: Link {
                files: request.link.clone(),
                libraries: request.libraries.clone(),
            },
            standalone: true,
            ..BuildOptions::for_mode(request.mode)
        };
        let name = manifest
            .map(|manifest| manifest.name.clone())
            .unwrap_or_else(|| {
                root.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "main".to_owned())
            });
        let artifact = request.out.clone().unwrap_or_else(|| {
            let profile = request.mode.name();
            let file = match emit {
                Emit::Exe => name,
                Emit::Obj => format!("{name}.o"),
            };
            root.join(OUT_DIR)
                .join(target.triple)
                .join(profile)
                .join(file)
        });
        let entry = (emit == Emit::Exe).then_some("main");
        let (ir, imports) = match crate::native::build_ir(&checked, entry, &options) {
            Ok(built) => built,
            Err(error) => return Outcome::failed(diagnostics, vec![native_error(root, &error)]),
        };
        let stamp_path = stamp_file(&artifact);
        let stamp = stamp(&ir, &options, request.mode, emit, root);
        if artifact.is_file() && std::fs::read_to_string(&stamp_path).ok().as_ref() == Some(&stamp)
        {
            return Outcome {
                diagnostics,
                errors: Vec::new(),
                artifact: Some(artifact),
                rebuilt: false,
            };
        }
        if let Some(folder) = artifact
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            if let Err(error) = std::fs::create_dir_all(folder) {
                return Outcome::failed(
                    diagnostics,
                    vec![format!("couldn't create `{}`: {error}", folder.display())],
                );
            }
        }
        // A stale stamp must not survive a failed build.
        let _ = std::fs::remove_file(&stamp_path);
        let linked = with_root_links(&options, root);
        match crate::native::compile(&ir, &imports, &linked, &artifact) {
            Ok(()) => {}
            Err(NativeError::Link(error)) => {
                let mut diagnostics = diagnostics;
                diagnostics.extend(link_diagnostics(&error));
                return Outcome::failed(diagnostics, Vec::new());
            }
            Err(error) => return Outcome::failed(diagnostics, vec![native_error(root, &error)]),
        }
        if let Err(error) = std::fs::write(&stamp_path, &stamp) {
            return Outcome::failed(
                diagnostics,
                vec![format!(
                    "couldn't write `{}`: {error}",
                    stamp_path.display()
                )],
            );
        }
        Outcome {
            diagnostics,
            errors: Vec::new(),
            artifact: Some(artifact),
            rebuilt: true,
        }
    })
}

/// `options` with relative link files taken from the project root.
fn with_root_links(options: &BuildOptions, root: &Path) -> BuildOptions {
    let mut options = options.clone();
    options.link.files = options
        .link
        .files
        .iter()
        .map(|file| root.join(file))
        .collect();
    options
}

/// The stamp next to `artifact`: `demo` → `demo.stamp`.
fn stamp_file(artifact: &Path) -> PathBuf {
    let mut name = artifact.file_name().unwrap_or_default().to_os_string();
    name.push(".stamp");
    artifact.with_file_name(name)
}

/// The stamp of a build: one `key value` line each, the inputs `clang`
/// reads folded into one hash.
fn stamp(ir: &str, options: &BuildOptions, mode: Mode, emit: Emit, root: &Path) -> String {
    let mut hash = Fnv::default();
    hash.add(ir.as_bytes());
    hash.add(crate::native::RUNTIME.as_bytes());
    for file in &options.link.files {
        hash.add(file.to_string_lossy().as_bytes());
        hash.add(&std::fs::read(root.join(file)).unwrap_or_default());
    }
    for library in &options.link.libraries {
        hash.add(library.as_bytes());
    }
    let emit = match emit {
        Emit::Exe => "exe",
        Emit::Obj => "obj",
    };
    // `clang`'s own version line: a new `clang` rebuilds too.
    let clang = std::process::Command::new("clang")
        .arg("--version")
        .output()
        .ok()
        .and_then(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .map(str::to_owned)
        })
        .unwrap_or_default();
    format!(
        "compiler {}\nclang {clang}\ntarget {}\nmode {}\noptimize {}\nemit {emit}\ninputs {:016x}\n",
        crate::VERSION,
        options.target.triple,
        mode.name(),
        options.optimize,
        hash.0
    )
}

/// 64-bit FNV-1a: stable across Rust releases, unlike `DefaultHasher`.
/// Each input is length-prefixed so neighbors can't run together.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn add(&mut self, bytes: &[u8]) {
        for byte in (bytes.len() as u64).to_le_bytes().iter().chain(bytes) {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// A failed link as diagnostics: F0001 for each undefined symbol, at the
/// `extern` item importing it when there is one; F0002 for each library
/// the linker didn't find.
fn link_diagnostics(error: &crate::native::LinkError) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (symbol, declared) in &error.missing {
        let message = format!(
            "no linked object defines `{symbol}`; pass the C file or library that defines it with `--link` or `-l`"
        );
        diagnostics.push(match declared {
            Some(range) => Diagnostic::error("F0001", message, range.clone()),
            None => command_line("F0001", message),
        });
    }
    for library in &error.libraries {
        diagnostics.push(command_line(
            "F0002",
            format!("the linker didn't find the library `{library}` (`-l {library}`)"),
        ));
    }
    diagnostics
}
