//! `struck run`: a script from the nearest `struck.json`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::project::manifest::{parse_manifest, MANIFEST_FILE};

pub(super) fn run(script: &str, arguments: &[String]) -> ExitCode {
    let start = match std::env::current_dir() {
        Ok(start) => start,
        Err(error) => {
            eprintln!("struck run: can't read the working directory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(root) = nearest_manifest(&start) else {
        eprintln!(
            "struck run: no `{MANIFEST_FILE}` in `{}` or above it; `struck init <name>` makes a project",
            start.display()
        );
        return ExitCode::FAILURE;
    };
    let text = match std::fs::read_to_string(root.join(MANIFEST_FILE)) {
        Ok(text) => text,
        Err(error) => {
            eprintln!(
                "struck run: can't read `{}`: {error}",
                root.join(MANIFEST_FILE).display()
            );
            return ExitCode::FAILURE;
        }
    };
    let manifest = match parse_manifest(&text) {
        Ok(manifest) => manifest,
        Err(diagnostics) => {
            for diagnostic in &diagnostics {
                eprintln!("{}", super::check::render(&root, diagnostic));
            }
            return ExitCode::FAILURE;
        }
    };
    let Some((_, command)) = manifest.scripts.iter().find(|(name, _)| name == script) else {
        let mut names: Vec<&str> = manifest
            .scripts
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        names.sort_unstable();
        let known = if names.is_empty() {
            "it has none".to_owned()
        } else {
            format!("it has {}", names.join(", "))
        };
        eprintln!("struck run: `{MANIFEST_FILE}` has no script `{script}`; {known}");
        return ExitCode::FAILURE;
    };
    // `"$@"` appends the arguments to the command as separate words, each
    // exactly as given; `sh` is `$0`.
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{command} \"$@\""))
        .arg("sh")
        .args(arguments)
        .current_dir(&root)
        .status();
    match status {
        Ok(status) => ExitCode::from(exit_code(status)),
        Err(error) => {
            eprintln!("struck run: can't start `sh`: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The directory of the nearest `struck.json`, from `start` upward.
fn nearest_manifest(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|directory| directory.join(MANIFEST_FILE).is_file())
        .map(Path::to_path_buf)
}

/// The script's exit code; 128 plus the signal when a signal ended it, as
/// a shell reports it.
fn exit_code(status: std::process::ExitStatus) -> u8 {
    if let Some(code) = status.code() {
        return u8::try_from(code).unwrap_or(1);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return u8::try_from(128 + signal).unwrap_or(1);
        }
    }
    1
}
