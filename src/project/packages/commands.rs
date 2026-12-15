//! `struck package add`, `remove`, `update` and `install` (05 §14.01.10):
//! the only code that uses the network. Each command changes the manifest
//! and the lock together, or neither.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::git::{self, Repository};
use super::version::Version;
use super::{
    cache_folder, compiler_line, hash, relative_path, top_level_modules, Lock, LockedPackage,
    LOCK_FILE,
};
use crate::project::manifest::{
    is_commit, is_release, is_repository_url, parse_manifest, Dependency, Manifest, Pin,
    ProjectKind, Source, MANIFEST_FILE,
};

/// Why a command changed nothing: a code of the catalog when one applies,
/// and the message.
#[derive(Debug, Eq, PartialEq)]
pub struct CommandError {
    pub code: Option<&'static str>,
    pub message: String,
}

impl CommandError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            message: message.into(),
        }
    }

    fn plain(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            Some(code) => write!(formatter, "error[{code}]: {}", self.message),
            None => write!(formatter, "error: {}", self.message),
        }
    }
}

/// One line of a command's report: a package and its old and new version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

impl std::fmt::Display for Change {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (&self.old, &self.new) {
            (None, Some(new)) => write!(formatter, "added {} {new}", self.name),
            (Some(old), None) => write!(formatter, "removed {} {old}", self.name),
            (Some(old), Some(new)) => write!(formatter, "updated {} {old} -> {new}", self.name),
            (None, None) => write!(formatter, "{}", self.name),
        }
    }
}

/// `update`'s modes (05 §14.01.10 "`update`").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// The newest patch.
    Safe,
    /// The newest minor of the same major.
    Minor,
    /// The newest version.
    Breaking,
}

/// What `add` takes.
#[derive(Clone, Debug, Default)]
pub struct AddRequest {
    /// A URL or a path.
    pub target: String,
    pub version: Option<String>,
    pub commit: Option<String>,
    pub dev: bool,
}

/// A project's manifest and lock as files, read and written together.
struct Files {
    root: PathBuf,
    text: String,
    json: serde_json::Value,
    manifest: Manifest,
    lock: Lock,
}

impl Files {
    fn read(root: &Path) -> Result<Self, CommandError> {
        let path = root.join(MANIFEST_FILE);
        let text = std::fs::read_to_string(&path).map_err(|error| {
            CommandError::plain(format!("couldn't read `{}`: {error}", path.display()))
        })?;
        let manifest = parse_manifest(&text).map_err(|diagnostics| {
            let first = diagnostics
                .first()
                .expect("a rejected manifest has a diagnostic");
            CommandError {
                code: catalog_code(&first.code),
                message: format!("`{MANIFEST_FILE}` has errors: {}", first.message),
            }
        })?;
        let json = serde_json::from_str(&text).expect("a valid manifest is JSON");
        let lock = std::fs::read_to_string(root.join(LOCK_FILE))
            .ok()
            .and_then(|text| Lock::parse(&text))
            .unwrap_or_default();
        Ok(Self {
            root: root.to_path_buf(),
            text,
            json,
            manifest,
            lock,
        })
    }

    /// The manifest's object for `dependencies` or `dev_dependencies`.
    fn table(&mut self, dev: bool) -> &mut serde_json::Map<String, serde_json::Value> {
        let field = if dev {
            "dev_dependencies"
        } else {
            "dependencies"
        };
        let object = self.json.as_object_mut().expect("a manifest is an object");
        object
            .entry(field)
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
            .as_object_mut()
            .expect("a checked table is an object")
    }

    /// Writes the `struck` field when the manifest lacks it, after
    /// `version` (05 §14.01.10 "`add`").
    fn add_compiler_line(&mut self) {
        let object = self.json.as_object_mut().expect("a manifest is an object");
        if object.contains_key("struck") {
            return;
        }
        let mut ordered = serde_json::Map::new();
        for (key, value) in std::mem::take(object) {
            let after_version = key == "version";
            ordered.insert(key, value);
            if after_version {
                ordered.insert(
                    "struck".to_owned(),
                    serde_json::Value::String(compiler_line()),
                );
            }
        }
        if !ordered.contains_key("struck") {
            ordered.insert(
                "struck".to_owned(),
                serde_json::Value::String(compiler_line()),
            );
        }
        *object = ordered;
    }

    /// The manifest as the JSON now states it.
    fn reparse(&mut self) -> Result<(), CommandError> {
        let text = manifest_text(&self.json);
        self.manifest = parse_manifest(&text).map_err(|diagnostics| CommandError {
            code: catalog_code(&diagnostics[0].code),
            message: diagnostics[0].message.clone(),
        })?;
        self.text = text;
        Ok(())
    }

    /// Writes the manifest and the lock.
    fn write(&self, lock: &Lock) -> Result<(), CommandError> {
        let write = |name: &str, text: &str| {
            std::fs::write(self.root.join(name), text)
                .map_err(|error| CommandError::plain(format!("couldn't write `{name}`: {error}")))
        };
        write(MANIFEST_FILE, &self.text)?;
        write(LOCK_FILE, &lock.to_text())
    }
}

fn catalog_code(code: &str) -> Option<&'static str> {
    crate::diagnostic::diagnostic_code_catalog()
        .into_iter()
        .find(|entry| entry.code == code)
        .map(|entry| entry.code)
}

/// The manifest's text: two-space indentation and a final newline, the
/// fields in their order.
fn manifest_text(json: &serde_json::Value) -> String {
    let mut text = serde_json::to_string_pretty(json).expect("JSON serializes");
    text.push('\n');
    text
}

/// The requirement's JSON.
fn requirement_json(source: &Source) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    let mut put = |key: &str, value: &str| {
        object.insert(key.to_owned(), serde_json::Value::String(value.to_owned()));
    };
    match source {
        Source::Path(path) => put("path", path),
        Source::Git { url, folder, pin } => {
            put("url", url);
            if let Some(folder) = folder {
                put("folder", folder);
            }
            match pin {
                Pin::Version(version) => put("version", version),
                Pin::Commit(commit) => put("commit", commit),
            }
        }
    }
    serde_json::Value::Object(object)
}

/// The lines that tell two locks apart, one per package.
fn changes(old: &Lock, new: &Lock) -> Vec<Change> {
    let names: BTreeSet<&str> = old
        .packages
        .iter()
        .chain(&new.packages)
        .map(|package| package.name.as_str())
        .collect();
    names
        .into_iter()
        .filter_map(|name| {
            let before = old.package(name);
            let after = new.package(name);
            if before == after {
                return None;
            }
            let old = before.map(LockedPackage::version_text);
            let new = after.map(LockedPackage::version_text);
            if old == new && before.is_some() && after.is_some() {
                return None;
            }
            Some(Change {
                name: name.to_owned(),
                old,
                new,
            })
        })
        .collect()
}

/// `struck package add`.
pub fn add(root: &Path, request: &AddRequest, cache: &Path) -> Result<Vec<Change>, CommandError> {
    let mut files = Files::read(root)?;
    let mut session = Session::new(cache);
    let (source, folder) = locate_new(root, request, &mut session)?;
    let manifest = read_package_manifest(&folder)?;
    let name = manifest.name.clone();
    let existing = files
        .manifest
        .dependencies
        .iter()
        .chain(&files.manifest.dev_dependencies)
        .find(|dependency| dependency.name == name);
    // `add` of a version replaces a commit (05 §14.01.09 "Versions").
    let replaces_commit = existing.is_some_and(|dependency| {
        matches!(
            &dependency.source,
            Source::Git {
                pin: Pin::Commit(_),
                ..
            }
        ) && matches!(
            &source,
            Source::Git {
                pin: Pin::Version(_),
                ..
            }
        )
    });
    if existing.is_some() && !replaces_commit {
        return Err(CommandError::new(
            "M0013",
            format!("`{name}` is a dependency of the project already; `struck package update` raises its version"),
        ));
    }
    let project = crate::project::load_project_with_cache(root, cache)
        .map_err(|error| CommandError::plain(error.to_string()))?;
    if top_level_modules(&project.modules).contains(&name) {
        return Err(CommandError::new(
            "M0015",
            format!("the package `{name}` is named like the project's module `{name}`, so `{name}:…` would have two meanings; rename the module"),
        ));
    }
    if replaces_commit {
        files.table(false).remove(&name);
        files.table(true).remove(&name);
    }
    files.add_compiler_line();
    files
        .table(request.dev)
        .insert(name, requirement_json(&source));
    files.reparse()?;
    let lock = select(&files.root, &files.manifest, &mut session)?;
    files.write(&lock)?;
    Ok(changes(&files.lock, &lock))
}

/// Where `add`'s target is, as the requirement to write and the folder of
/// the package at the selected version.
fn locate_new(
    root: &Path,
    request: &AddRequest,
    session: &mut Session,
) -> Result<(Source, PathBuf), CommandError> {
    let target = request.target.trim();
    let git_source = git::github_folder(target).or_else(|| {
        is_repository_url(target).then(|| (target.trim_end_matches('/').to_owned(), None))
    });
    let Some((url, folder)) = git_source else {
        if request.version.is_some() || request.commit.is_some() {
            return Err(CommandError::plain(
                "`--version` and `--commit` name a version of a repository, not of a folder on disk",
            ));
        }
        let mut path = root.join(target);
        if path.file_name().is_some_and(|file| file == MANIFEST_FILE) {
            path.pop();
        }
        let Ok(folder) = path.canonicalize() else {
            return Err(CommandError::new(
                "M0011",
                format!("`{target}` is neither a repository URL nor a folder that exists"),
            ));
        };
        let written = relative_path(&folder, root);
        return Ok((Source::Path(written), folder));
    };
    if let Some(version) = &request.version {
        if !is_release(version) {
            return Err(CommandError::plain(format!(
                "`{version}` isn't a version such as `1.2.0`"
            )));
        }
    }
    if let Some(commit) = &request.commit {
        if !is_commit(commit) {
            return Err(CommandError::plain(format!(
                "`{commit}` isn't a full commit id (40 hexadecimal digits)"
            )));
        }
    }
    // A package in a folder is versioned by `<name>-v` tags, so its name is
    // read first, at the default branch.
    let name = match &folder {
        Some(_) => {
            let head = git::head(&url).map_err(CommandError::plain)?;
            let at_head = session.export(&url, folder.as_deref(), &head)?;
            read_package_manifest(&at_head)?.name
        }
        None => String::new(),
    };
    if let Some(commit) = &request.commit {
        let exported = session.export(&url, folder.as_deref(), commit)?;
        let pin = Pin::Commit(commit.clone());
        return Ok((Source::Git { url, folder, pin }, exported));
    }
    let versions = session.versions(&url, folder.as_deref(), &name)?;
    let chosen = match &request.version {
        Some(version) => {
            let wanted = Version::parse(version).expect("checked above");
            match versions.get(&wanted) {
                Some(commit) => (wanted, commit.clone()),
                None => {
                    return Err(CommandError::new(
                        "M0020",
                        format!("`{url}` has no tag for version {wanted}"),
                    ))
                }
            }
        }
        None => match versions.iter().next_back() {
            Some((version, commit)) => (*version, commit.clone()),
            None => {
                return Err(CommandError::new(
                    "M0020",
                    format!("`{url}` has no version tag for the package; release a version first, or name a commit with `--commit`"),
                ))
            }
        },
    };
    let exported = session.export(&url, folder.as_deref(), &chosen.1)?;
    check_tag_version(&exported, chosen.0)?;
    let pin = Pin::Version(chosen.0.to_string());
    Ok((Source::Git { url, folder, pin }, exported))
}

/// Reads and checks a package's manifest: there, valid, a `library`.
fn read_package_manifest(folder: &Path) -> Result<Manifest, CommandError> {
    let path = folder.join(MANIFEST_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Err(CommandError::new(
            "M0011",
            format!(
                "`{}` holds no `{MANIFEST_FILE}`, so it is no package",
                folder.display()
            ),
        ));
    };
    let manifest = parse_manifest(&text).map_err(|diagnostics| CommandError {
        code: catalog_code(&diagnostics[0].code),
        message: format!(
            "the package's `{MANIFEST_FILE}` has errors: {}",
            diagnostics[0].message
        ),
    })?;
    if manifest.kind != ProjectKind::Library {
        return Err(CommandError::new(
            "M0012",
            format!("`{}` is a `binary`, not a package: a package's `{MANIFEST_FILE}` has `\"kind\": \"library\"`", manifest.name),
        ));
    }
    Ok(manifest)
}

/// M0019 when the manifest at a version tag states another version.
fn check_tag_version(folder: &Path, version: Version) -> Result<(), CommandError> {
    let manifest = read_package_manifest(folder)?;
    if manifest.version != version.to_string() {
        return Err(CommandError::new(
            "M0019",
            format!(
                "the tag of `{}` {version} holds a `{MANIFEST_FILE}` with version {}; a tag and its manifest agree",
                manifest.name, manifest.version
            ),
        ));
    }
    Ok(())
}

/// `struck package remove`: by name, URL or path.
pub fn remove(root: &Path, target: &str, cache: &Path) -> Result<Vec<Change>, CommandError> {
    let mut files = Files::read(root)?;
    let target = target.trim();
    let github = git::github_folder(target);
    let path = root.join(target).canonicalize().ok();
    let matches = |dependency: &Dependency| {
        if dependency.name == target {
            return true;
        }
        match &dependency.source {
            Source::Git { url, folder, .. } => {
                url == target.trim_end_matches('/')
                    || github
                        .as_ref()
                        .is_some_and(|(github, inner)| github == url && inner == folder)
            }
            Source::Path(written) => {
                let mut folder = root.join(written);
                if folder.file_name().is_some_and(|file| file == MANIFEST_FILE) {
                    folder.pop();
                }
                let folder = folder.canonicalize().ok();
                folder.is_some()
                    && (folder == path || {
                        let mut given = path.clone();
                        if let Some(given) = &mut given {
                            given.pop();
                        }
                        folder == given && target.ends_with(MANIFEST_FILE)
                    })
            }
        }
    };
    let found: Vec<(String, bool)> = files
        .manifest
        .dependencies
        .iter()
        .map(|dependency| (dependency, false))
        .chain(files.manifest.dev_dependencies.iter().map(|d| (d, true)))
        .filter(|(dependency, _)| matches(dependency))
        .map(|(dependency, dev)| (dependency.name.clone(), dev))
        .collect();
    let Some((name, dev)) = found.into_iter().next() else {
        return Err(CommandError::plain(format!(
            "`{target}` is not a dependency of the project"
        )));
    };
    files.table(dev).remove(&name);
    files.reparse()?;
    let mut session = Session::new(cache);
    let lock = select(&files.root, &files.manifest, &mut session)?;
    files.write(&lock)?;
    Ok(changes(&files.lock, &lock))
}

/// `struck package install`: fetches what the lock names; a lock that
/// doesn't match the manifest is written again first.
pub fn install(root: &Path, cache: &Path) -> Result<Vec<Change>, CommandError> {
    let files = Files::read(root)?;
    let mut session = Session::new(cache);
    for package in &files.lock.packages {
        if let (Some(url), Some(commit)) = (&package.url, &package.commit) {
            let folder = session.export(url, package.folder.as_deref(), commit)?;
            if package.hash.is_some() && hash::folder_hash(&folder) != package.hash {
                return Err(CommandError::new(
                    "M0017",
                    format!(
                        "the files of `{}` at {commit} don't match the lock's content hash",
                        package.name
                    ),
                ));
            }
        }
    }
    let project = crate::project::load_project_with_cache(root, cache)
        .map_err(|error| CommandError::plain(error.to_string()))?;
    let stale = project
        .packages
        .diagnostics
        .iter()
        .any(|diagnostic| matches!(diagnostic.code.as_str(), "M0016" | "M0017"));
    if !stale {
        if let Some(problem) = project.packages.diagnostics.first() {
            return Err(CommandError {
                code: catalog_code(&problem.code),
                message: problem.message.clone(),
            });
        }
        return Ok(Vec::new());
    }
    let lock = select(&files.root, &files.manifest, &mut session)?;
    files.write(&lock)?;
    Ok(changes(&files.lock, &lock))
}

/// `struck package update`: raises the project's own minimums, then
/// selects again.
pub fn update(
    root: &Path,
    name: Option<&str>,
    mode: Mode,
    cache: &Path,
) -> Result<Vec<Change>, CommandError> {
    let mut files = Files::read(root)?;
    let mut session = Session::new(cache);
    let requirements: Vec<(Dependency, bool)> = files
        .manifest
        .dependencies
        .iter()
        .map(|dependency| (dependency.clone(), false))
        .chain(
            files
                .manifest
                .dev_dependencies
                .iter()
                .map(|dependency| (dependency.clone(), true)),
        )
        .collect();
    if let Some(name) = name {
        if !requirements
            .iter()
            .any(|(dependency, _)| dependency.name == name)
        {
            return Err(CommandError::plain(format!(
                "`{name}` is not a dependency of the project"
            )));
        }
    }
    for (dependency, dev) in requirements {
        if name.is_some_and(|name| name != dependency.name) {
            continue;
        }
        let Source::Git {
            url,
            folder,
            pin: Pin::Version(minimum),
        } = &dependency.source
        else {
            continue;
        };
        let minimum = Version::parse(minimum).expect("a checked requirement");
        let current = files
            .lock
            .package(&dependency.name)
            .and_then(|package| package.version.as_deref())
            .and_then(Version::parse)
            .filter(|locked| *locked >= minimum)
            .unwrap_or(minimum);
        let versions = session.versions(url, folder.as_deref(), &dependency.name)?;
        let newest = versions
            .keys()
            .copied()
            .filter(|version| match mode {
                Mode::Safe => version.major == current.major && version.minor == current.minor,
                Mode::Minor => version.major == current.major,
                Mode::Breaking => true,
            })
            .max();
        let Some(newest) = newest.filter(|newest| *newest > minimum) else {
            continue;
        };
        let source = Source::Git {
            url: url.clone(),
            folder: folder.clone(),
            pin: Pin::Version(newest.to_string()),
        };
        files
            .table(dev)
            .insert(dependency.name.clone(), requirement_json(&source));
    }
    files.reparse()?;
    let lock = select(&files.root, &files.manifest, &mut session)?;
    files.write(&lock)?;
    Ok(changes(&files.lock, &lock))
}

/// The clones and tag lists of one command.
struct Session {
    cache: PathBuf,
    repositories: BTreeMap<(String, Option<String>), Repository>,
    tags: BTreeMap<String, BTreeMap<String, String>>,
}

impl Session {
    fn new(cache: &Path) -> Self {
        Self {
            cache: cache.to_path_buf(),
            repositories: BTreeMap::new(),
            tags: BTreeMap::new(),
        }
    }

    /// The package's folder at `commit`, from the cache or fetched into it.
    fn export(
        &mut self,
        url: &str,
        folder: Option<&str>,
        commit: &str,
    ) -> Result<PathBuf, CommandError> {
        let cached = cache_folder(&self.cache, url, folder, commit);
        if cached.join(MANIFEST_FILE).is_file() {
            return Ok(cached);
        }
        let key = (url.to_owned(), folder.map(str::to_owned));
        if !self.repositories.contains_key(&key) {
            let repository =
                Repository::clone(&self.cache, url, folder).map_err(CommandError::plain)?;
            self.repositories.insert(key.clone(), repository);
        }
        self.repositories[&key]
            .export(&self.cache, commit)
            .map_err(CommandError::plain)
    }

    /// The versions the package's tags name.
    fn versions(
        &mut self,
        url: &str,
        folder: Option<&str>,
        name: &str,
    ) -> Result<BTreeMap<Version, String>, CommandError> {
        if !self.tags.contains_key(url) {
            let tags = git::tags(url).map_err(CommandError::plain)?;
            self.tags.insert(url.to_owned(), tags);
        }
        Ok(git::versions(&self.tags[url], name, folder.is_some()))
    }
}

/// One package version the selection visited: its manifest and folder.
struct Node {
    folder: PathBuf,
    manifest: Manifest,
}

/// Who asked for what: the requester's name (`the project` for the root)
/// and the requirement.
struct Asked {
    by: String,
    source: Source,
}

/// Minimal version selection (05 §14.01.09 "Versions"): every package gets
/// the highest minimum stated for it anywhere in the graph, each version's
/// requirements read at the minimum that names it. The result never
/// changes because a newer tag was pushed.
fn select(root: &Path, manifest: &Manifest, session: &mut Session) -> Result<Lock, CommandError> {
    let mut asked: BTreeMap<String, Vec<Asked>> = BTreeMap::new();
    let mut nodes: BTreeMap<(String, String), Node> = BTreeMap::new();
    let mut queue: Vec<(String, PathBuf, Dependency)> = manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
        .map(|dependency| {
            (
                "the project".to_owned(),
                root.to_path_buf(),
                dependency.clone(),
            )
        })
        .collect();
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    while let Some((by, base, dependency)) = queue.pop() {
        let name = dependency.name.clone();
        let (identity, source) = match &dependency.source {
            Source::Path(path) => {
                let mut folder = base.join(path);
                if folder.file_name().is_some_and(|file| file == MANIFEST_FILE) {
                    folder.pop();
                }
                let folder = folder.canonicalize().map_err(|_| {
                    CommandError::new(
                        "M0011",
                        format!("`{name}` names the folder `{path}`, which doesn't exist"),
                    )
                })?;
                let written = relative_path(&folder, root);
                (folder.display().to_string(), Source::Path(written))
            }
            Source::Git { url, folder, .. } => (
                match folder {
                    Some(folder) => format!("{url} ({folder})"),
                    None => url.clone(),
                },
                dependency.source.clone(),
            ),
        };
        if let Some(known) = sources.get(&name) {
            if *known != identity {
                return Err(CommandError::new(
                    "M0013",
                    format!("two packages named `{name}` come from different sources, `{known}` and `{identity}`"),
                ));
            }
        }
        sources.insert(name.clone(), identity.clone());
        asked.entry(name.clone()).or_default().push(Asked {
            by,
            source: source.clone(),
        });
        let (key, folder) = match &source {
            Source::Path(written) => (written.clone(), root.join(written)),
            Source::Git { url, folder, pin } => {
                let commit = match pin {
                    Pin::Commit(commit) => commit.clone(),
                    Pin::Version(minimum) => {
                        let minimum = Version::parse(minimum).expect("a checked requirement");
                        let versions = session.versions(url, folder.as_deref(), &name)?;
                        let Some((found, commit)) = versions
                            .iter()
                            .find(|(version, _)| version.satisfies(minimum))
                        else {
                            return Err(CommandError::new(
                                "M0020",
                                format!(
                                    "`{url}` has no tag of `{name}` that meets version {minimum}"
                                ),
                            ));
                        };
                        let exported = session.export(url, folder.as_deref(), commit)?;
                        check_tag_version(&exported, *found)?;
                        commit.clone()
                    }
                };
                (
                    commit.clone(),
                    session.export(url, folder.as_deref(), &commit)?,
                )
            }
        };
        if nodes.contains_key(&(name.clone(), key.clone())) {
            continue;
        }
        let package = read_package_manifest(&folder)?;
        if package.name != name {
            return Err(CommandError::new(
                "M0013",
                format!("the requirement is named `{name}`, but its package's `{MANIFEST_FILE}` names it `{}`", package.name),
            ));
        }
        for inner in &package.dependencies {
            queue.push((name.clone(), folder.clone(), inner.clone()));
        }
        nodes.insert(
            (name, key),
            Node {
                folder,
                manifest: package,
            },
        );
    }
    let mut lock = Lock::default();
    for (name, requests) in &asked {
        let commits: Vec<&Asked> = requests
            .iter()
            .filter(|asked| {
                matches!(
                    asked.source,
                    Source::Git {
                        pin: Pin::Commit(_),
                        ..
                    }
                )
            })
            .collect();
        let versions: Vec<(Version, &Asked)> = requests
            .iter()
            .filter_map(|asked| match &asked.source {
                Source::Git {
                    pin: Pin::Version(version),
                    ..
                } => Some((Version::parse(version).expect("checked"), asked)),
                _ => None,
            })
            .collect();
        let entry = if let Some(Asked {
            source: Source::Path(path),
            ..
        }) = requests.first()
        {
            let node = &nodes[&(name.clone(), path.clone())];
            LockedPackage {
                name: name.clone(),
                path: Some(path.clone()),
                dependencies: names(&node.manifest),
                ..LockedPackage::default()
            }
        } else if let Some(first) = commits.first() {
            if let Some((version, asked)) = versions.first() {
                return Err(CommandError::new(
                    "M0014",
                    format!("`{name}` is pinned to a commit by {}, and {} requires version {version}; a commit satisfies no version requirement", first.by, asked.by),
                ));
            }
            let Source::Git {
                url,
                folder,
                pin: Pin::Commit(commit),
            } = &first.source
            else {
                unreachable!("a commit requirement");
            };
            if let Some(other) = commits.iter().find(|asked| {
                !matches!(&asked.source, Source::Git { pin: Pin::Commit(c), .. } if c == commit)
            }) {
                return Err(CommandError::new(
                    "M0014",
                    format!("`{name}` is pinned to two commits, by {} and by {}", first.by, other.by),
                ));
            }
            let node = &nodes[&(name.clone(), commit.clone())];
            LockedPackage {
                name: name.clone(),
                url: Some(url.clone()),
                folder: folder.clone(),
                commit: Some(commit.clone()),
                hash: hash::folder_hash(&node.folder),
                dependencies: names(&node.manifest),
                ..LockedPackage::default()
            }
        } else {
            let (highest, _) = versions
                .iter()
                .max_by_key(|(version, _)| *version)
                .expect("a git requirement has a version or a commit");
            if let Some((other, asked)) = versions
                .iter()
                .find(|(version, _)| version.line() != highest.line())
            {
                let (_, top) = versions
                    .iter()
                    .find(|(version, _)| version == highest)
                    .expect("the highest is one of them");
                return Err(CommandError::new(
                    "M0014",
                    format!(
                        "`{name}` is required in two major versions: {} by {} and {} by {}; a build has one version of each package",
                        highest.line_name(), top.by, other.line_name(), asked.by
                    ),
                ));
            }
            let Source::Git { url, folder, .. } = &versions[0].1.source else {
                unreachable!("a version requirement");
            };
            let found = session.versions(url, folder.as_deref(), name)?;
            let (selected, commit) = found
                .iter()
                .find(|(version, _)| version.satisfies(*highest))
                .map(|(version, commit)| (*version, commit.clone()))
                .ok_or_else(|| {
                    CommandError::new(
                        "M0020",
                        format!("`{url}` has no tag of `{name}` that meets version {highest}"),
                    )
                })?;
            let exported = session.export(url, folder.as_deref(), &commit)?;
            let manifest = read_package_manifest(&exported)?;
            LockedPackage {
                name: name.clone(),
                url: Some(url.clone()),
                folder: folder.clone(),
                version: Some(selected.to_string()),
                commit: Some(commit),
                hash: hash::folder_hash(&exported),
                dependencies: names(&manifest),
                ..LockedPackage::default()
            }
        };
        lock.packages.push(entry);
    }
    // A package only an older version needed is left out: the lock holds
    // what the selected versions reach.
    let reached = reachable(manifest, &lock);
    lock.packages
        .retain(|package| reached.contains(&package.name));
    lock.normalize();
    Ok(lock)
}

fn names(manifest: &Manifest) -> Vec<String> {
    manifest
        .dependencies
        .iter()
        .map(|dependency| dependency.name.clone())
        .collect()
}

/// The names the project reaches through the selected versions.
fn reachable(manifest: &Manifest, lock: &Lock) -> BTreeSet<String> {
    let mut reached = BTreeSet::new();
    let mut queue: Vec<String> = manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
        .map(|dependency| dependency.name.clone())
        .collect();
    while let Some(name) = queue.pop() {
        if !reached.insert(name.clone()) {
            continue;
        }
        if let Some(package) = lock.package(&name) {
            queue.extend(package.dependencies.iter().cloned());
        }
    }
    reached
}

#[cfg(test)]
mod tests;
