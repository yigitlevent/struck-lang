//! Native code: lower a checked program, emit LLVM IR, compile and link it
//! with the runtime through `clang`, and run it (04 §11.02
//! Native backend contract). The comparison harness runs every program here
//! and in the reference interpreter and compares what they did.

mod performance;
#[cfg(test)]
mod program_cache;
mod runtime_object;
#[cfg(test)]
mod test_helpers;
mod test_program;
#[cfg(test)]
mod tests;

pub use performance::{performance, Fact, PerformanceReport};
pub use runtime_object::{clang_version, runtime_object, Fnv};

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::driver::CheckedProject;
use crate::ir::Loc;
use crate::lower::LowerError;
use crate::opt::Passes;
use crate::source::SourceRange;

pub use test_program::TestProgram;

/// The runtime's C source, compiled into every program.
pub use crate::runtime::RUNTIME;

/// How long a program may run before the harness stops it.
const TIME_LIMIT: Duration = Duration::from_secs(20);

/// What running a native program did.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeRun {
    /// The exit status; `None` when a signal stopped the program.
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    /// Each file of the folder it ran in that it made or changed, with its
    /// text, by path (04 §11.01.06 "Run inputs").
    pub changed_files: Vec<(String, String)>,
}

impl NativeRun {
    /// The entry function's result, rendered as the interpreter renders
    /// values (`19`, `1.5`, `'a'`), when the program returned.
    pub fn returned(&self) -> Option<String> {
        if self.status != Some(0) {
            return None;
        }
        entries(&self.stdout)
            .into_iter()
            .rev()
            .find(|(kind, _)| *kind == crate::runtime::ENTRY_RESULT)
            .map(|(_, text)| text)
    }

    /// The status `Process.exit` ended the program with (02 §07.06.10): a
    /// run that wrote no result and made no abort report.
    pub fn exited(&self) -> Option<i32> {
        if self.returned().is_some() || self.report().is_some() {
            return None;
        }
        self.status
    }

    /// The abort report, when the program aborted with status 101.
    /// Each value a destructor ran for, rendered, in order.
    pub fn destroyed(&self) -> Vec<String> {
        entries(&self.stdout)
            .into_iter()
            .filter(|(kind, _)| *kind == crate::runtime::ENTRY_DROP)
            .map(|(_, text)| text)
            .collect()
    }

    /// Each `print` message, in order.
    pub fn printed(&self) -> Vec<String> {
        entries(&self.stdout)
            .into_iter()
            .filter(|(kind, _)| *kind == crate::runtime::ENTRY_PRINT)
            .map(|(_, text)| text)
            .collect()
    }

    /// The bytes written to standard output, as text (02 §07.06.09).
    /// Each byte is an entry of its own, holding its value in digits.
    pub fn output(&self) -> String {
        let bytes: Vec<u8> = entries(&self.stdout)
            .into_iter()
            .filter(|(kind, _)| *kind == crate::runtime::ENTRY_OUTPUT)
            .filter_map(|(_, digits)| digits.parse().ok())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Each line written to standard error, in order (02 §07.06.09).
    pub fn errors(&self) -> Vec<String> {
        entries(&self.stdout)
            .into_iter()
            .filter(|(kind, _)| *kind == crate::runtime::ENTRY_ERROR)
            .map(|(_, text)| text)
            .collect()
    }

    /// A false `assert`'s two sides, rendered, when it wrote them
    /// (05 §13.08).
    pub fn assert_sides(&self) -> Option<(String, String)> {
        let entries = entries(&self.stdout);
        let side = |kind: u8| {
            entries
                .iter()
                .find(|(found, _)| *found == kind)
                .map(|(_, text)| text.clone())
        };
        Some((
            side(crate::runtime::ENTRY_ASSERT_LEFT)?,
            side(crate::runtime::ENTRY_ASSERT_RIGHT)?,
        ))
    }

    pub fn report(&self) -> Option<&str> {
        (self.status == Some(101)).then(|| self.stderr.trim_end_matches('\n'))
    }
}

/// Why a program didn't build or run.
#[derive(Clone, Debug, PartialEq)]
pub enum NativeError {
    Lower(LowerError),
    /// The lowered IR failed the verifier: a lowering bug.
    Verify(String),
    /// The emitter can't emit a construct yet.
    Emit(String),
    /// `clang` or the program couldn't run, or `clang` failed.
    Tool(String),
    /// The link left C symbols undefined or didn't find a library
    /// (04 §12.05).
    Link(LinkError),
}

impl NativeError {
    /// The failure as one line; a construct the backend can't lower is
    /// placed at its line and column in the file under `root`.
    #[must_use]
    pub fn located(&self, root: &std::path::Path) -> String {
        if let NativeError::Lower(lower) = self {
            if let Some(range) = &lower.range {
                let position = std::fs::read_to_string(root.join(&range.path))
                    .ok()
                    .and_then(|text| crate::source::SourceFile::new(range.path.clone(), text).ok())
                    .and_then(|file| file.line_column(range.start_byte));
                if let Some(position) = position {
                    let without = NativeError::Lower(LowerError {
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
        self.to_string()
    }
}

/// What a build links besides the program and the runtime (04 §12.05): C
/// sources or objects, and libraries by name (`m` for `-lm`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub files: Vec<PathBuf>,
    pub libraries: Vec<String>,
}

/// A link that failed for symbols or libraries it couldn't find.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkError {
    /// Each undefined symbol, with the `extern` item that imports it when
    /// the program declares one.
    pub missing: Vec<(String, Option<SourceRange>)>,
    /// Each library the linker didn't find.
    pub libraries: Vec<String>,
    /// The linker's own report.
    pub output: String,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        for (symbol, declared) in &self.missing {
            parts.push(match declared {
                Some(range) => format!(
                    "no linked object defines `{symbol}`, imported at {}:{}",
                    range.path, range.start_byte
                ),
                None => format!("no linked object defines `{symbol}`"),
            });
        }
        for library in &self.libraries {
            parts.push(format!("the library `{library}` wasn't found"));
        }
        write!(f, "the link failed: {}", parts.join("; "))
    }
}

/// The undefined symbols and missing libraries of a linker's report, as
/// GNU `ld` and `lld` word them.
fn link_failures(output: &str) -> (Vec<String>, Vec<String>) {
    let mut symbols = Vec::new();
    let mut libraries = Vec::new();
    for line in output.lines() {
        let symbol = line
            .split_once("undefined reference to `")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(symbol, _)| symbol)
            .or_else(|| {
                line.split_once("undefined symbol: ")
                    .map(|(_, rest)| rest.trim())
            });
        if let Some(symbol) = symbol {
            if !symbols.iter().any(|known| known == symbol) {
                symbols.push(symbol.to_owned());
            }
        }
        let library = line
            .split_once("cannot find -l")
            .or_else(|| line.split_once("unable to find library -l"))
            .map(|(_, rest)| rest.split([':', ' ']).next().unwrap_or(rest));
        if let Some(library) = library {
            if !libraries.iter().any(|known| known == library) {
                libraries.push(library.to_owned());
            }
        }
    }
    (symbols, libraries)
}

impl std::fmt::Display for NativeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NativeError::Lower(error) => write!(
                f,
                "{error}: the native backend can't compile this construct yet; the program is valid, so rewrite this construct to build it natively"
            ),
            NativeError::Verify(message) => write!(f, "the IR doesn't verify: {message}"),
            NativeError::Emit(message) => write!(
                f,
                "{message}: the native backend can't compile this construct yet; the program is valid, so rewrite the code that needs it to build natively"
            ),
            NativeError::Tool(message) => write!(f, "{message}"),
            NativeError::Link(error) => write!(f, "{error}"),
        }
    }
}

/// Whether `clang` runs. The harness skips native runs without it.
pub fn clang_available() -> bool {
    Command::new("clang")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The LLVM IR of `checked`'s entry function `entry` and all it reaches.
pub fn llvm_ir(checked: &CheckedProject, entry: &str) -> Result<String, NativeError> {
    program_ir(checked, entry, Passes::NONE).map(|(ir, _)| ir)
}

/// [`llvm_ir`] after the IR passes of optimization level `level`.
fn llvm_ir_at(checked: &CheckedProject, entry: &str, level: &str) -> Result<String, NativeError> {
    program_ir(checked, entry, Passes::for_level(level)).map(|(ir, _)| ir)
}

/// The LLVM text of `checked` from `entry`, or from its exports without
/// one, with every IR pass or none, as `struck stage llvm` prints it.
pub fn stage_ir(
    checked: &CheckedProject,
    entry: Option<&str>,
    optimized: bool,
) -> Result<String, NativeError> {
    let passes = if optimized { Passes::ALL } else { Passes::NONE };
    program_ir_for(checked, entry, passes, crate::layout::default_target()).map(|(ir, _)| ir)
}

/// The LLVM text of the program of `tests` (05 §13.08), as `struck stage
/// llvm` prints it; the error's text otherwise.
pub fn stage_tests_ir(
    checked: &CheckedProject,
    tests: &[crate::resolver::SymbolKey],
) -> Result<String, String> {
    let program = prepare_tests(checked, tests).map_err(|error| error.to_string())?;
    let locate = locator(checked, &program.module.files);
    crate::llvm::emit_tests(
        &program.module,
        &program.tests,
        &locate,
        crate::layout::default_target(),
    )
}

/// [`llvm_ir`], with where each imported C symbol is declared.
fn program_ir(
    checked: &CheckedProject,
    entry: &str,
    passes: Passes,
) -> Result<(String, BTreeMap<String, SourceRange>), NativeError> {
    program_ir_for(
        checked,
        Some(entry),
        passes,
        crate::layout::default_target(),
    )
}

/// [`program_ir`] for `target`, with or without an entry.
fn program_ir_for(
    checked: &CheckedProject,
    entry: Option<&str>,
    passes: Passes,
    target: &crate::layout::Target,
) -> Result<(String, BTreeMap<String, SourceRange>), NativeError> {
    let (program, _) = prepare_from(checked, entry, passes)?;
    let locate = locator(checked, &program.module.files);
    let ir = crate::llvm::emit_for(&program.module, program.entry.as_deref(), &locate, target)
        .map_err(NativeError::Emit)?;
    Ok((ir, program.imports))
}

/// The verified IR of `checked`'s entry function `entry` and all it
/// reaches, after the IR passes `passes`, with their remarks.
fn prepare(
    checked: &CheckedProject,
    entry: &str,
    passes: Passes,
) -> Result<(crate::lower::Program, Vec<crate::opt::Remark>), NativeError> {
    prepare_from(checked, Some(entry), passes)
}

/// [`prepare`], with or without an entry.
fn prepare_from(
    checked: &CheckedProject,
    entry: Option<&str>,
    passes: Passes,
) -> Result<(crate::lower::Program, Vec<crate::opt::Remark>), NativeError> {
    let mut program = crate::lower::lower_from(checked, entry).map_err(NativeError::Lower)?;
    let verify = |module: &crate::ir::Module, after: &str| {
        crate::ir::verify(module).map_err(|errors| {
            NativeError::Verify(format!(
                "{after}{}",
                errors
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ))
        })
    };
    verify(&program.module, "")?;
    let mut remarks = Vec::new();
    if passes != Passes::NONE {
        remarks = crate::opt::optimize(&mut program.module, &passes);
        verify(&program.module, "after the optimization passes: ")?;
    }
    Ok((program, remarks))
}

/// The verified IR of a program of `tests` (05 §13.08), unoptimized: the
/// passes find little in code that runs once.
fn prepare_tests(
    checked: &CheckedProject,
    tests: &[crate::resolver::SymbolKey],
) -> Result<crate::lower::Program, NativeError> {
    let program = crate::lower::lower_tests(checked, tests).map_err(NativeError::Lower)?;
    crate::ir::verify(&program.module).map_err(|errors| {
        NativeError::Verify(
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        )
    })?;
    Ok(program)
}

/// Names a location `path:line:column`, or by its file alone.
fn locator(checked: &CheckedProject, files: &[String]) -> impl Fn(Loc) -> String {
    located(checked.project.source_map().ok(), files)
}

/// [`locator`], with lines and columns in the dependencies' and the
/// prelude's files too, from which inlined and instantiated code comes
/// (04 §11.04).
fn prelude_locator(checked: &CheckedProject, files: &[String]) -> impl Fn(Loc) -> String {
    let prelude = crate::project::prelude_modules(&checked.project);
    let map = crate::source::SourceMap::from_sources(
        checked
            .project
            .modules
            .iter()
            .chain(checked.project.packages.modules())
            .chain(&prelude)
            .map(|module| module.source.clone()),
    )
    .ok();
    located(map, files)
}

fn located(map: Option<crate::source::SourceMap>, files: &[String]) -> impl Fn(Loc) -> String {
    let files = files.to_vec();
    move |loc: Loc| {
        let path = files.get(loc.file as usize).cloned().unwrap_or_default();
        let range = SourceRange {
            path: path.clone(),
            start_byte: loc.start,
            end_byte: loc.end,
        };
        match map.as_ref().and_then(|map| map.line_column(&range)) {
            Some(place) => format!("{path}:{}:{}", place.line, place.column),
            None => path,
        }
    }
}

/// Builds `checked`'s entry function `entry` at optimization level
/// `optimize` (`-O0`, `-O2`), runs it and returns what it did. With a
/// `budget`, at most that many allocations may be live at once, as with the
/// interpreter's `Limits` (the runtime reads it from `STRUCK_BUDGET`).
pub fn build_and_run(
    checked: &CheckedProject,
    entry: &str,
    optimize: &str,
    budget: Option<usize>,
) -> Result<NativeRun, NativeError> {
    build_and_run_linked(checked, entry, optimize, budget, &Link::default())
}

/// [`build_and_run`], linking `link`'s files and libraries too.
pub fn build_and_run_linked(
    checked: &CheckedProject,
    entry: &str,
    optimize: &str,
    budget: Option<usize>,
    link: &Link,
) -> Result<NativeRun, NativeError> {
    let dir = Scratch::new()?;
    let exe = dir.path().join("program");
    build(
        checked,
        entry,
        optimize,
        Passes::for_level(optimize),
        link,
        &exe,
    )?;
    run(&exe, budget)
}

/// [`build_and_run`], the program given `inputs` (04 §11.01.06 "Run
/// inputs").
pub fn build_and_run_given(
    checked: &CheckedProject,
    entry: &str,
    optimize: &str,
    budget: Option<usize>,
    inputs: &ProcessInputs,
) -> Result<NativeRun, NativeError> {
    let dir = Scratch::new()?;
    let exe = dir.path().join("program");
    let options = BuildOptions {
        optimize: optimize.to_owned(),
        target: inputs.target.unwrap_or(crate::layout::default_target()),
        ..BuildOptions::default()
    };
    let (ir, imports) = program_ir_for(
        checked,
        Some(entry),
        Passes::for_level(optimize),
        options.target,
    )?;
    compile(&ir, &imports, &options, &exe)?;
    run_given(&exe, budget, None, inputs)
}

/// Builds `checked`'s entry function `entry` at optimization level
/// `optimize`, after the IR passes `passes`, into the executable
/// `exe`, linking `link`'s files and
/// libraries. The same program, compiler and `clang` give the same bytes
/// wherever they are built: `clang` runs in a scratch folder on relative
/// names, so no temporary path reaches the executable.
pub fn build(
    checked: &CheckedProject,
    entry: &str,
    optimize: &str,
    passes: Passes,
    link: &Link,
    exe: &Path,
) -> Result<(), NativeError> {
    let (ir, imports) = program_ir(checked, entry, passes)?;
    let options = BuildOptions {
        optimize: optimize.to_owned(),
        link: link.clone(),
        ..BuildOptions::default()
    };
    compile(&ir, &imports, &options, exe)
}

/// What [`build_for`] writes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Output {
    /// A program: the runtime's `main` runs the entry function.
    #[default]
    Executable,
    /// A relocatable object holding the program and the runtime but no
    /// `main`, for a C program to link; it needs no entry function.
    Object,
}

/// A build mode (04 §11.04.09): it changes optimization and
/// debug information, never what a program does.
#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum Mode {
    /// No optimization, with DWARF
    Debug,
    /// Optimized for speed, without DWARF
    Release,
    /// Optimized for size, without DWARF
    Small,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Debug, Mode::Release, Mode::Small];

    /// The mode's name, which is also its output folder.
    pub fn name(self) -> &'static str {
        match self {
            Mode::Debug => "debug",
            Mode::Release => "release",
            Mode::Small => "small",
        }
    }

    /// The `clang` optimization level.
    pub fn optimize(self) -> &'static str {
        match self {
            Mode::Debug => "-O0",
            Mode::Release => "-O2",
            Mode::Small => "-Oz",
        }
    }

    /// Whether the build keeps its DWARF.
    pub fn debug_info(self) -> bool {
        self == Mode::Debug
    }
}

/// How [`build_for`] builds.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// `-O0`, `-O2` or `-Oz`; it picks the IR passes too.
    pub optimize: String,
    /// Whether the output keeps its DWARF (04 §11.02.04); without it the
    /// link strips it.
    pub debug_info: bool,
    pub target: &'static crate::layout::Target,
    pub output: Output,
    pub link: Link,
    /// A program for people, not the comparison harness: the runtime's
    /// writers are silent, `print` writes lines and `main`'s integer value
    /// is the exit status (`struck build`).
    pub standalone: bool,
    /// Built with clang's thread sanitizer, which reports data races at
    /// run time (tests only).
    pub thread_sanitizer: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            optimize: "-O0".to_owned(),
            debug_info: true,
            target: crate::layout::default_target(),
            output: Output::Executable,
            link: Link::default(),
            standalone: false,
            thread_sanitizer: false,
        }
    }
}

impl BuildOptions {
    /// The options of `mode`, the rest as by default.
    pub fn for_mode(mode: Mode) -> Self {
        Self {
            optimize: mode.optimize().to_owned(),
            debug_info: mode.debug_info(),
            ..Self::default()
        }
    }
}

/// The LLVM IR `build_for` would compile: `options` pick the passes and the
/// target. `struck build` keys its incremental builds on it.
pub fn build_ir(
    checked: &CheckedProject,
    entry: Option<&str>,
    options: &BuildOptions,
) -> Result<(String, BTreeMap<String, SourceRange>), NativeError> {
    if options.output == Output::Executable && entry.is_none() {
        return Err(NativeError::Lower(LowerError {
            range: None,
            message: "an executable needs an entry function such as `main`".to_owned(),
        }));
    }
    program_ir_for(
        checked,
        entry,
        Passes::for_level(&options.optimize),
        options.target,
    )
}

/// Builds `checked` as `options` say into `out`: an executable from the
/// entry function `entry`, or an object file of what `extern` blocks
/// export.
pub fn build_for(
    checked: &CheckedProject,
    entry: Option<&str>,
    options: &BuildOptions,
    out: &Path,
) -> Result<(), NativeError> {
    let (ir, imports) = build_ir(checked, entry, options)?;
    compile(&ir, &imports, options, out)
}

/// The linker flag that drops the sections nothing reaches: Apple's linker
/// spells it `-dead_strip`; GNU `ld`, LLD and `wasm-ld` `--gc-sections`.
fn unreached_sections_flag(triple: &str) -> &'static str {
    if triple.contains("-apple-") {
        "-Wl,-dead_strip"
    } else {
        "-Wl,--gc-sections"
    }
}

/// The flags the runtime is compiled with for `options`: the program's
/// level, target and sections, and the defines and sanitizer of its kind.
fn runtime_flags(options: &BuildOptions) -> Vec<String> {
    let mut flags: Vec<String> = [
        options.optimize.as_str(),
        "-w",
        "-pthread",
        "-ffunction-sections",
        "-fdata-sections",
    ]
    .map(str::to_owned)
    .to_vec();
    flags.push(format!("--target={}", options.target.triple));
    if let Ok(Some(foreign)) = foreign(options.target) {
        flags.push(format!("--sysroot={}", foreign.sysroot.display()));
    }
    if options.output == Output::Object {
        flags.push("-DSTRUCK_NO_MAIN".to_owned());
    }
    if options.standalone {
        flags.push("-DSTRUCK_STANDALONE".to_owned());
    }
    if options.thread_sanitizer {
        flags.extend(["-fsanitize=thread", "-g"].map(str::to_owned));
    }
    flags
}

/// Compiles the LLVM IR `ir` with the runtime and the options' link files
/// into `out`, with `clang` at the options' level for their target.
/// `imports` names the `extern` item of each imported symbol, for link
/// errors.
pub fn compile(
    ir: &str,
    imports: &BTreeMap<String, SourceRange>,
    options: &BuildOptions,
    out: &Path,
) -> Result<(), NativeError> {
    let (optimize, output, link) = (options.optimize.as_str(), options.output, &options.link);
    if output == Output::Object && !link.libraries.is_empty() {
        return Err(NativeError::Tool(
            "an object file links no libraries; pass them to the program that links it".to_owned(),
        ));
    }
    let exe = out;
    let foreign = foreign(options.target)?;
    let dir = Scratch::new()?;
    write(&dir.path().join("program.ll"), ir)?;
    let (runtime, _) = runtime_object(RUNTIME, &runtime_flags(options))?;
    let here = std::env::current_dir()
        .map_err(|error| NativeError::Tool(format!("couldn't read the current folder: {error}")))?;
    #[cfg(test)]
    let cached = program_cache::Key::new(ir, options, &runtime);
    #[cfg(test)]
    if cached.as_ref().is_some_and(|key| key.take(&here.join(exe))) {
        return Ok(());
    }
    let mut command = Command::new("clang");
    command
        .current_dir(dir.path())
        .arg(optimize)
        .arg(format!("--target={}", options.target.triple))
        .arg("-w")
        .arg("-pthread")
        // One section per function and per datum, so the link can drop
        // what nothing reaches (04 §11.02.01 "The standard library and the
        // C runtime").
        .args(["-ffunction-sections", "-fdata-sections"]);
    if let Some(foreign) = &foreign {
        command
            .arg(format!("--sysroot={}", foreign.sysroot.display()))
            .arg("-fuse-ld=lld");
    }
    if output == Output::Object {
        // A relocatable link: one object with the program and the runtime,
        // without the runtime's `main` (`runtime_flags`). Its user's link
        // drops the rest.
        command.arg("-r");
    } else {
        command.arg(unreached_sections_flag(options.target.triple));
    }
    if options.thread_sanitizer {
        command.args(["-fsanitize=thread", "-g"]);
    }
    if !options.debug_info {
        command.arg("-Wl,--strip-debug");
    }
    command
        .arg("-o")
        .arg(here.join(exe))
        .arg("program.ll")
        .arg(&runtime)
        .args(link.files.iter().map(|file| here.join(file)));
    if output == Output::Executable {
        command
            .arg("-lm")
            .args(link.libraries.iter().map(|library| format!("-l{library}")));
    }
    let output = command.output().map_err(|error| {
        NativeError::Tool(format!(
            "couldn't run `clang` ({error}); install clang and put it on PATH"
        ))
    })?;
    if !output.status.success() {
        let report = String::from_utf8_lossy(&output.stderr).into_owned();
        let (symbols, libraries) = link_failures(&report);
        if !symbols.is_empty() || !libraries.is_empty() {
            return Err(NativeError::Link(LinkError {
                missing: symbols
                    .into_iter()
                    .map(|symbol| {
                        let declared = imports.get(&symbol).cloned();
                        (symbol, declared)
                    })
                    .collect(),
                libraries,
                output: report,
            }));
        }
        return Err(NativeError::Tool(format!(
            "`{command:?}` failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    #[cfg(test)]
    if let Some(key) = &cached {
        key.keep(&here.join(exe))?;
    }
    Ok(())
}

/// `report`, an abort report of the executable `exe` run with
/// `STRUCK_BACKTRACE=1`, with each frame line the runtime wrote
/// (`  #0 0x1234`) named from `exe`'s debug information:
/// `  #0 main.inner at src/main.sr:3:12`. It needs `llvm-symbolizer`;
/// without it the frames stay addresses.
pub fn backtrace(exe: &Path, report: &str) -> String {
    let frame = |line: &str| -> Option<(String, String)> {
        let rest = line.strip_prefix("  #")?;
        let (number, address) = rest.split_once(' ')?;
        number.parse::<u32>().ok()?;
        address.strip_prefix("0x")?;
        // `address` keeps its `0x`.
        Some((number.to_owned(), address.to_owned()))
    };
    let frames: Vec<(String, String)> = report.lines().filter_map(frame).collect();
    if frames.is_empty() {
        return report.to_owned();
    }
    let Ok(output) = Command::new("llvm-symbolizer")
        .arg("--no-inlines")
        .arg("--relativenames")
        // The debug information's names (`main.inner`), not the symbols.
        .arg("--functions=short")
        .arg(format!("--obj={}", exe.display()))
        .args(frames.iter().map(|(_, address)| address))
        .output()
    else {
        return report.to_owned();
    };
    // Two lines per address, the function and its place, then a blank.
    let text = String::from_utf8_lossy(&output.stdout);
    let mut names = text.split("\n\n").map(|entry| {
        let mut lines = entry.trim_matches('\n').lines();
        let function = lines.next().unwrap_or("??").to_owned();
        let place = lines.next().unwrap_or("??").to_owned();
        (function, place.trim_start_matches("./").to_owned())
    });
    let mut out = String::new();
    for line in report.lines() {
        match frame(line) {
            Some((number, address)) => match names.next() {
                Some((function, place)) if function != "??" => {
                    let _ = writeln!(out, "  #{number} {function} at {place}");
                }
                _ => {
                    let _ = writeln!(out, "  #{number} {address}");
                }
            },
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// Runs an executable within [`TIME_LIMIT`].
fn run(exe: &Path, budget: Option<usize>) -> Result<NativeRun, NativeError> {
    run_with_workers(exe, budget, None)
}

/// What a test gives a native run (04 §11.01.06 "Run inputs"): its standard
/// input, the files of the folder it runs in, its arguments and its
/// environment, the only variables it sees.
#[derive(Clone, Debug, Default)]
pub struct ProcessInputs {
    pub stdin: String,
    /// Each file's path, relative to the folder the program runs in, and
    /// its text.
    pub files: Vec<(String, String)>,
    pub arguments: Vec<String>,
    pub environment: Vec<(String, String)>,
    /// The program's name, its first argument (02 §07.06.10); the
    /// executable's path when `None`.
    pub program: Option<String>,
    /// The target the program is built for, which runs under its emulator
    /// when it isn't this machine's; this machine's when `None`.
    pub target: Option<&'static crate::layout::Target>,
}

/// What building for and running a target that isn't this machine's needs
/// besides `clang` (04 §12.04): its C library, and its emulator to run.
#[derive(Clone, Debug)]
pub struct Foreign {
    /// The folder of the target's C library and headers.
    pub sysroot: PathBuf,
    /// The user-mode emulator that runs its programs.
    pub emulator: String,
}

/// `None` for this machine's own target; for another Linux target, its C
/// library in `/usr/<arch>-linux-gnu`, its `ld.lld` link and its
/// `qemu-<arch>` emulator, or an error that names the tool missing and the
/// triple (04 §12.04).
pub fn foreign(target: &crate::layout::Target) -> Result<Option<Foreign>, NativeError> {
    let triple = target.triple;
    let arch = triple.split('-').next().unwrap_or(triple);
    let linux = triple.ends_with("-linux-gnu");
    if linux && arch == std::env::consts::ARCH && std::env::consts::OS == "linux" {
        return Ok(None);
    }
    if !linux {
        return Err(NativeError::Tool(format!(
            "building for `{triple}` needs a machine of that system"
        )));
    }
    let sysroot = PathBuf::from(format!("/usr/{arch}-linux-gnu"));
    if !sysroot.join("lib").is_dir() {
        return Err(NativeError::Tool(format!(
            "building for `{triple}` needs its C library in {}; install the `{arch}-linux-gnu` C library",
            sysroot.display()
        )));
    }
    if !on_path("ld.lld") {
        return Err(NativeError::Tool(format!(
            "building for `{triple}` needs the linker `ld.lld`; install LLD"
        )));
    }
    let emulator = format!("qemu-{arch}");
    if !on_path(&emulator) {
        return Err(NativeError::Tool(format!(
            "running a program built for `{triple}` needs `{emulator}`; install QEMU's user-mode emulators"
        )));
    }
    Ok(Some(Foreign { sysroot, emulator }))
}

/// Whether `tool` runs.
fn on_path(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// [`run`] with `workers` threads running each `parallel for`, the
/// caller's included, instead of one for each core (03 §10.02).
fn run_with_workers(
    exe: &Path,
    budget: Option<usize>,
    workers: Option<usize>,
) -> Result<NativeRun, NativeError> {
    run_given(exe, budget, workers, &ProcessInputs::default())
}

/// [`run_with_workers`], the program given `inputs`. It runs in a folder
/// of its own holding only `inputs.files`, and sees no variable of the
/// caller's environment.
fn run_given(
    exe: &Path,
    budget: Option<usize>,
    workers: Option<usize>,
    inputs: &ProcessInputs,
) -> Result<NativeRun, NativeError> {
    let folder = Scratch::new()?;
    for (path, text) in &inputs.files {
        let path = folder.path().join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                NativeError::Tool(format!("couldn't make {}: {error}", parent.display()))
            })?;
        }
        write(&path, text)?;
    }
    let exe = &std::path::absolute(exe)
        .map_err(|error| NativeError::Tool(format!("couldn't find {}: {error}", exe.display())))?;
    let foreign = match inputs.target {
        Some(target) => foreign(target)?,
        None => None,
    };
    let mut command = match &foreign {
        // The emulator runs the program with the target's C library and
        // gives it its first argument.
        Some(foreign) => {
            let mut command = Command::new(&foreign.emulator);
            command.arg("-L").arg(&foreign.sysroot);
            if let Some(program) = &inputs.program {
                command.arg("-0").arg(program);
            }
            command.arg(exe);
            command
        }
        None => Command::new(exe),
    };
    // Windows has no separate first argument: there the executable's path
    // stays the program's name.
    #[cfg(unix)]
    if let (Some(program), None) = (&inputs.program, &foreign) {
        use std::os::unix::process::CommandExt as _;
        command.arg0(program);
    }
    command
        .current_dir(folder.path())
        .args(&inputs.arguments)
        .env_clear()
        .envs(inputs.environment.iter().map(|(name, value)| (name, value)));
    if let Some(budget) = budget {
        command.env("STRUCK_BUDGET", budget.to_string());
    }
    if let Some(workers) = workers {
        command.env("STRUCK_WORKERS", workers.to_string());
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| NativeError::Tool(format!("couldn't run {}: {error}", exe.display())))?;
    let mut stdin = child.stdin.take().expect("piped");
    let lines = inputs.stdin.clone();
    // Written from a thread of its own, so a program that reads no input
    // and a full pipe can't block each other.
    let feed = std::thread::spawn(move || {
        use std::io::Write as _;
        let _ = stdin.write_all(lines.as_bytes());
    });
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let out = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stdout.read_to_end(&mut text);
        text
    });
    let err = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stderr.read_to_end(&mut text);
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > TIME_LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NativeError::Tool(format!(
                    "{} ran longer than {TIME_LIMIT:?}",
                    exe.display()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                return Err(NativeError::Tool(format!(
                    "waiting for the program: {error}"
                )))
            }
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    let _ = feed.join();
    let mut changed_files = Vec::new();
    folder_files(folder.path(), "", &mut changed_files);
    changed_files.retain(|(path, text)| {
        !inputs
            .files
            .iter()
            .any(|(given, was)| given == path && was == text)
    });
    changed_files.sort();
    Ok(NativeRun {
        status: status.code(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        changed_files,
    })
}

/// Every file below `dir`, by its path from the run's folder (`prefix`
/// names `dir`), with its text.
fn folder_files(dir: &Path, prefix: &str, files: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.path().is_dir() {
            folder_files(&entry.path(), &path, files);
        } else if let Ok(bytes) = std::fs::read(entry.path()) {
            files.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
}

fn write(path: &Path, text: &str) -> Result<(), NativeError> {
    std::fs::write(path, text)
        .map_err(|error| NativeError::Tool(format!("couldn't write {}: {error}", path.display())))
}

/// The entries of a program's output, each rendered as the interpreter
/// displays values (see `runtime/struck_rt.c` for the stream). A program
/// stopped partway leaves its last entry unfinished; it is dropped.
fn entries(stdout: &str) -> Vec<(u8, String)> {
    let bytes = stdout.as_bytes();
    let mut entries = Vec::new();
    let mut at = 0;
    let mut current: Option<(u8, String)> = None;
    let number = |at: &mut usize, end: u8| -> u64 {
        let start = *at;
        while *at < bytes.len() && bytes[*at] != end {
            *at += 1;
        }
        let value = std::str::from_utf8(&bytes[start..*at])
            .ok()
            .and_then(|digits| digits.parse().ok())
            .unwrap_or_default();
        *at += 1;
        value
    };
    while at < bytes.len() {
        let byte = bytes[at];
        at += 1;
        match byte {
            2 if at < bytes.len() => {
                current = Some((bytes[at], String::new()));
                at += 1;
            }
            3 => entries.extend(current.take()),
            1 if at < bytes.len() => {
                let kind = bytes[at];
                at += 1;
                let text = match kind {
                    b'd' | b'f' => {
                        let digits = if kind == b'd' { 16 } else { 8 };
                        let end = (at + digits).min(bytes.len());
                        let hex = std::str::from_utf8(&bytes[at..end]).unwrap_or_default();
                        at = end;
                        let bits = u64::from_str_radix(hex, 16).unwrap_or_default();
                        if kind == b'd' {
                            format!("{}", f64::from_bits(bits))
                        } else {
                            format!("{}", f32::from_bits(bits as u32))
                        }
                    }
                    b'c' => {
                        let code = number(&mut at, b';');
                        format!("{:?}", char::from_u32(code as u32).unwrap_or('\u{fffd}'))
                    }
                    // A string, quoted as a value or as written ('b').
                    b's' | b'b' => {
                        let length = number(&mut at, b':') as usize;
                        let end = (at + length).min(bytes.len());
                        let text = String::from_utf8_lossy(&bytes[at..end]).into_owned();
                        at = end;
                        if kind == b's' {
                            format!("{text:?}")
                        } else {
                            text
                        }
                    }
                    _ => String::new(),
                };
                if let Some((_, entry)) = &mut current {
                    entry.push_str(&text);
                }
            }
            _ => {
                if let Some((_, entry)) = &mut current {
                    entry.push(byte as char);
                }
            }
        }
    }
    entries
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, NativeError> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "struck-native-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).map_err(|error| {
            NativeError::Tool(format!("couldn't make {}: {error}", path.display()))
        })?;
        Ok(Scratch(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
