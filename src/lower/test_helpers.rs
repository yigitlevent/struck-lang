//! What lowering refuses of the programs the interpreter runs, against the
//! list in `refusals.txt` (04 §11.01.06 "What it runs"): lowering must
//! refuse nothing the interpreter runs, so the list only shrinks.

use std::path::Path;

use crate::driver::CheckedProject;

use super::{lower, lower_tests, LowerError};

/// The list of refusals: a line a program, its name (a conformance
/// fixture's id, or an interpreter test's name), a tab, the hash of its
/// files, a tab, and what lowering refused.
const REFUSALS: &str = include_str!("refusals.txt");

/// What lowering refuses of the project's `main` and of its tests, or
/// `None` when both lower. The project checked without errors.
pub(crate) fn refusal(checked: &CheckedProject) -> Option<String> {
    let describe = |part: &str, error: LowerError| -> String {
        let place = error
            .range
            .as_ref()
            .map(|range| {
                let file = Path::new(&range.path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!(" at {file}:{}", range.start_byte)
            })
            .unwrap_or_default();
        format!("{part}: {}{place}", error.message)
    };
    // A `main` with parameters is no program the interpreter runs.
    let cx = super::Lowerer::new(checked);
    let has_main = cx
        .entry("main")
        .is_some_and(|key| cx.index.functions[&key].1.parameters.is_empty());
    if has_main {
        if let Err(error) = lower(checked, "main") {
            return Some(describe("main", error));
        }
    }
    let tests = crate::stage::test_keys(checked);
    if tests.is_empty() {
        return None;
    }
    lower_tests(checked, &tests)
        .err()
        .map(|error| describe("tests", error))
}

/// The hash of the project's source files (FNV-1a over each path under
/// `src/`, `types/` and `tests/` and its text, in path order), which tells
/// one program of a test from another.
pub(crate) fn program_hash(root: &Path) -> String {
    let mut files = Vec::new();
    for folder in ["src", "types", "tests"] {
        collect(&root.join(folder), &mut files);
    }
    files.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for path in files {
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let text = std::fs::read(&path).unwrap_or_default();
        for byte in relative.to_string_lossy().bytes().chain([0]).chain(text) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn collect(folder: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// The listed refusal of the program named `name` whose files hash to
/// `hash`, or `None` when the list has no line for it.
pub(crate) fn listed_refusal(name: &str, hash: &str) -> Option<&'static str> {
    REFUSALS.lines().find_map(|line| {
        let mut parts = line.splitn(3, '\t');
        let (listed_name, listed_hash, refusal) = (parts.next()?, parts.next()?, parts.next()?);
        (listed_name == name && listed_hash == hash).then_some(refusal)
    })
}

/// The line of `refusals.txt` for a program and what lowering refused.
pub(crate) fn refusal_line(name: &str, hash: &str, refusal: &str) -> String {
    format!("{name}\t{hash}\t{refusal}")
}

/// Checks that lowering refuses of the project at `root` exactly what the
/// list says, by the name of the running test.
pub(crate) fn assert_listed_refusal(checked: &CheckedProject, root: &Path, name: &str) {
    let hash = program_hash(root);
    let got = refusal(checked);
    let listed = listed_refusal(name, &hash);
    assert!(
        got.as_deref() == listed,
        "lowering refuses {got:?}, the list {listed:?}: the line of src/lower/refusals.txt is {:?}",
        got.as_deref()
            .map(|refusal| refusal_line(name, &hash, refusal))
            .unwrap_or_else(|| "none".to_owned())
    );
}
