//! `struck init`: a new project directory.

use std::path::Path;
use std::process::ExitCode;

use super::USAGE_ERROR;
use crate::project::manifest::parse_manifest;

/// The generated `AGENTS.md`, a short guide for agents writing Struck. A
/// test checks its `struck-types` and `struck` code blocks.
const AGENTS_TEMPLATE: &str = include_str!("templates/AGENTS.md");

pub(super) fn run(name: &str) -> ExitCode {
    let files = files(name);
    // The manifest's own check judges the name.
    let (_, manifest) = &files[0];
    let manifest = String::from_utf8_lossy(manifest);
    if let Err(diagnostics) = parse_manifest(&manifest) {
        for diagnostic in diagnostics {
            eprintln!("struck init: {}", diagnostic.message);
        }
        return ExitCode::from(USAGE_ERROR);
    }
    let root = Path::new(name);
    if root.exists() {
        eprintln!("struck init: `{name}` already exists; choose another name or remove it");
        return ExitCode::from(USAGE_ERROR);
    }
    if let Err(error) = write(root, &files) {
        eprintln!("struck init: can't write `{name}`: {error}");
        return ExitCode::FAILURE;
    }
    outln!("created {name}: run `cd {name} && struck check`");
    ExitCode::SUCCESS
}

pub(super) fn write(root: &Path, files: &[(&str, Vec<u8>)]) -> std::io::Result<()> {
    // `create_dir` fails if the directory appeared since the check above,
    // so an existing directory is never written into.
    std::fs::create_dir(root)?;
    for (path, bytes) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

/// The files of a new project, by path; the manifest first. The Struck
/// icon goes in `assets/` (05 §14.01.01), named by no `assets` entry.
pub(super) fn files(name: &str) -> Vec<(&'static str, Vec<u8>)> {
    let manifest = format!(
        r#"{{
  "name": "{name}",
  "version": "0.1.0",
  "kind": "binary",
  "target": "{target}",
  "stl": "default",
  "assets": {{}},
  "dependencies": {{}},
  "dev_dependencies": {{}},
  "scripts": {{
    "check": "struck check",
    "start": "struck build && ./.out/{target}/debug/{name}"
  }}
}}
"#,
        name = name.replace('\\', "\\\\").replace('"', "\\\""),
        target = crate::layout::default_target().triple
    );
    let texts = vec![
        ("struck.json", manifest),
        ("struck-lock.json", "{}\n".to_owned()),
        ("AGENTS.md", agents_guide(name)),
        (".gitignore", "/.out/\n".to_owned()),
        ("src/main.sr", "let main() {}\n".to_owned()),
        (
            "tests/main.tests.sr",
            "// The tests of `src/main.sr`, which they see without an import.\n\
             // `struck test` runs them all; `struck check` runs those with no effects.\n\
             test \"arithmetic\" {\n  assert(2 + 2 == 4);\n}\n"
                .to_owned(),
        ),
        (
            "types/main.srd",
            "// The types of module `main`; `src/main.sr` holds its code.\n".to_owned(),
        ),
    ];
    let mut files: Vec<(&'static str, Vec<u8>)> = texts
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes()))
        .collect();
    files.push((
        "assets/struck.svg",
        include_bytes!("../../branding/struck.svg").to_vec(),
    ));
    files.push((
        "assets/struck.png",
        include_bytes!("../../branding/struck.png").to_vec(),
    ));
    files
}

pub(super) fn agents_guide(name: &str) -> String {
    AGENTS_TEMPLATE.replace("{{name}}", name)
}
