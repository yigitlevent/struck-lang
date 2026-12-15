//! Test helpers shared by the unit tests and the integration tests.
//!
//! The library compiles this module under `#[cfg(test)]`; `tests/all/common/`
//! includes the same file by path. It therefore uses only `std`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// A project directory under the system temp directory, removed on drop.
pub struct TempProject(pub PathBuf);

impl TempProject {
    /// An empty project directory. `label` names the suite in the path, so a
    /// leftover directory shows which tests made it.
    pub fn new(label: &str) -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "struck-{label}-test-{}-{time}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A project whose only module is `src/main.sr`.
    pub fn with_source(label: &str, source: &str) -> Self {
        Self::with_files(label, "", source)
    }

    /// A project of a schema module `types/main.srd` (left out when `types`
    /// is empty) and a code module `src/main.sr`.
    pub fn with_files(label: &str, types: &str, source: &str) -> Self {
        let project = Self::new(label);
        if !types.is_empty() {
            project.write("types/main.srd", types);
        }
        project.write("src/main.sr", source);
        project
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes `text` to `relative`, creating its directories.
    pub fn write(&self, relative: &str, text: &str) {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    /// Writes `bytes` to `relative`, creating its directories.
    pub fn write_bytes(&self, relative: &str, bytes: &[u8]) {
        let path = self.0.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    /// Copies a conformance fixture's files from `fixture`: its modules,
    /// its manifest and lock, and its `assets/` and `packages/` folders,
    /// each one it has.
    pub fn copy_fixture(&self, fixture: &Path) {
        for file in [
            "src/main.sr",
            "types/main.srd",
            "struck.json",
            "struck-lock.json",
        ] {
            if let Ok(bytes) = fs::read(fixture.join(file)) {
                self.write_bytes(file, &bytes);
            }
        }
        copy_tree(&fixture.join("assets"), &self.0.join("assets"));
        copy_tree(&fixture.join("packages"), &self.0.join("packages"));
    }
}

/// Copies the folder `from` to `to`, if there is one.
pub fn copy_tree(from: &Path, to: &Path) {
    let Ok(entries) = fs::read_dir(from) else {
        return;
    };
    fs::create_dir_all(to).unwrap();
    for entry in entries {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A type whose destructor the destruction log shows, written before a run
/// test's own schema and source.
pub const GUARD_SCHEMA: &str =
    "type Guard = { id: i32; } impl Guard = { let drop(mut this): unit; }";
pub const GUARD_SOURCE: &str = "impl Guard = { let drop(this) { } }";

/// Source files `depth` levels deep in each way code can nest, named by
/// shape. The parser must reject what is too deep with one diagnostic, and
/// nothing may overflow the stack.
pub fn deep_sources(depth: usize) -> Vec<(&'static str, String)> {
    let n = depth;
    vec![
        (
            "parens",
            format!(
                "let f(): i32 {{ return {}1{}; }}",
                "(".repeat(n),
                ")".repeat(n)
            ),
        ),
        (
            "negation",
            format!("let f(): i32 {{ return {}1; }}", "-".repeat(n)),
        ),
        (
            "not",
            format!("let f(): bool {{ return {}true; }}", "!".repeat(n)),
        ),
        (
            "tries",
            format!("let f(x: i32) {{ let r = {}x; }}", "try ".repeat(n)),
        ),
        (
            "sum",
            format!("let f(): i32 {{ return 1{}; }}", " + 1".repeat(n)),
        ),
        (
            "pipeline",
            format!("let f(x: i32): i32 {{ return x{}; }}", " |> g".repeat(n)),
        ),
        (
            "loops",
            format!(
                "let f(b: bool) {{ {}{} }}",
                "while (b) { ".repeat(n),
                "}".repeat(n)
            ),
        ),
        (
            "ifs",
            format!(
                "let f(b: bool) {{ {}{} }}",
                "if (b) { ".repeat(n),
                "}".repeat(n)
            ),
        ),
        (
            "reference_type",
            format!("let f(x: {}i32) {{ }}", "&".repeat(n)),
        ),
        (
            "fields",
            format!("let f(x: i32): i32 {{ return x{}; }}", ".a".repeat(n)),
        ),
        (
            "calls",
            format!("let f(): i32 {{ return g{}; }}", "()".repeat(n)),
        ),
        (
            "indexes",
            format!("let f(x: i32): i32 {{ return x{}; }}", "[0]".repeat(n)),
        ),
        (
            "lambdas",
            format!(
                "let f() {{ let g = {}1{}; }}",
                "(x: i32) => { ".repeat(n),
                " }".repeat(n)
            ),
        ),
        (
            "matches",
            format!(
                "let f(b: bool): i32 {{ return {}1{}; }}",
                "match (b) { true => { ".repeat(n),
                " }; false => { 0 }; }".repeat(n)
            ),
        ),
        (
            "records",
            format!(
                "let f() {{ let b = {}1{}; }}",
                "Box { v: ".repeat(n),
                "; }".repeat(n)
            ),
        ),
        (
            "patterns",
            format!(
                "let f(w: W): i32 {{ return match (w) {{ W {{ inner: {}x{} }} => {{ 1 }} }}; }}",
                "W.W { inner: ".repeat(n),
                " }".repeat(n)
            ),
        ),
        ("unclosed", format!("let f() {{ {}", "(".repeat(n))),
    ]
}

/// A xorshift generator: deterministic and dependency-free, for the seeded
/// fuzz and property tests.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..bound`, or 0 for an empty bound.
    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next() % bound as u64) as usize
        }
    }

    /// The seed from `STRUCK_FUZZ_SEED`, or `default`, made odd: a zero
    /// state would stay zero.
    pub fn from_env(default: u64) -> Rng {
        let seed: u64 = std::env::var("STRUCK_FUZZ_SEED")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(default);
        Rng(seed | 1)
    }
}

/// The time budget from `STRUCK_FUZZ_SECONDS`, if it is set: a fuzz test
/// runs cases until it is spent instead of a count.
pub fn fuzz_seconds() -> Option<std::time::Duration> {
    std::env::var("STRUCK_FUZZ_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .map(std::time::Duration::from_secs)
}

/// The case count from `STRUCK_FUZZ_CASES`, or `default`.
pub fn fuzz_cases(default: usize) -> usize {
    std::env::var("STRUCK_FUZZ_CASES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// The stack of each [`for_each_fixture`] worker: the analysis stack
/// (`driver::ANALYSIS_STACK_BYTES`), with room for a test's own frames.
const FIXTURE_WORKER_STACK_BYTES: usize = 256 * 1024 * 1024;

/// Runs `check` on every item, spread over one worker thread per core, each
/// on a stack large enough for the analysis. A panic is caught and kept with
/// the item's `name` (unless its message starts with it already); when every item has run, the call fails once, listing
/// each failure in the items' order, so a run names the same first failure
/// every time. On success it gives each item's result, in the items' order.
///
/// A test that loops over fixtures, samples or cases runs them through this,
/// never through a `for` loop: one long sweep on one core makes the whole
/// suite wait for it.
pub fn for_each_fixture<T: Sync, R: Send>(
    items: &[T],
    name: impl Fn(&T) -> String + Sync,
    check: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    // `STRUCK_TEST_WORKERS` caps the workers: `scripts/fuzz.sh` runs one
    // process per core, each with one worker.
    let workers = std::env::var("STRUCK_TEST_WORKERS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&count| count > 0)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|count| count.get())
                .unwrap_or(4)
        })
        .min(items.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let outcomes = std::sync::Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .stack_size(FIXTURE_WORKER_STACK_BYTES)
                .spawn_scoped(scope, || loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    let outcome =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(item)))
                            .map_err(|payload| {
                                let message = payload
                                    .downcast_ref::<String>()
                                    .cloned()
                                    .or_else(|| {
                                        payload.downcast_ref::<&str>().map(|text| text.to_string())
                                    })
                                    .unwrap_or_else(|| "a panic without a message".to_owned());
                                let name = name(item);
                                if message.starts_with(&format!("{name}:")) {
                                    message
                                } else {
                                    format!("{name}: {message}")
                                }
                            });
                    outcomes.lock().unwrap().push((index, outcome));
                })
                .expect("start a fixture worker");
        }
    });
    let mut outcomes = outcomes.into_inner().unwrap();
    outcomes.sort_by_key(|(index, _)| *index);
    let failures: Vec<String> = outcomes
        .iter()
        .filter_map(|(_, outcome)| outcome.as_ref().err().cloned())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} failed:\n\n{}",
        failures.len(),
        items.len(),
        failures.join("\n\n")
    );
    outcomes
        .into_iter()
        .map(|(_, outcome)| outcome.unwrap_or_else(|_| unreachable!()))
        .collect()
}
