//! `struck-lock.json`, the record of the package graph (05 §14.01.10 "The
//! lock file").

use serde::{Deserialize, Serialize};

/// The lock file's name, at the project root.
pub const LOCK_FILE: &str = "struck-lock.json";

/// Every package of the graph, sorted by name. A project with no
/// dependencies has `{}`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<LockedPackage>,
}

/// One package: its name, its source, what was selected, and the names of
/// its own dependencies. A path package records its path alone.
#[derive(Clone, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LockedPackage {
    pub name: String,
    /// A path package's folder, relative to the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The selected version; absent for a package pinned by commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The content hash of the package's folder, `sha256-<hex>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

impl Lock {
    /// Reads a lock's text; `None` when it isn't a lock.
    pub fn parse(text: &str) -> Option<Lock> {
        let mut lock: Lock = serde_json::from_str(text).ok()?;
        lock.normalize();
        Some(lock)
    }

    /// The text to write: two-space indentation and a final newline.
    pub fn to_text(&self) -> String {
        let mut lock = self.clone();
        lock.normalize();
        if lock.packages.is_empty() {
            return "{}\n".to_owned();
        }
        let mut text = serde_json::to_string_pretty(&lock).expect("a lock serializes");
        text.push('\n');
        text
    }

    /// Packages sorted by name, each one's dependencies sorted.
    pub fn normalize(&mut self) {
        for package in &mut self.packages {
            package.dependencies.sort();
            package.dependencies.dedup();
        }
        self.packages.sort();
    }

    pub fn package(&self, name: &str) -> Option<&LockedPackage> {
        self.packages.iter().find(|package| package.name == name)
    }
}

impl LockedPackage {
    /// The source as a person reads it: `path ../shapes`, or the URL and
    /// folder.
    pub fn source_text(&self) -> String {
        match (&self.path, &self.url, &self.folder) {
            (Some(path), _, _) => format!("path {path}"),
            (None, Some(url), Some(folder)) => format!("{url} ({folder})"),
            (None, Some(url), None) => url.clone(),
            (None, None, _) => String::new(),
        }
    }

    /// The version as a person reads it: `1.2.0`, `commit 1a2b3c4`, or the
    /// path.
    pub fn version_text(&self) -> String {
        match (&self.version, &self.commit, &self.path) {
            (Some(version), _, _) => version.clone(),
            (None, Some(commit), _) => format!("commit {}", &commit[..commit.len().min(7)]),
            (None, None, Some(path)) => format!("(path {path})"),
            (None, None, None) => String::new(),
        }
    }
}
