use crate::source::{DuplicateSourcePath, SourceFile, SourceMap};
use std::fmt;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Project {
    pub root: PathBuf,
    pub modules: Vec<ModuleSource>,
    /// `struck.json` at the root, as written; the resolver validates it.
    pub manifest: Option<SourceFile>,
    /// Text to load in place of the binary's prelude.
    pub prelude: PreludeOverride,
    /// The packages the manifest names (05 §14.01.09).
    pub packages: packages::Packages,
}

/// The kind of source module loaded from disk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModuleKind {
    Code,   // `.sr` — code modules
    Schema, // `.srd` — type schema files
}

impl Project {
    pub fn source_map(&self) -> Result<SourceMap, DuplicateSourcePath> {
        SourceMap::from_sources(self.modules.iter().map(|module| module.source.clone()))
    }
}

#[derive(Clone, Debug)]
pub struct ModuleSource {
    pub source_path: String,
    pub module_path: Vec<String>,
    pub source: SourceFile,
    pub kind: ModuleKind,
}

/// The first segment of a test file's module path: `tests/geo/point.tests.sr`
/// is the module `test:geo:point`. `test` is a keyword, so no `src/` module
/// and no import can name it (05 §13.08).
pub const TEST_MODULE: &str = "test";

/// The module a test module mirrors, by path: `geo:point` for
/// `test:geo:point`. `None` for a module that is not a test module.
pub fn mirrored_module(module_path: &[String]) -> Option<&[String]> {
    (module_path.first().map(String::as_str) == Some(TEST_MODULE)).then(|| &module_path[1..])
}

/// The largest source file the compiler reads, in bytes.
pub const MAX_SOURCE_BYTES: usize = 2_000_000;

impl ModuleSource {
    /// Builds a module from a project-relative path and its text.
    ///
    /// `src/<p>.sr` is the code module `<p>` and `types/<p>.srd` is the schema
    /// module `<p>`, so a schema and its mirrored code module share a module
    /// path. Any other location is an invalid source path. The text is not
    /// parsed here: syntax errors are reported as diagnostics later.
    pub fn new(source_path: &str, text: String) -> Result<Self, ProjectError> {
        let source_path = normalize_source_path(source_path)?;
        let (kind, relative) = if let Some(rest) = source_path
            .strip_prefix("src/")
            .filter(|rest| rest.ends_with(".sr"))
        {
            (ModuleKind::Code, rest)
        } else if let Some(rest) = source_path
            .strip_prefix("types/")
            .filter(|rest| rest.ends_with(".srd"))
        {
            (ModuleKind::Schema, rest)
        } else if let Some(rest) = source_path
            .strip_prefix("tests/")
            .filter(|rest| rest.ends_with(".tests.sr"))
        {
            (ModuleKind::Code, rest)
        } else {
            return Err(ProjectError::InvalidSourcePath {
                path: source_path,
                reason: "code modules are `src/**/*.sr`, schemas are `types/**/*.srd` and tests are `tests/**/*.tests.sr`",
            });
        };
        let mut module_path = module_path_for_source(relative)?;
        if source_path.starts_with("tests/") {
            module_path.insert(0, TEST_MODULE.to_owned());
        }
        if text.len() > MAX_SOURCE_BYTES {
            return Err(ProjectError::SourceTooLarge(source_path));
        }
        let source = SourceFile::new(source_path.clone(), text)
            .map_err(|_| ProjectError::SourceTooLarge(source_path.clone()))?;
        Ok(Self {
            source_path,
            module_path,
            source,
            kind,
        })
    }
}

#[derive(Debug)]
pub enum ProjectError {
    Io {
        operation: &'static str,
        path: PathBuf,
        message: String,
    },
    NotDirectory(PathBuf),
    InvalidSourcePath {
        path: String,
        reason: &'static str,
    },
    SourceTooLarge(String),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                operation,
                path,
                message,
            } => write!(
                formatter,
                "failed to {operation} `{}`: {message}",
                path.display()
            ),
            Self::NotDirectory(path) => {
                write!(
                    formatter,
                    "project root `{}` is not a directory",
                    path.display()
                )
            }
            Self::InvalidSourcePath { path, reason } => {
                write!(formatter, "invalid source path `{path}`: {reason}")
            }
            Self::SourceTooLarge(path) => {
                write!(formatter, "source file `{path}` exceeds the supported size")
            }
        }
    }
}

impl std::error::Error for ProjectError {}

impl ProjectError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "io.failure",
            Self::NotDirectory(_) => "project.not_directory",
            Self::InvalidSourcePath { .. } => "project.invalid_source_path",
            Self::SourceTooLarge(_) => "project.source_too_large",
        }
    }
}

pub(crate) mod known;
pub mod manifest;
pub mod packages;
mod path;
mod prelude;
mod scan;

#[cfg(test)]
pub(crate) use known::prelude_methods;
pub use known::{
    acts_on_whole_union_table, chain_role, index_check, is_placeholder_body, known,
    known_qualified, primitive, reads_asset, BufferOp, CellOp, Chain, ClockOp, ConsoleOp, FileOp,
    HandlesOp, IndexCheck, Known, MathOp, MemOp, NetOp, PointerOp, Primitive, ProcessOp, SharedOp,
    TableOp, ThreadOp, ThreadSite, KNOWN, PRIMITIVES,
};
pub use known::{
    layer_message, layer_of, member_layer, read_through, LAYERS, PRIVATE_TYPES, READ_THROUGH,
};
pub use path::module_path_for_source;
pub use path::normalize_source_path;
#[cfg(test)]
pub(crate) use prelude::set_test_prelude;
pub use prelude::{
    layered_prelude, loaded_layers, prelude_modules, prelude_text, PreludeOverride, LAYER_COUNT,
    LAYER_NEEDS, PRELUDE_CODE_PATH, PRELUDE_LAYERS, PRELUDE_MODULE, PRELUDE_NAMES, PRELUDE_PATH,
};
pub use scan::{load_project, load_project_with_cache, read_packages};

#[cfg(test)]
mod tests;
