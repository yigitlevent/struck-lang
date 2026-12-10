//! The Struck-versus-Rust timing harness (07
//! §16.01). Each benchmark folder holds a Struck
//! program and its Rust twin (`rust/main.rs`), and may hold C files
//! (`c/*.c`) that both link. The harness raises their sizes to the timed
//! ones, builds the Struck program at `-O2` and the Rust one with
//! `rustc -C opt-level=3`, checks that both give the same checksum, and
//! times whole-process runs.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use super::{build_for, run, BuildOptions, Link, Mode, Scratch};
use crate::driver::{check_project, on_large_stack};
use crate::project::load_project;
use crate::test_support::TempProject;

/// How many times each program runs; the median is the result and the
/// fastest and slowest runs give the spread.
pub(super) const RUNS: usize = 10;

/// One benchmark: its folder and the sizes its timed runs use, by the name
/// of the `usize` function that returns each.
pub(super) struct Benchmark {
    pub name: &'static str,
    pub sizes: &'static [(&'static str, usize)],
}

/// The times of one program's runs, in milliseconds.
#[derive(Clone, Debug)]
pub(super) struct Timing {
    pub median: f64,
    pub fastest: f64,
    pub slowest: f64,
}

/// What a benchmark gave on both sides.
#[derive(Clone, Debug)]
pub(super) struct Measured {
    pub name: &'static str,
    pub sizes: Vec<(String, usize)>,
    pub checksum: String,
    pub struck: Timing,
    pub rust: Timing,
}

pub(super) fn benchmark_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/benchmarks")
}

/// `source` with each `let name(): usize { return N; };` (Struck) or
/// `fn name() -> usize { N }` (Rust) returning the size given for it.
pub(super) fn with_sizes(source: &str, sizes: &[(&str, usize)], rust: bool) -> String {
    let mut out = source.to_owned();
    for (name, value) in sizes {
        let (head, open, close) = if rust {
            (format!("fn {name}() -> usize {{ "), "", " }")
        } else {
            (format!("let {name}(): usize {{ "), "return ", "; }")
        };
        let start = out
            .find(&head)
            .unwrap_or_else(|| panic!("no `{name}()` to resize in {source}"));
        let end = start + out[start..].find(close).expect("the size function ends") + close.len();
        out.replace_range(start..end, &format!("{head}{open}{value}{close}"));
    }
    out
}

/// The C files a benchmark links, if it has a `c` folder.
fn c_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("c"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "c"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// Builds and times one benchmark on both sides.
pub(super) fn measure(benchmark: &Benchmark, scratch: &Path) -> Measured {
    let (struck_exe, rust_exe, checksum) = build_both(benchmark, scratch);
    Measured {
        name: benchmark.name,
        sizes: benchmark
            .sizes
            .iter()
            .map(|(name, value)| ((*name).to_owned(), *value))
            .collect(),
        checksum,
        struck: time(&struck_exe),
        rust: time(&rust_exe),
    }
}

/// Builds one benchmark on both sides at its sizes, runs each once and
/// checks that they agree: the two executables and the checksum.
pub(super) fn build_both(benchmark: &Benchmark, scratch: &Path) -> (PathBuf, PathBuf, String) {
    let dir = benchmark_root().join(benchmark.name);
    let c = c_files(&dir);
    // The Struck program, resized, built at -O2.
    let source = std::fs::read_to_string(dir.join("src/main.sr")).unwrap();
    let schema = std::fs::read_to_string(dir.join("types/main.srd")).ok();
    let struck_exe = scratch.join(format!("{}-struck", benchmark.name));
    build_struck(
        &with_sizes(&source, benchmark.sizes, false),
        schema.as_deref(),
        &c,
        Mode::Release,
        &struck_exe,
    )
    .unwrap_or_else(|error| panic!("{}: {error}", benchmark.name));
    let native = run(&struck_exe, None).unwrap();
    let checksum = native.returned().unwrap_or_else(|| {
        panic!(
            "{}: the Struck program didn't return: {native:?}",
            benchmark.name
        )
    });
    let rust_exe = build_rust(benchmark, &dir, &c, scratch);
    let output = Command::new(&rust_exe).output().unwrap();
    let rust_checksum = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    assert_eq!(
        checksum, rust_checksum,
        "{}: Struck and Rust checksums differ",
        benchmark.name
    );
    (struck_exe, rust_exe, checksum)
}

/// Builds a Struck program (and its schema) in `mode` into `exe`, linking
/// the C files `c`.
pub(super) fn build_struck(
    source: &str,
    schema: Option<&str>,
    c: &[PathBuf],
    mode: Mode,
    exe: &Path,
) -> Result<(), String> {
    let project = TempProject::new("benchmark");
    project.write("src/main.sr", source);
    if let Some(schema) = schema {
        project.write("types/main.srd", schema);
    }
    let link = Link {
        files: c.to_vec(),
        libraries: Vec::new(),
    };
    let loaded = load_project(project.path()).unwrap();
    let exe = exe.to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .cloned()
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
        let options = BuildOptions {
            link,
            ..BuildOptions::for_mode(mode)
        };
        build_for(&checked, Some("main"), &options, &exe)
    })
    .map_err(|error| error.to_string())
}

/// The Rust twin, resized, built with `rustc -C opt-level=3`, linking the
/// same C files compiled by `clang -O2`.
fn build_rust(benchmark: &Benchmark, dir: &Path, c: &[PathBuf], scratch: &Path) -> PathBuf {
    let rust_source = std::fs::read_to_string(dir.join("rust/main.rs")).unwrap();
    let rust_file = scratch.join(format!("{}.rs", benchmark.name));
    std::fs::write(&rust_file, with_sizes(&rust_source, benchmark.sizes, true)).unwrap();
    let rust_exe = scratch.join(format!("{}-rust", benchmark.name));
    let mut rustc = Command::new("rustc");
    rustc.args(["-C", "opt-level=3", "--edition", "2021", "-o"]);
    rustc.arg(&rust_exe).arg(&rust_file);
    for (index, file) in c.iter().enumerate() {
        let object = scratch.join(format!("{}-{index}.o", benchmark.name));
        let status = Command::new("clang")
            .args(["-O2", "-c", "-o"])
            .arg(&object)
            .arg(file)
            .status()
            .unwrap();
        assert!(
            status.success(),
            "{}: clang {}",
            benchmark.name,
            file.display()
        );
        rustc
            .arg("-C")
            .arg(format!("link-arg={}", object.display()));
    }
    let output = rustc.output().unwrap();
    assert!(
        output.status.success(),
        "{}: rustc failed:\n{}",
        benchmark.name,
        String::from_utf8_lossy(&output.stderr)
    );
    rust_exe
}

/// Runs `exe` [`RUNS`] times, after one run to warm the caches.
pub(super) fn time(exe: &Path) -> Timing {
    let _ = Command::new(exe).output();
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let started = Instant::now();
            let output = Command::new(exe).output().unwrap();
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            assert!(output.status.success(), "{}: {output:?}", exe.display());
            elapsed
        })
        .collect();
    times.sort_by(f64::total_cmp);
    Timing {
        median: (times[RUNS / 2 - 1] + times[RUNS / 2]) / 2.0,
        fastest: times[0],
        slowest: times[RUNS - 1],
    }
}

/// The first line a tool prints for `--version`.
pub(super) fn tool_version(tool: &str) -> String {
    Command::new(tool)
        .arg("--version")
        .output()
        .ok()
        .and_then(|output| {
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "unavailable".to_owned())
}

/// The CPU model, from `/proc/cpuinfo`.
pub(super) fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, model)| model.trim().to_owned())
        })
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Today's date in UTC, `YYYY-MM-DD`.
pub(super) fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        / 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A scratch folder for the builds.
pub(super) fn scratch() -> Scratch {
    Scratch::new().unwrap()
}
