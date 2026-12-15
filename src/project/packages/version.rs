//! Versions of packages: a release `MAJOR.MINOR.PATCH`, the major version
//! a requirement stays within, and the version a git tag names
//! (05 §14.01.09 "Versions").

use std::fmt;

/// A release version: no pre-release and no build part.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// `1.2.0`; `None` for anything else, a pre-release included.
    pub fn parse(text: &str) -> Option<Self> {
        if !crate::project::manifest::is_release(text) {
            return None;
        }
        let mut parts = text.split('.').map(|part| part.parse::<u64>().ok());
        Some(Self {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        })
    }

    /// The major version a requirement stays within: below 1.0 the minor
    /// counts as the major, so `0.4.1` and `0.4.9` share one and `0.5.0`
    /// starts another.
    pub fn line(self) -> (u64, u64) {
        if self.major == 0 {
            (0, self.minor)
        } else {
            (self.major, 0)
        }
    }

    /// Whether this version meets the minimum `required`: the same major
    /// version, and not older.
    pub fn satisfies(self, required: Version) -> bool {
        self.line() == required.line() && self >= required
    }

    /// The major version as people write it: `1` for 1.4.2, `0.4` for 0.4.1.
    pub fn line_name(self) -> String {
        if self.major == 0 {
            format!("0.{}", self.minor)
        } else {
            self.major.to_string()
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// The version a tag names for a package: `1.2.0` or `v1.2.0` for a
/// package at the repository's root, `<name>-v1.2.0` for one in a folder.
/// A pre-release tag and any other tag name none.
pub fn tag_version(tag: &str, name: &str, in_folder: bool) -> Option<Version> {
    let text = if in_folder {
        tag.strip_prefix(name)?.strip_prefix("-v")?
    } else {
        tag.strip_prefix('v').unwrap_or(tag)
    };
    Version::parse(text)
}

/// The tag `struck package` looks for first when it reads a version.
pub fn tag_name(version: Version, name: &str, in_folder: bool) -> String {
    if in_folder {
        format!("{name}-v{version}")
    } else {
        format!("v{version}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).expect("a version")
    }

    #[test]
    fn accepts_later_versions_of_one_major() {
        assert!(version("1.9.0").satisfies(version("1.2.0")), "1.x");
        assert!(
            !version("2.0.0").satisfies(version("1.2.0")),
            "another major"
        );
        assert!(!version("1.1.0").satisfies(version("1.2.0")), "older");
        assert!(version("0.4.9").satisfies(version("0.4.1")), "0.4.x");
        assert!(
            !version("0.5.0").satisfies(version("0.4.1")),
            "below 1.0 the minor is the major"
        );
    }

    #[test]
    fn accepts_both_tag_forms() {
        assert_eq!(
            tag_version("v1.2.0", "color", false),
            Some(version("1.2.0"))
        );
        assert_eq!(tag_version("1.2.0", "color", false), Some(version("1.2.0")));
        assert_eq!(
            tag_version("color-v1.2.0", "color", true),
            Some(version("1.2.0"))
        );
        assert_eq!(
            tag_version("cli-v1.2.0", "color", true),
            None,
            "another package"
        );
        assert_eq!(
            tag_version("v1.2.0-beta.1", "color", false),
            None,
            "a pre-release"
        );
        assert_eq!(tag_version("release", "color", false), None, "another tag");
    }
}
