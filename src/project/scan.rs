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
    load_project_with_cache(root, &super::packages::default_cache())
}

/// [`load_project`], with the packages of its graph read from `cache`.
pub fn load_project_with_cache(
    root: impl AsRef<Path>,
    cache: &Path,
) -> Result<Project, ProjectError> {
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

    let mut project = Project {
        root,
        modules,
        manifest,
        prelude: super::PreludeOverride::default(),
        packages: super::packages::Packages::default(),
    };
    project.packages = read_packages(&project, cache);
    Ok(project)
}

/// The packages a project's manifest names, read from folders and from
/// `cache` as its lock file records them (05 §14.01.09). A project whose
/// manifest doesn't parse has none: the manifest's errors are reported.
pub fn read_packages(project: &Project, cache: &Path) -> super::packages::Packages {
    let Some(file) = &project.manifest else {
        return super::packages::Packages::default();
    };
    let Ok(manifest) = super::manifest::parse_manifest(file.text()) else {
        return super::packages::Packages::default();
    };
    if manifest.dependencies.is_empty() && manifest.dev_dependencies.is_empty() {
        return super::packages::Packages::default();
    }
    let lock = std::fs::read_to_string(project.root.join(super::packages::LOCK_FILE)).ok();
    super::packages::read_graph(
        &project.root,
        &manifest,
        lock.as_deref(),
        &super::packages::top_level_modules(&project.modules),
        cache,
    )
}
