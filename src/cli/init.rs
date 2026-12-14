//! `struck init`: a new project directory.

use std::path::Path;
use std::process::ExitCode;

use super::USAGE_ERROR;
use crate::project::manifest::parse_manifest;

/// The generated `AGENTS.md`, a short guide for agents writing Struck. A
/// test checks its `struck-types` and `struck` code blocks.
const AGENTS_TEMPLATE: &str = include_str!("templates/AGENTS.md");

/// What `struck init` makes (05 §14.01.01).
#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub(crate) enum Kind {
    /// A program, with `main`
    Binary,
    /// A package other projects depend on
    Library,
}

/// The release workflow `-g` writes (05 §14.01.01).
const RELEASE_TEMPLATE: &str = include_str!("templates/release.yml");

pub(super) fn run(name: &str, kind: Kind, workflow: bool) -> ExitCode {
    if workflow && kind != Kind::Library {
        eprintln!(
            "struck init: only a library is released by tag; add `--kind library` to write the workflow"
        );
        return ExitCode::from(USAGE_ERROR);
    }
    let files = files_of(name, kind, workflow);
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

/// The files of a new program, by path; the manifest first.
#[cfg(test)]
pub(super) fn files(name: &str) -> Vec<(&'static str, Vec<u8>)> {
    files_of(name, Kind::Binary, false)
}

/// The files of a new project, by path; the manifest first. The Struck
/// icon goes in `assets/` (05 §14.01.01), named by no `assets` entry.
pub(super) fn files_of(name: &str, kind: Kind, workflow: bool) -> Vec<(&'static str, Vec<u8>)> {
    let target = crate::layout::default_target().triple;
    let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
    let (kind_name, scripts) = match kind {
        Kind::Binary => (
            "binary",
            format!(
                r#"    "check": "struck check",
    "start": "struck build && ./.out/{target}/debug/{quoted}""#
            ),
        ),
        Kind::Library => (
            "library",
            r#"    "check": "struck check",
    "test": "struck test""#
                .to_owned(),
        ),
    };
    let manifest = format!(
        r#"{{
  "name": "{quoted}",
  "version": "0.1.0",
  "kind": "{kind_name}",
  "struck": "{line}",
  "target": "{target}",
  "stl": "default",
  "assets": {{}},
  "dependencies": {{}},
  "dev_dependencies": {{}},
  "scripts": {{
{scripts}
  }}
}}
"#,
        line = crate::project::packages::compiler_line(),
    );
    let mut texts = vec![
        ("struck.json", manifest),
        ("struck-lock.json", "{}\n".to_owned()),
        ("AGENTS.md", agents_guide(name)),
        (".gitignore", "/.out/\n".to_owned()),
    ];
    match kind {
        Kind::Binary => texts.extend([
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
        ]),
        Kind::Library => texts.extend([
            (
                "src/lib.sr",
                "// A project that depends on this package imports what `export` marks:\n\
                 // `import <name>:lib(double);`.\n\
                 export let double(n: i32): i32 {\n  return n * 2;\n}\n"
                    .to_owned(),
            ),
            (
                "tests/lib.tests.sr",
                "// The tests of `src/lib.sr`, which they see without an import.\n\
                 test \"double\" {\n  assert(double(2) == 4);\n}\n"
                    .to_owned(),
            ),
            (
                "types/lib.srd",
                "// The types of module `lib`; `src/lib.sr` holds its code.\n".to_owned(),
            ),
        ]),
    }
    if workflow {
        texts.push((
            ".github/workflows/release.yml",
            RELEASE_TEMPLATE.replace("{{version}}", crate::VERSION),
        ));
    }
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
