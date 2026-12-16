//! Comments and messages in `src/` and `compiler/assets/` cite a design section or
//! nothing: plans are deleted when their row is done, so a reference to
//! one, to its steps or to a development phase leads nowhere.

use std::fs;
use std::path::{Path, PathBuf};

fn source_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).expect("the folder is readable") {
        let path = entry.expect("the entry is readable").path();
        if path.is_dir() {
            source_files(&path, files);
        } else if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("rs" | "sr" | "srd" | "c" | "h")
        ) {
            files.push(path);
        }
    }
}

/// Whether `text` holds `word`, a space, then a digit: `Plan 004`, `Step 6`.
fn cites(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let mut after = text[at + word.len()..].chars();
        !before.is_some_and(char::is_alphanumeric)
            && matches!(after.next(), Some(' ' | '0'))
            && after.next().is_some_and(|c| c.is_ascii_digit())
    })
}

#[test]
fn rejects_references_to_plans_steps_and_phases() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    source_files(&root.join("src"), &mut files);
    source_files(&root.join("compiler/assets/runtime"), &mut files);
    source_files(&root.join("compiler/assets/stl"), &mut files);
    let words = ["Plan", "plan", "Step", "Steps", "Phase", "Slice", "slice"];
    let mut found = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("the file is text");
        for (index, line) in text.lines().enumerate() {
            if words.iter().any(|word| cites(line, word)) {
                found.push(format!("{}:{}: {}", file.display(), index + 1, line.trim()));
            }
        }
    }
    assert!(
        found.is_empty(),
        "cite a design section instead of a plan, step or phase:\n{}",
        found.join("\n")
    );
}
