use std::path::{Path, PathBuf};

use super::{ModuleSource, Project, ProjectError, MAX_SOURCE_BYTES};
use crate::project::path::collect_source_paths;
use crate::source::SourceFile;

/// Discovers and reads every `src/**/*.sr`, `types/**/*.srd` and
/// `tests/**/*.tests.sr` file.
///
/// Loading only fails when the files can't be found or read. Problems in
/// their content, including syntax errors, duplicate types and missing mirror
/// modules, are diagnostics reported by the resolver.
pub fn load_project(root: impl AsRef<Path>) -> Result<Project, ProjectError> {
    let requested_root = root.as_ref();
    let root = requested_root
        .canonicalize()
        .map_err(|error| ProjectError::Io {
            operation: "resolve project root",
            path: requested_root.to_path_buf(),
            message: error.to_string(),
        })?;
    if !root.is_dir() {
        return Err(ProjectError::NotDirectory(root));
    }

    let mut paths: Vec<PathBuf> = Vec::new();
    let types_dir = root.join("types");
    if types_dir.is_dir() {
        collect_source_paths(&types_dir, &["srd"], &mut paths)?;
    }
    let src_dir = root.join("src");
    if src_dir.is_dir() {
        collect_source_paths(&src_dir, &["sr"], &mut paths)?;
    }
    let tests_dir = root.join("tests");
    if tests_dir.is_dir() {
        let mut tests = Vec::new();
        collect_source_paths(&tests_dir, &["sr"], &mut tests)?;
        paths.extend(
            tests
                .into_iter()
                .filter(|path| path.to_string_lossy().ends_with(".tests.sr")),
        );
    }

    let mut modules = Vec::with_capacity(paths.len());
    paths.sort();
    for path in &paths {
        let source_path = path
            .strip_prefix(&root)
            .expect("walked source path is beneath the root directory")
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let too_large = path
            .metadata()
            .is_ok_and(|metadata| metadata.len() > MAX_SOURCE_BYTES as u64);
        if too_large {
            return Err(ProjectError::SourceTooLarge(source_path));
        }
        let text = std::fs::read_to_string(path).map_err(|error| ProjectError::Io {
            operation: "read source file",
            path: path.clone(),
            message: error.to_string(),
        })?;
        modules.push(ModuleSource::new(&source_path, text)?);
    }

    let manifest_path = root.join(super::manifest::MANIFEST_FILE);
    let manifest = if manifest_path.is_file() {
        let too_large = manifest_path
            .metadata()
            .is_ok_and(|metadata| metadata.len() > MAX_SOURCE_BYTES as u64);
        if too_large {
            return Err(ProjectError::SourceTooLarge(
                super::manifest::MANIFEST_FILE.to_owned(),
            ));
        }
        let text = std::fs::read_to_string(&manifest_path).map_err(|error| ProjectError::Io {
            operation: "read the manifest",
            path: manifest_path.clone(),
            message: error.to_string(),
        })?;
        Some(
            SourceFile::new(super::manifest::MANIFEST_FILE, text).map_err(|_| {
                ProjectError::SourceTooLarge(super::manifest::MANIFEST_FILE.to_owned())
            })?,
        )
    } else {
        None
    };

    Ok(Project {
        root,
        modules,
        manifest,
        prelude: super::PreludeOverride::default(),
    })
}
