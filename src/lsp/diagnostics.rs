//! `code.check` results as LSP diagnostics.

use super::position::{position_of, Encoding};
use super::uri::file_uri;
use crate::diagnostic::{Diagnostic, Severity};
use crate::source::SourceRange;
use lsp_types::{
    CodeDescription, DiagnosticRelatedInformation, DiagnosticSeverity, Location, NumberOrString,
    Range, Uri,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// The project a file belongs to: the nearest folder above it with a
/// `struck.json`, else the folder holding the `src/`, `types/` or `tests/`
/// tree it is in. `None` for a file outside any project, and for one in the `src/` of
/// a Rust crate (a `Cargo.toml` and no `struck.json`): the compiler's own
/// prelude is checked as the prelude, not as a module of a project
/// (`prelude_place`).
pub fn project_root(file: &Path) -> Option<PathBuf> {
    let mut tree_parent = None;
    for folder in file.ancestors().skip(1) {
        if folder.join("struck.json").is_file() {
            return Some(folder.to_path_buf());
        }
        if tree_parent.is_none()
            && matches!(
                folder.file_name().and_then(|name| name.to_str()),
                Some("src" | "types" | "tests")
            )
        {
            tree_parent = folder.parent().map(Path::to_path_buf);
        }
    }
    tree_parent.filter(|folder| !folder.join("Cargo.toml").is_file())
}

/// The folders of the compiler's own prelude under `stl/`, each with its
/// files' extension and the prelude path their joined text is checked at
/// (05 §14.01.06).
const PRELUDE_FOLDERS: [(&str, &str, &str); 2] = [
    ("types", "srd", crate::project::PRELUDE_PATH),
    ("src", "sr", crate::project::PRELUDE_CODE_PATH),
];

/// The compiler's `stl/` folder, for the folder its prelude is checked in:
/// `stl/types/core`, which has no `types/` or `src/` of its own, so the
/// check sees a project with no modules.
fn stl_of(root: &Path) -> Option<&Path> {
    let named = |folder: &Path, name: &str| folder.file_name().is_some_and(|found| found == name);
    let types = root.parent()?;
    let stl = types.parent()?;
    (named(root, "core") && named(types, "types") && named(stl, "stl")).then_some(stl)
}

/// Whether `root` is the `stl/types/core` of the compiler: the `core`
/// layer's two files are there, and no Struck project holds them but the
/// one whose `assets/` folder they are in, as `compiler/` holds them.
pub fn is_prelude_folder(root: &Path) -> bool {
    stl_of(root).is_some_and(|stl| {
        let holder = stl
            .parent()
            .filter(|folder| folder.file_name().is_some_and(|name| name == "assets"))
            .and_then(Path::parent);
        stl.join("types/core/core.srd").is_file()
            && stl.join("src/core/core.sr").is_file()
            && !stl
                .ancestors()
                .any(|folder| folder.join("struck.json").is_file() && Some(folder) != holder)
    })
}

/// For one of the compiler's own prelude files (a layer's file in
/// `stl/types/core/` or `stl/src/core/`): the folder the prelude is
/// checked in, and the file's own path, which names it among the open
/// files.
pub fn prelude_place(file: &Path) -> Option<(PathBuf, String)> {
    let core = file.parent()?;
    let stl = core.parent()?.parent()?;
    let root = stl.join("types/core");
    let layer = |(folder, extension, _): &(&str, &str, &str)| {
        file.extension().is_some_and(|found| found == *extension)
            && core == stl.join(folder).join("core")
            && crate::project::PRELUDE_LAYERS
                .iter()
                .any(|layer| file.file_stem().is_some_and(|stem| stem == *layer))
    };
    (PRELUDE_FOLDERS.iter().any(layer) && is_prelude_folder(&root))
        .then(|| (root, file.to_string_lossy().into_owned()))
}

/// One layer's file of the compiler's own prelude: its path, and the bytes
/// it has in the prelude text it is joined into.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Part {
    /// The file's absolute path: `file_of` gives it back whatever the root.
    pub path: String,
    pub start: usize,
    pub end: usize,
}

/// The layer files a checked prelude text is joined from, by prelude path.
/// Empty for a project, whose prelude is the compiler's.
#[derive(Clone, Debug, Default)]
pub struct Parts(BTreeMap<String, Vec<Part>>);

impl Parts {
    /// For a layer file: the prelude path it is checked at, and itself.
    pub fn joined(&self, file: &str) -> Option<(&str, &Part)> {
        self.0.iter().find_map(|(path, parts)| {
            let part = parts.iter().find(|part| part.path == file)?;
            Some((path.as_str(), part))
        })
    }

    /// The layer file that holds byte `offset` of the prelude text at
    /// `path`: the last one, for the text's end.
    pub fn at(&self, path: &str, offset: usize) -> Option<&Part> {
        let parts = self.0.get(path)?;
        parts
            .iter()
            .find(|part| offset < part.end)
            .or_else(|| parts.last())
    }

    /// Every layer file's path.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.0.values().flatten().map(|part| part.path.as_str())
    }
}

/// The compiler's own prelude as the check takes it: each prelude path's
/// text, joined from its layer files in the order the compiler joins them
/// (02 §08.02), and where each file's text is in it. A file's text is the
/// editor's when it is in `open` (by the file's path), else the working
/// tree's, never the binary's.
pub fn prelude_parts(
    root: &Path,
    open: &BTreeMap<String, String>,
) -> (Parts, BTreeMap<String, String>) {
    let mut parts = Parts::default();
    let mut texts = BTreeMap::new();
    let Some(stl) = stl_of(root) else {
        return (parts, texts);
    };
    for (folder, extension, path) in PRELUDE_FOLDERS {
        let mut joined = String::new();
        let mut files = Vec::new();
        for layer in crate::project::PRELUDE_LAYERS {
            let file = stl
                .join(folder)
                .join("core")
                .join(format!("{layer}.{extension}"));
            let name = file.to_string_lossy().into_owned();
            let text = match open.get(&name) {
                Some(text) => text.clone(),
                None => match std::fs::read_to_string(&file) {
                    Ok(text) => text,
                    Err(_) => continue,
                },
            };
            let start = joined.len();
            joined.push_str(&text);
            files.push(Part {
                path: name,
                start,
                end: joined.len(),
            });
        }
        parts.0.insert(path.to_owned(), files);
        texts.insert(path.to_owned(), joined);
    }
    (parts, texts)
}

/// The file a checked path names. A layer file of the compiler's prelude
/// is named by its absolute path, which joining leaves as it is.
pub fn file_of(root: &Path, path: &str) -> PathBuf {
    root.join(path)
}

/// The text a project-relative path has for the check: the editor's, if
/// the file is open, else the file's.
pub struct Texts<'a> {
    pub root: &'a Path,
    pub open: &'a BTreeMap<String, String>,
    /// The layer files of the compiler's own prelude, when it is what is
    /// checked.
    pub parts: &'a Parts,
    pub read: BTreeMap<String, Option<String>>,
}

impl Texts<'_> {
    pub(crate) fn text(&mut self, path: &str) -> Option<String> {
        if let Some(text) = self.open.get(path) {
            return Some(text.clone());
        }
        // The prelude is in the compiler, at a virtual path.
        if let Some(text) = crate::project::prelude_text(path) {
            return Some(text.to_owned());
        }
        let root = self.root;
        self.read
            .entry(path.to_owned())
            .or_insert_with(|| std::fs::read_to_string(root.join(path)).ok())
            .clone()
    }

    pub(crate) fn range(
        &mut self,
        range: &SourceRange,
        encoding: Encoding,
    ) -> Option<(Uri, Range)> {
        let (path, range) = self.located(range, encoding)?;
        let uri = Uri::from_str(&file_uri(&file_of(self.root, &path))).ok()?;
        Some((uri, range))
    }

    /// The file `range` is in, by the path the open files know it by, and
    /// the range there: for the compiler's own prelude, the layer file
    /// that holds the range's start.
    pub(crate) fn located(
        &mut self,
        range: &SourceRange,
        encoding: Encoding,
    ) -> Option<(String, Range)> {
        // No path for a command-line diagnostic; a virtual one (`<core>/…`)
        // for the prelude, which has no file to open unless the prelude
        // itself is what is checked.
        let hidden = range.path.starts_with('<') && !self.open.contains_key(&range.path);
        if range.path.is_empty() || hidden {
            return None;
        }
        let text = self.text(&range.path)?;
        let (start, end) = (range.start_byte as usize, range.end_byte as usize);
        let Some(part) = self.parts.at(&range.path, start) else {
            let found = Range::new(
                position_of(&text, start, encoding),
                position_of(&text, end, encoding),
            );
            return Some((range.path.clone(), found));
        };
        let text = text.get(part.start..part.end)?;
        let within = |offset: usize| offset.clamp(part.start, part.end) - part.start;
        let found = Range::new(
            position_of(text, within(start), encoding),
            position_of(text, within(end), encoding),
        );
        Some((part.path.clone(), found))
    }
}

/// The scheme of a link to a code's `code.explain` text, which the editor
/// client opens as a read-only document (05 §14.01.06).
const EXPLAIN_SCHEME: &str = "struck-explain";

/// The link a diagnostic's code opens: `struck-explain:T0002.md`.
fn explanation(code: &str) -> Option<Uri> {
    Uri::from_str(&format!("{EXPLAIN_SCHEME}:{code}.md")).ok()
}

/// `diagnostic` as an LSP diagnostic, with the project-relative path it
/// belongs to; `None` for a diagnostic with no place in a file (one about
/// the command line).
pub fn convert(
    diagnostic: &Diagnostic,
    texts: &mut Texts<'_>,
    encoding: Encoding,
) -> Option<(String, lsp_types::Diagnostic)> {
    let (path, range) = texts.located(&diagnostic.primary, encoding)?;
    let related = diagnostic
        .related
        .iter()
        .filter_map(|related| {
            let (uri, range) = texts.range(&related.range, encoding)?;
            Some(DiagnosticRelatedInformation {
                location: Location::new(uri, range),
                message: related.message.clone(),
            })
        })
        .collect::<Vec<_>>();
    let converted = lsp_types::Diagnostic {
        range,
        severity: Some(match diagnostic.severity {
            Severity::Error => DiagnosticSeverity::ERROR,
            Severity::Warning => DiagnosticSeverity::WARNING,
            Severity::Note => DiagnosticSeverity::INFORMATION,
        }),
        code: Some(NumberOrString::String(diagnostic.code.clone())),
        code_description: explanation(&diagnostic.code).map(|href| CodeDescription { href }),
        source: Some("struck".to_owned()),
        message: format!("{} ({})", diagnostic.message, diagnostic.rule),
        related_information: (!related.is_empty()).then_some(related),
        ..lsp_types::Diagnostic::default()
    };
    Some((path, converted))
}
