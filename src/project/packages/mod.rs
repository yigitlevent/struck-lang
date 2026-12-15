//! The packages a project depends on (05 §14.01.09): the graph its
//! manifest's requirements name, read from folders on disk and from the
//! per-user cache as the lock file records them. Reading the graph never
//! uses the network (05 §14.01.10 "The cache and the network").
//!
//! A package's modules join the project under its name: `src/bodies.sr`
//! of `physics2d` is the module `physics2d:bodies`, at the source path
//! `physics2d:src/bodies.sr`.

pub mod commands;
pub mod git;
pub mod hash;
pub mod lock;
pub mod version;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::manifest::{
    parse_manifest, release_line, Dependency, Manifest, Pin, ProjectKind, Source, MANIFEST_FILE,
};
use super::{ModuleKind, ModuleSource};
use crate::diagnostic::Diagnostic;
use crate::source::{SourceFile, SourceRange};
pub use lock::{Lock, LockedPackage, LOCK_FILE};
use version::Version;

/// The packages of a project's graph and what reading it found.
#[derive(Clone, Debug, Default)]
pub struct Packages {
    /// In dependency order: a package after the packages it depends on.
    pub packages: Vec<Package>,
    /// The problems found, each at the requirement that leads to it.
    pub diagnostics: Vec<Diagnostic>,
    /// The project's `dependencies`, which its `src/` and `tests/` see.
    pub direct: Vec<String>,
    /// The project's `dev_dependencies`, which only its `tests/` see.
    pub direct_dev: Vec<String>,
    /// The lock the graph should have; the lock file's, when it matches.
    pub lock: Lock,
}

/// One package of the graph.
#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    /// The folder its files are read from.
    pub folder: PathBuf,
    pub manifest: Manifest,
    /// The names of its own dependencies, which it sees.
    pub dependencies: Vec<String>,
    /// Its `types/` and `src/` modules, under its name.
    pub modules: Vec<ModuleSource>,
}

impl Packages {
    /// Every dependency's module.
    pub fn modules(&self) -> impl Iterator<Item = &ModuleSource> {
        self.packages.iter().flat_map(|package| &package.modules)
    }

    /// The package a module of the build belongs to, by its module path;
    /// `None` for the project's own modules and the prelude.
    pub fn package_of(&self, module_path: &[String]) -> Option<&Package> {
        let first = module_path.first()?;
        self.packages.iter().find(|package| package.name == *first)
    }

    /// The packages a module may name: its package's dependencies, or for
    /// the project's modules its `dependencies`, and in `tests/` its
    /// `dev_dependencies` too.
    pub fn visible_from(&self, module_path: &[String]) -> Vec<&str> {
        if let Some(package) = self.package_of(module_path) {
            return package.dependencies.iter().map(String::as_str).collect();
        }
        let test = crate::project::mirrored_module(module_path).is_some();
        self.direct
            .iter()
            .chain(self.direct_dev.iter().filter(|_| test))
            .map(String::as_str)
            .collect()
    }

    /// Whether the build has a package of this name.
    pub fn has(&self, name: &str) -> bool {
        self.packages.iter().any(|package| package.name == name)
    }
}

/// The folder of the per-user package cache (05 §14.01.10): the
/// `STRUCK_PACKAGE_CACHE` environment variable when it is set, else the
/// `packages` folder of [`user_cache`].
pub fn default_cache() -> PathBuf {
    match std::env::var_os("STRUCK_PACKAGE_CACHE").filter(|value| !value.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => user_cache().join("packages"),
    }
}

/// The per-user cache folder of the compiler: `$XDG_CACHE_HOME/struck` or
/// `~/.cache/struck` on Linux, `~/Library/Caches/struck` on macOS and
/// `%LOCALAPPDATA%\struck` on Windows.
pub fn user_cache() -> PathBuf {
    let variable = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        if let Some(folder) = variable("LOCALAPPDATA") {
            return PathBuf::from(folder).join("struck");
        }
    }
    let home = variable("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        return home.join("Library/Caches/struck");
    }
    variable("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"))
        .join("struck")
}

/// The cache folder of one package at one commit: keyed by repository,
/// folder and commit.
pub fn cache_folder(cache: &Path, url: &str, folder: Option<&str>, commit: &str) -> PathBuf {
    let readable: String = url
        .trim_end_matches(".git")
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repository")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let digest = hash::sha256(url.as_bytes());
    let key: String = digest[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut path = cache.join(format!("{readable}-{key}"));
    if let Some(folder) = folder {
        path = path.join(folder);
    }
    path.join(commit)
}

/// The name of the version this compiler is of, as a manifest's `struck`
/// field states it.
pub fn compiler_line() -> String {
    release_line(crate::VERSION)
}

/// Names no package may take: the prelude's module, the builtin types'
/// and the test modules' first segment.
const RESERVED_NAMES: [&str; 3] = [crate::project::PRELUDE_MODULE, "builtin", "test"];

/// Whether `path` is a file of a dependency, `physics2d:src/bodies.sr`:
/// a project's own paths and the prelude's have no package before a `:`.
pub fn is_package_path(path: &str) -> bool {
    path.split_once(':')
        .is_some_and(|(package, _)| !package.is_empty() && !package.contains(['/', '\\', '<']))
}

/// Reads the graph the manifest names, from folders and the cache. The
/// project's own top-level module names are given so that a package
/// named like one is refused (M0015).
pub fn read_graph(
    root: &Path,
    manifest: &Manifest,
    lock_text: Option<&str>,
    project_modules: &BTreeSet<String>,
    cache: &Path,
) -> Packages {
    let lock = match lock_text {
        None => None,
        Some(text) => Lock::parse(text),
    };
    let mut reader = Reader {
        root: root.to_path_buf(),
        stl: manifest.stl.clone(),
        lock: lock.clone().unwrap_or_default(),
        cache: cache.to_path_buf(),
        project_modules: project_modules.clone(),
        loaded: BTreeMap::new(),
        order: Vec::new(),
        stack: Vec::new(),
        diagnostics: Vec::new(),
        locked: Vec::new(),
    };
    let direct: Vec<&Dependency> = manifest.dependencies.iter().collect();
    let dev: Vec<&Dependency> = manifest.dev_dependencies.iter().collect();
    let mut seen = BTreeSet::new();
    for dependency in direct.iter().chain(&dev) {
        if !seen.insert(dependency.name.clone()) {
            reader.error(
                "M0013",
                format!(
                    "`{}` is in `dependencies` and in `dev_dependencies`; keep one",
                    dependency.name
                ),
                dependency.key_range.clone(),
            );
            continue;
        }
        if project_modules.contains(&dependency.name) {
            reader.error(
                "M0015",
                format!(
                    "the dependency `{0}` is named like the project's module `{0}`, so `{0}:…` would have two meanings; rename the module",
                    dependency.name
                ),
                dependency.key_range.clone(),
            );
            continue;
        }
        reader.visit(dependency, root, &dependency.range);
    }
    let mut packages = Packages {
        packages: Vec::new(),
        diagnostics: Vec::new(),
        direct: manifest
            .dependencies
            .iter()
            .map(|d| d.name.clone())
            .collect(),
        direct_dev: manifest
            .dev_dependencies
            .iter()
            .map(|d| d.name.clone())
            .collect(),
        lock: Lock::default(),
    };
    let mut expected = Lock {
        packages: std::mem::take(&mut reader.locked),
    };
    expected.normalize();
    let errors = !reader.diagnostics.is_empty();
    // The lock is compared only when the graph has no error: that error is
    // the problem to report, and `install` refuses until it is fixed.
    let matches = match &lock {
        Some(lock) => *lock == expected,
        None => expected.packages.is_empty(),
    };
    if !errors && !matches {
        let range = manifest
            .dependencies
            .first()
            .or(manifest.dev_dependencies.first())
            .map_or_else(
                || SourceRange {
                    path: MANIFEST_FILE.to_owned(),
                    start_byte: 0,
                    end_byte: 1,
                },
                |dependency| dependency.key_range.clone(),
            );
        let problem = if lock_text.is_none() {
            format!("the project has no `{LOCK_FILE}`")
        } else if lock.is_none() {
            format!("`{LOCK_FILE}` isn't a lock file")
        } else {
            format!("`{LOCK_FILE}` doesn't match the manifest's requirements")
        };
        reader.error(
            "M0016",
            format!("{problem}; run `struck package install` to write it"),
            range,
        );
    }
    packages.lock = expected;
    packages.diagnostics = reader.diagnostics;
    packages.packages = reader
        .order
        .iter()
        .filter_map(|name| reader.loaded.remove(name))
        .filter_map(|loaded| loaded.package)
        .collect();
    packages
}

struct Loaded {
    /// The source's identity: a folder, or a repository and folder.
    identity: String,
    package: Option<Package>,
}

struct Reader {
    root: PathBuf,
    stl: Vec<super::manifest::StlLayer>,
    lock: Lock,
    cache: PathBuf,
    project_modules: BTreeSet<String>,
    loaded: BTreeMap<String, Loaded>,
    order: Vec<String>,
    stack: Vec<String>,
    diagnostics: Vec<Diagnostic>,
    locked: Vec<LockedPackage>,
}

impl Reader {
    fn error(&mut self, code: &str, message: String, range: SourceRange) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    /// Reads one requirement's package and, first, its own dependencies.
    /// `base` is the folder of the package that states it; `via` the range
    /// of the project's requirement that leads to it.
    fn visit(&mut self, dependency: &Dependency, base: &Path, via: &SourceRange) {
        let name = &dependency.name;
        if self.stack.contains(name) {
            let mut cycle = self.stack.clone();
            cycle.push(name.clone());
            self.error(
                "M0021",
                format!(
                    "the packages depend on each other in a circle: {}",
                    cycle.join(" -> ")
                ),
                via.clone(),
            );
            return;
        }
        let Some((folder, identity, mut locked)) = self.locate(dependency, base, via) else {
            return;
        };
        if let Some(loaded) = self.loaded.get(name) {
            if loaded.identity != identity {
                let message = format!(
                    "two packages named `{name}` come from different sources, `{}` and `{identity}`; a build has one package of each name",
                    loaded.identity
                );
                self.error("M0013", message, via.clone());
            }
            return;
        }
        if RESERVED_NAMES.contains(&name.as_str())
            || (!self.stack.is_empty() && self.project_modules.contains(name))
        {
            self.error(
                "M0015",
                format!("a package of the graph is named `{name}`, like a module of the project or the toolchain; a package's name is its namespace, so it can't be one of these"),
                via.clone(),
            );
            return;
        }
        let manifest_path = folder.join(MANIFEST_FILE);
        let Ok(text) = std::fs::read_to_string(&manifest_path) else {
            self.error(
                "M0011",
                format!(
                    "`{name}` names `{}`, which holds no `{MANIFEST_FILE}`, so it is no package",
                    folder.display()
                ),
                via.clone(),
            );
            return;
        };
        let manifest = match parse_manifest(&text) {
            Ok(manifest) => manifest,
            Err(diagnostics) => {
                for mut diagnostic in diagnostics {
                    diagnostic.primary.path = format!("{name}:{MANIFEST_FILE}");
                    self.diagnostics.push(diagnostic);
                }
                return;
            }
        };
        if manifest.name != *name {
            self.error(
                "M0013",
                format!(
                    "the requirement is named `{name}`, but its package's `{MANIFEST_FILE}` names it `{}`; the key is the package's name",
                    manifest.name
                ),
                if self.stack.is_empty() {
                    dependency.key_range.clone()
                } else {
                    via.clone()
                },
            );
            return;
        }
        if manifest.kind != ProjectKind::Library {
            self.error(
                "M0012",
                format!("`{name}` is a `binary`, not a package: a package's `{MANIFEST_FILE}` has `\"kind\": \"library\"`"),
                via.clone(),
            );
            return;
        }
        if let Some((line, _)) = &manifest.struck {
            let compiler = compiler_line();
            if *line != compiler {
                self.error(
                    "M0009",
                    format!("`{name}` is written for the compiler release line {line}, and this compiler ({}) is of the line {compiler}", crate::VERSION),
                    via.clone(),
                );
            }
        }
        for layer in &manifest.stl {
            if !self.stl.contains(layer) {
                let message = format!(
                    "`{name}` needs the standard-library layer `{}`, which the project's `stl` leaves out; add it",
                    layer.name()
                );
                self.error("M0018", message, via.clone());
            }
        }
        self.loaded.insert(
            name.clone(),
            Loaded {
                identity,
                package: None,
            },
        );
        self.stack.push(name.clone());
        for inner in &manifest.dependencies {
            self.visit(inner, &folder, via);
        }
        self.stack.pop();
        locked.dependencies = manifest
            .dependencies
            .iter()
            .map(|inner| inner.name.clone())
            .collect();
        self.locked.push(locked);
        let modules = match package_modules(name, &folder) {
            Ok(modules) => modules,
            Err(message) => {
                self.error(
                    "M0011",
                    format!("`{name}` can't be read: {message}"),
                    via.clone(),
                );
                Vec::new()
            }
        };
        let package = Package {
            name: name.clone(),
            folder,
            dependencies: manifest
                .dependencies
                .iter()
                .map(|inner| inner.name.clone())
                .collect(),
            manifest,
            modules,
        };
        if let Some(loaded) = self.loaded.get_mut(name) {
            loaded.package = Some(package);
        }
        self.order.push(name.clone());
    }

    /// The folder of a requirement's package, its identity and its lock
    /// entry; `None` after reporting why there is none.
    fn locate(
        &mut self,
        dependency: &Dependency,
        base: &Path,
        via: &SourceRange,
    ) -> Option<(PathBuf, String, LockedPackage)> {
        let name = &dependency.name;
        match &dependency.source {
            Source::Path(path) => {
                let mut folder = base.join(path);
                if folder.file_name().is_some_and(|file| file == MANIFEST_FILE) {
                    folder.pop();
                }
                let Ok(folder) = folder.canonicalize().map(|folder| strip_verbatim(&folder)) else {
                    self.error(
                        "M0011",
                        format!("`{name}` names the folder `{path}`, which doesn't exist"),
                        via.clone(),
                    );
                    return None;
                };
                let identity = folder.display().to_string();
                let locked = LockedPackage {
                    name: name.clone(),
                    path: Some(relative_path(&folder, &self.root)),
                    ..LockedPackage::default()
                };
                Some((folder, identity, locked))
            }
            Source::Git { url, folder, pin } => {
                let identity = match folder {
                    Some(folder) => format!("{url} ({folder})"),
                    None => url.clone(),
                };
                let stale = |reader: &mut Self, why: String| {
                    reader.error(
                        "M0016",
                        format!("{why}; run `struck package install` to update `{LOCK_FILE}`"),
                        via.clone(),
                    );
                    None
                };
                let Some(entry) = self.lock.package(name).cloned() else {
                    return stale(self, format!("`{LOCK_FILE}` has no package `{name}`"));
                };
                if entry.url.as_deref() != Some(url.as_str()) || entry.folder != *folder {
                    return stale(
                        self,
                        format!("`{LOCK_FILE}` records `{name}` from another source"),
                    );
                }
                let Some(commit) = entry.commit.clone() else {
                    return stale(self, format!("`{LOCK_FILE}` records no commit of `{name}`"));
                };
                let meets = match pin {
                    Pin::Commit(wanted) => *wanted == commit,
                    Pin::Version(minimum) => {
                        let locked = entry.version.as_deref().and_then(Version::parse);
                        match (locked, Version::parse(minimum)) {
                            (Some(locked), Some(minimum)) => locked.satisfies(minimum),
                            _ => false,
                        }
                    }
                };
                if !meets {
                    return stale(
                        self,
                        format!(
                            "`{LOCK_FILE}` records `{name}` at {}, which the requirement doesn't accept",
                            entry.version_text()
                        ),
                    );
                }
                let cached = cache_folder(&self.cache, url, folder.as_deref(), &commit);
                if !cached.join(MANIFEST_FILE).is_file() {
                    self.error(
                        "M0017",
                        format!(
                            "`{name}` {} isn't in the package cache; run `struck package install`",
                            entry.version_text()
                        ),
                        via.clone(),
                    );
                    return None;
                }
                if entry.hash.is_some() && hash::folder_hash(&cached) != entry.hash {
                    self.error(
                        "M0017",
                        format!("the cached files of `{name}` {} don't match the lock's content hash; run `struck package install`", entry.version_text()),
                        via.clone(),
                    );
                    return None;
                }
                let locked = LockedPackage {
                    dependencies: Vec::new(),
                    ..entry
                };
                Some((cached, identity, locked))
            }
        }
    }
}

/// A package's `types/` and `src/` modules, under its name.
pub fn package_modules(name: &str, folder: &Path) -> Result<Vec<ModuleSource>, String> {
    let mut paths = Vec::new();
    for (sub, extension) in [("types", "srd"), ("src", "sr")] {
        let dir = folder.join(sub);
        if dir.is_dir() {
            super::path::collect_source_paths(&dir, &[extension], &mut paths)
                .map_err(|error| error.to_string())?;
        }
    }
    paths.sort();
    let mut modules = Vec::new();
    for path in paths {
        let relative = path
            .strip_prefix(folder)
            .expect("below the package's folder")
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
        let module = ModuleSource::new(&relative, text).map_err(|error| error.to_string())?;
        let source_path = format!("{name}:{relative}");
        let source = SourceFile::new(source_path.clone(), module.source.text().to_owned())
            .map_err(|_| format!("`{relative}` is too large"))?;
        let mut module_path = vec![name.to_owned()];
        module_path.extend(module.module_path);
        modules.push(ModuleSource {
            source_path,
            module_path,
            source,
            kind: module.kind,
        });
    }
    debug_assert!(modules
        .iter()
        .all(|module| matches!(module.kind, ModuleKind::Code | ModuleKind::Schema)));
    Ok(modules)
}

/// The top-level module names of a project's own `src/` and `types/`.
pub fn top_level_modules(modules: &[ModuleSource]) -> BTreeSet<String> {
    modules
        .iter()
        .filter(|module| crate::project::mirrored_module(&module.module_path).is_none())
        .filter_map(|module| module.module_path.first().cloned())
        .collect()
}

/// `target` relative to `base`, with `/`: `../shapes`.
pub fn relative_path(target: &Path, base: &Path) -> String {
    let base = base
        .canonicalize()
        .map(|base| strip_verbatim(&base))
        .unwrap_or_else(|_| base.to_path_buf());
    let target_parts: Vec<_> = target.components().collect();
    let base_parts: Vec<_> = base.components().collect();
    let common = target_parts
        .iter()
        .zip(&base_parts)
        .take_while(|(left, right)| left == right)
        .count();
    let mut parts: Vec<String> = Vec::new();
    for _ in common..base_parts.len() {
        parts.push("..".to_owned());
    }
    for part in &target_parts[common..] {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// A canonical Windows path without its `\\?\` prefix.
fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests;
