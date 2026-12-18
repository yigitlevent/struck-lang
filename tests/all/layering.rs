//! The layering of the compiler's modules (04 §11.01 "Module layering"):
//! no top-level module of `src/` may depend on one that depends on it.
//!
//! A module depends on another when a file of it, outside its tests, names
//! `crate::other` in code. Comments and test-only files don't count.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Every `.rs` file under `path` that is not test-only: `tests.rs`, a `tests` folder,
/// `test_helpers.rs`, and any module declared under `#[cfg(test)]`.
fn code_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_owned());
        return;
    }
    let entries: Vec<PathBuf> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    let mut test_only: BTreeSet<String> = ["tests".to_owned(), "test_helpers".to_owned()].into();
    for file in entries.iter().filter(|entry| entry.is_file()) {
        let text = std::fs::read_to_string(file).unwrap();
        let mut gated = false;
        for line in text.lines().map(str::trim) {
            if gated {
                let declared = line
                    .trim_start_matches("pub(crate) ")
                    .trim_start_matches("pub ")
                    .strip_prefix("mod ")
                    .and_then(|rest| rest.strip_suffix(';'));
                if let Some(name) = declared {
                    test_only.insert(name.to_owned());
                }
            }
            gated = line == "#[cfg(test)]";
        }
    }
    for entry in entries {
        let stem = entry.file_stem().unwrap().to_string_lossy().into_owned();
        if test_only.contains(&stem) {
            continue;
        }
        if entry.is_dir() {
            code_files(&entry, out);
        } else if entry.extension().is_some_and(|extension| extension == "rs") {
            out.push(entry);
        }
    }
}

/// Which modules each top-level module names, with one place it does.
fn dependencies() -> BTreeMap<String, BTreeMap<String, String>> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut modules: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for entry in std::fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        if ["lib", "main", "test_support"].contains(&name.as_str()) {
            continue;
        }
        let mut files = Vec::new();
        code_files(&path, &mut files);
        modules.insert(name, files);
    }
    let mut dependencies: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (module, files) in &modules {
        let found = dependencies.entry(module.clone()).or_default();
        for file in files {
            let text = std::fs::read_to_string(file).unwrap();
            for (number, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                for rest in code.split("crate::").skip(1) {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_lowercase() || *c == '_')
                        .collect();
                    if name != *module && modules.contains_key(&name) {
                        let at = file.strip_prefix(&src).unwrap().display();
                        found
                            .entry(name)
                            .or_insert_with(|| format!("src/{at}:{}", number + 1));
                    }
                }
            }
        }
    }
    dependencies
}

/// A path from `from` back to `from`, if its dependencies lead there.
fn circle(
    dependencies: &BTreeMap<String, BTreeMap<String, String>>,
    from: &str,
) -> Option<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![(from.to_owned(), vec![from.to_owned()])];
    while let Some((module, path)) = stack.pop() {
        for (next, at) in &dependencies[&module] {
            let mut path = path.clone();
            path.push(format!("{next} ({at})"));
            if next == from {
                return Some(path);
            }
            if seen.insert(next.clone()) {
                stack.push((next.clone(), path));
            }
        }
    }
    None
}

#[test]
fn rejects_modules_that_depend_on_each_other_in_a_circle() {
    let dependencies = dependencies();
    assert!(
        dependencies.len() > 20,
        "the modules of src/ were not found"
    );
    assert!(
        dependencies["lower"].contains_key("ir")
            && dependencies["driver"].contains_key("typecheck"),
        "the dependencies were not read: {dependencies:#?}"
    );
    let circles: Vec<String> = dependencies
        .keys()
        .filter_map(|module| circle(&dependencies, module))
        .map(|path| path.join(" -> "))
        .collect();
    assert!(
        circles.is_empty(),
        "modules depend on each other in a circle:\n{}",
        circles.join("\n")
    );
}

/// The modules a second backend shares stay free of the LLVM one, and the
/// leaves stay leaves.
#[test]
fn rejects_a_dependency_from_a_shared_module_on_a_backend_or_a_stage() {
    let dependencies = dependencies();
    for (module, forbidden) in [
        ("ir", vec!["llvm", "native", "lower", "interp"]),
        ("lower", vec!["llvm", "native", "interp"]),
        // The interpreter runs the typed IR, not the LLVM text (04 §11.01.06).
        ("interp", vec!["llvm", "native"]),
        ("semantic", vec!["driver"]),
    ] {
        for other in forbidden {
            assert!(
                !dependencies[module].contains_key(other),
                "`{module}` depends on `{other}` at {}",
                dependencies[module][other]
            );
        }
    }
    for leaf in ["target", "runtime", "source", "effect"] {
        assert!(
            dependencies[leaf].is_empty(),
            "`{leaf}` depends on {:?}",
            dependencies[leaf]
        );
    }
}
