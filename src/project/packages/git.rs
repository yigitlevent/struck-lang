//! Fetching packages with the system's `git` (05 §14.01.10 "The cache and
//! the network"): tags from `git ls-remote`, and a commit's package folder
//! from a partial, sparse clone, copied into the read-only cache. Nothing
//! of the repository runs: no hooks, no submodules.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use super::cache_folder;
use super::version::{tag_version, Version};
use crate::project::manifest::MANIFEST_FILE;

/// Runs `git` with hooks turned off; its standard output, or its error.
fn git(arguments: &[&str], directory: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(arguments)
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    let output = command
        .output()
        .map_err(|error| format!("couldn't run `git`: {error}; install git to fetch packages"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "`git {}` failed: {}",
            arguments.join(" "),
            stderr.trim()
        ))
    }
}

/// The tags of a repository with the commit each names, peeled through
/// annotated tags.
pub fn tags(url: &str) -> Result<BTreeMap<String, String>, String> {
    let listing = git(&["ls-remote", "--tags", url], None)?;
    let mut tags = BTreeMap::new();
    let mut peeled = BTreeMap::new();
    for line in listing.lines() {
        let Some((commit, reference)) = line.split_once('\t') else {
            continue;
        };
        let Some(tag) = reference.strip_prefix("refs/tags/") else {
            continue;
        };
        match tag.strip_suffix("^{}") {
            Some(tag) => {
                peeled.insert(tag.to_owned(), commit.to_owned());
            }
            None => {
                tags.insert(tag.to_owned(), commit.to_owned());
            }
        }
    }
    tags.extend(peeled);
    Ok(tags)
}

/// The commit a repository's default branch is at.
pub fn head(url: &str) -> Result<String, String> {
    let listing = git(&["ls-remote", url, "HEAD"], None)?;
    listing
        .lines()
        .find_map(|line| line.split_once('\t').map(|(commit, _)| commit.to_owned()))
        .ok_or_else(|| format!("`{url}` has no default branch"))
}

/// The versions a package's tags name, with each one's commit; a package
/// in a folder reads only its own `<name>-v` tags.
pub fn versions(
    tags: &BTreeMap<String, String>,
    name: &str,
    in_folder: bool,
) -> BTreeMap<Version, String> {
    let mut versions = BTreeMap::new();
    for (tag, commit) in tags {
        if let Some(version) = tag_version(tag, name, in_folder) {
            // `v1.2.0` wins over `1.2.0` when both exist: either names it.
            versions.entry(version).or_insert_with(|| commit.clone());
        }
    }
    versions
}

static CLONES: AtomicU64 = AtomicU64::new(0);

/// A partial clone of one repository, with only the package's folder
/// checked out, kept for one command.
pub struct Repository {
    url: String,
    folder: Option<String>,
    clone: PathBuf,
}

impl Repository {
    /// Clones `url` below the cache, without file contents until a commit
    /// is checked out.
    pub fn clone(cache: &Path, url: &str, folder: Option<&str>) -> Result<Self, String> {
        std::fs::create_dir_all(cache)
            .map_err(|error| format!("couldn't create `{}`: {error}", cache.display()))?;
        let clone = cache.join(format!(
            ".clone-{}-{}",
            std::process::id(),
            CLONES.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&clone);
        let target = clone.to_string_lossy().into_owned();
        let mut arguments = vec![
            "clone",
            "--quiet",
            "--filter=blob:none",
            "--no-checkout",
            "--no-recurse-submodules",
        ];
        if folder.is_some() {
            arguments.push("--sparse");
        }
        arguments.extend(["--", url, &target]);
        git(&arguments, None)?;
        if let Some(folder) = folder {
            git(&["sparse-checkout", "set", "--", folder], Some(&clone))?;
        }
        Ok(Self {
            url: url.to_owned(),
            folder: folder.map(str::to_owned),
            clone,
        })
    }

    /// The package's folder at `commit`, in the cache: copied there on the
    /// first request, read-only.
    pub fn export(&self, cache: &Path, commit: &str) -> Result<PathBuf, String> {
        let destination = cache_folder(cache, &self.url, self.folder.as_deref(), commit);
        if destination.join(MANIFEST_FILE).is_file() {
            return Ok(destination);
        }
        git(
            &["checkout", "--quiet", "--force", "--detach", commit],
            Some(&self.clone),
        )?;
        let source = match &self.folder {
            Some(folder) => self.clone.join(folder),
            None => self.clone.clone(),
        };
        if !source.is_dir() {
            return Err(format!(
                "`{}` has no folder `{}` at {commit}",
                self.url,
                self.folder.as_deref().unwrap_or(".")
            ));
        }
        let partial = destination.with_extension("partial");
        let _ = remove_tree(&partial);
        copy_tree(&source, &partial)
            .map_err(|error| format!("couldn't copy into the cache: {error}"))?;
        let _ = remove_tree(&destination);
        std::fs::rename(&partial, &destination)
            .map_err(|error| format!("couldn't write the cache: {error}"))?;
        make_read_only(&destination);
        Ok(destination)
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.clone);
    }
}

/// Copies a folder's files, leaving out `.git`.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn make_read_only(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            make_read_only(&path);
        } else if let Ok(metadata) = path.metadata() {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(true);
            let _ = std::fs::set_permissions(&path, permissions);
        }
    }
}

/// Removes a folder whose files may be read-only.
pub fn remove_tree(folder: &Path) -> std::io::Result<()> {
    if !folder.exists() {
        return Ok(());
    }
    make_writable(folder);
    std::fs::remove_dir_all(folder)
}

#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            make_writable(&path);
        } else if let Ok(metadata) = path.metadata() {
            let mut permissions = metadata.permissions();
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(&path, permissions);
        }
    }
}

/// A GitHub folder or file URL as a browser shows it, turned into the
/// repository and the folder (05 §14.01.10 "`add`"):
/// `https://github.com/o/r/tree/main/packages/color` and
/// `https://github.com/o/r/blob/main/packages/color/struck.json` are both
/// `https://github.com/o/r` with the folder `packages/color`. The branch is
/// dropped. `None` for any other text.
pub fn github_folder(text: &str) -> Option<(String, Option<String>)> {
    let rest = text
        .strip_prefix("https://github.com/")
        .or_else(|| text.strip_prefix("http://github.com/"))?;
    let parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    let [owner, repository, rest @ ..] = parts.as_slice() else {
        return None;
    };
    let repository = repository.trim_end_matches(".git");
    let url = format!("https://github.com/{owner}/{repository}");
    match rest {
        [] => Some((url, None)),
        ["tree", _branch, folder @ ..] => {
            let folder = folder.join("/");
            Some((url, (!folder.is_empty()).then_some(folder)))
        }
        ["blob", _branch, folder @ .., file] if *file == MANIFEST_FILE => {
            let folder = folder.join("/");
            Some((url, (!folder.is_empty()).then_some(folder)))
        }
        _ => None,
    }
}
