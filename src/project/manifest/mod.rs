//! `struck.json`, the project manifest (05 §14.01.08), and the
//! requirements of its `dependencies` (05 §14.01.09).

mod json;

use crate::diagnostic::Diagnostic;
use crate::source::SourceRange;
use json::{Json, Member, Node};

/// The manifest's file name, at the project root.
pub const MANIFEST_FILE: &str = "struck.json";

/// The manifest's fields, in the order `struck init` writes them.
pub const FIELDS: [&str; 12] = [
    "name",
    "version",
    "struck",
    "kind",
    "target",
    "author",
    "git_repo",
    "stl",
    "assets",
    "dependencies",
    "dev_dependencies",
    "scripts",
];

/// The fields of `author`.
pub const AUTHOR_FIELDS: [&str; 2] = ["name", "email"];

/// The fields of a requirement (05 §14.01.09 "Requirements").
pub const REQUIREMENT_FIELDS: [&str; 5] = ["url", "folder", "version", "commit", "path"];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Manifest {
    pub name: String,
    /// A semantic version (`1.2.3`, `1.0.0-beta.1+build.5`).
    pub version: String,
    /// The compiler release line the project is written for (`0.5`, `1`;
    /// a release such as `0.5.1` names its line), with the range of its value; `None` when any compiler checks it.
    pub struck: Option<(String, SourceRange)>,
    pub kind: ProjectKind,
    /// A triple of the target table (`layout::TARGETS`).
    pub target: String,
    pub author: Option<Author>,
    pub git_repo: Option<String>,
    /// The enabled standard-library layers besides `core`, which is always
    /// on (02 §08.02); `wasm` follows the target triple.
    pub stl: Vec<StlLayer>,
    /// The files built into the program, in the manifest's order.
    pub assets: Vec<Asset>,
    /// The packages the project needs, in the manifest's order.
    pub dependencies: Vec<Dependency>,
    /// The packages its tests need.
    pub dev_dependencies: Vec<Dependency>,
    /// Script name and shell command, in the manifest's order.
    pub scripts: Vec<(String, String)>,
}

/// A file built into the program (05 §14.01.08): its name, its path below
/// the package's `assets/` folder, and the range of that path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Asset {
    pub name: String,
    pub path: String,
    pub range: SourceRange,
}

/// One entry of `dependencies` (05 §14.01.09): the package's name, where
/// it comes from, and the ranges of its key and its value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dependency {
    pub name: String,
    pub source: Source,
    pub key_range: SourceRange,
    pub range: SourceRange,
}

/// Where a package comes from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    /// A git repository, a folder of it, and a version or a commit.
    Git {
        url: String,
        folder: Option<String>,
        pin: Pin,
    },
    /// A folder on disk, relative to the project.
    Path(String),
}

/// What a git requirement asks for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pin {
    /// The minimum version, within its major version.
    Version(String),
    /// A full commit id.
    Commit(String),
}

/// The folder an asset's path is relative to, at the project root.
pub const ASSETS_FOLDER: &str = "assets";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectKind {
    Binary,
    Library,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Author {
    pub name: Option<String>,
    pub email: Option<String>,
}

/// A standard-library layer the manifest can turn off (02 §08.02).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StlLayer {
    Alloc,
    Collections,
    Io,
    Platform,
    Concurrent,
    Net,
    Json,
}

impl StlLayer {
    pub const ALL: [StlLayer; 7] = [
        StlLayer::Alloc,
        StlLayer::Collections,
        StlLayer::Io,
        StlLayer::Platform,
        StlLayer::Concurrent,
        StlLayer::Net,
        StlLayer::Json,
    ];

    pub fn name(self) -> &'static str {
        match self {
            StlLayer::Alloc => "alloc",
            StlLayer::Collections => "collections",
            StlLayer::Io => "io",
            StlLayer::Platform => "platform",
            StlLayer::Concurrent => "concurrent",
            StlLayer::Net => "net",
            StlLayer::Json => "json",
        }
    }
}

/// Parses and validates a manifest. Every problem found is reported, each
/// with a code and the range of the key or value at fault.
pub fn parse_manifest(text: &str) -> Result<Manifest, Vec<Diagnostic>> {
    let root = json::parse(text).map_err(|error| {
        vec![Diagnostic::error(
            "M0001",
            format!("`{MANIFEST_FILE}` isn't valid JSON: {}", error.message),
            range(error.start, error.end),
        )]
    })?;
    let mut checker = Checker::default();
    let manifest = checker.manifest(&root);
    match manifest {
        Some(manifest) if checker.diagnostics.is_empty() => Ok(manifest),
        _ => Err(checker.diagnostics),
    }
}

fn range(start: u32, end: u32) -> SourceRange {
    SourceRange {
        path: MANIFEST_FILE.to_owned(),
        start_byte: start,
        end_byte: end,
    }
}

fn node_range(node: &Node) -> SourceRange {
    range(node.start, node.end)
}

#[derive(Default)]
struct Checker {
    diagnostics: Vec<Diagnostic>,
}

impl Checker {
    /// Reports the error `code` at `range`.
    fn error(&mut self, code: &str, message: impl Into<String>, range: SourceRange) {
        self.diagnostics
            .push(Diagnostic::error(code, message, range));
    }

    fn invalid(&mut self, node: &Node, message: String) {
        self.error("M0004", message, node_range(node));
    }

    /// The members of an object, after reporting the keys not in `known`.
    fn members<'a>(&mut self, node: &'a Node, what: &str, known: &[&str]) -> Option<&'a [Member]> {
        let Json::Object(members) = &node.value else {
            self.invalid(
                node,
                format!("{what} must be an object, not {}", node.value.kind()),
            );
            return None;
        };
        for member in members {
            if !known.contains(&member.key.as_str()) {
                self.error(
                    "M0002",
                    format!(
                        "`{}` isn't a field of {what}; the fields are {}",
                        member.key,
                        known
                            .iter()
                            .map(|field| format!("`{field}`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    range(member.key_start, member.key_end),
                );
            }
        }
        Some(members)
    }

    fn string<'a>(&mut self, node: &'a Node, field: &str) -> Option<&'a str> {
        match &node.value {
            Json::String(text) => Some(text),
            other => {
                self.invalid(
                    node,
                    format!("`{field}` must be a string, not {}", other.kind()),
                );
                None
            }
        }
    }

    /// `dependencies` or `dev_dependencies`: package names mapped to
    /// requirement objects (05 §14.01.09). A wrong one is M0010.
    fn dependencies(&mut self, node: &Node, field: &str) -> Vec<Dependency> {
        let Json::Object(members) = &node.value else {
            self.invalid(
                node,
                format!("`{field}` must be an object, not {}", node.value.kind()),
            );
            return Vec::new();
        };
        let mut dependencies = Vec::new();
        for member in members {
            let entry = format!("{field}.{}", member.key);
            if let Some(source) = self.requirement(&member.value, &entry) {
                dependencies.push(Dependency {
                    name: member.key.clone(),
                    source,
                    key_range: range(member.key_start, member.key_end),
                    range: node_range(&member.value),
                });
            }
        }
        dependencies
    }

    /// One requirement: `{ "url", "folder"?, "version" | "commit" }` or
    /// `{ "path" }`.
    fn requirement(&mut self, node: &Node, entry: &str) -> Option<Source> {
        let Json::Object(members) = &node.value else {
            self.error(
                "M0010",
                format!(
                    "`{entry}` must be an object such as `{{ \"url\": \"https://…\", \"version\": \"1.0.0\" }}` or `{{ \"path\": \"../shapes\" }}`, not {}",
                    node.value.kind()
                ),
                node_range(node),
            );
            return None;
        };
        let mut fields: Vec<(&str, &str)> = Vec::new();
        let mut valid = true;
        for member in members {
            let at = range(member.key_start, member.key_end);
            if !REQUIREMENT_FIELDS.contains(&member.key.as_str()) {
                self.error(
                    "M0010",
                    format!(
                        "`{}` isn't a field of a requirement; the fields are `url`, `folder`, `version`, `commit` and `path`",
                        member.key
                    ),
                    at,
                );
                valid = false;
                continue;
            }
            match &member.value.value {
                Json::String(text) if !text.trim().is_empty() => {
                    fields.push((member.key.as_str(), text.as_str()));
                }
                other => {
                    let problem = match other {
                        Json::String(_) => "is empty".to_owned(),
                        other => format!("must be a string, not {}", other.kind()),
                    };
                    self.error(
                        "M0010",
                        format!("`{entry}.{}` {problem}", member.key),
                        node_range(&member.value),
                    );
                    valid = false;
                }
            }
        }
        if !valid {
            return None;
        }
        let get = |name: &str| {
            fields
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        };
        let wrong = |checker: &mut Self, message: String| {
            checker.error("M0010", format!("`{entry}` {message}"), node_range(node));
            None
        };
        if let Some(path) = get("path") {
            if fields.len() > 1 {
                return wrong(
                    self,
                    "has `path` and other fields: a path requirement has `path` alone".to_owned(),
                );
            }
            return Some(Source::Path(path));
        }
        let Some(url) = get("url") else {
            return wrong(
                self,
                "needs `url` and a `version` or a `commit`, or `path` alone".to_owned(),
            );
        };
        if !is_repository_url(&url) {
            let member = members.iter().find(|member| member.key == "url")?;
            self.error(
                "M0010",
                format!("`{entry}.url` is `{url}`, which isn't a repository: write an `https://`, `ssh://`, `file://` or `git@host:path` URL"),
                node_range(&member.value),
            );
            return None;
        }
        let pin = match (get("version"), get("commit")) {
            (Some(_), Some(_)) => {
                return wrong(self, "has both `version` and `commit`: keep one".to_owned())
            }
            (None, None) => {
                return wrong(
                    self,
                    "needs a `version` or a `commit` beside `url`".to_owned(),
                )
            }
            (Some(version), None) => {
                if !is_release(&version) {
                    let member = members.iter().find(|member| member.key == "version")?;
                    self.error(
                        "M0010",
                        format!("`{entry}.version` is `{version}`, which isn't a version such as `1.2.0`"),
                        node_range(&member.value),
                    );
                    return None;
                }
                Pin::Version(version)
            }
            (None, Some(commit)) => {
                if !is_commit(&commit) {
                    let member = members.iter().find(|member| member.key == "commit")?;
                    self.error(
                        "M0010",
                        format!("`{entry}.commit` is `{commit}`, which isn't a full commit id (40 hexadecimal digits)"),
                        node_range(&member.value),
                    );
                    return None;
                }
                Pin::Commit(commit)
            }
        };
        let folder = get("folder").map(|folder| folder.trim_matches('/').to_owned());
        if let Some(folder) = &folder {
            let leaves = folder.starts_with('\\')
                || folder
                    .split(['/', '\\'])
                    .any(|part| part == ".." || part == ".")
                || folder.contains(':');
            if leaves {
                let member = members.iter().find(|member| member.key == "folder")?;
                self.error(
                    "M0010",
                    format!("`{entry}.folder` is `{folder}`: write a folder below the repository's root, such as `packages/color`"),
                    node_range(&member.value),
                );
                return None;
            }
        }
        Some(Source::Git { url, folder, pin })
    }

    /// A string-to-string object: `scripts`.
    fn table(&mut self, node: &Node, field: &str) -> Vec<(String, String)> {
        let Json::Object(members) = &node.value else {
            self.invalid(
                node,
                format!("`{field}` must be an object, not {}", node.value.kind()),
            );
            return Vec::new();
        };
        let mut entries = Vec::new();
        for member in members {
            let entry = format!("{field}.{}", member.key);
            if let Some(value) = self.string(&member.value, &entry) {
                if value.trim().is_empty() {
                    self.invalid(&member.value, format!("`{entry}` is empty"));
                } else {
                    entries.push((member.key.clone(), value.to_owned()));
                }
            }
        }
        entries
    }

    fn manifest(&mut self, root: &Node) -> Option<Manifest> {
        let members = self.members(root, "the manifest", &FIELDS)?;
        let field = |name: &str| {
            members
                .iter()
                .find(|member| member.key == name)
                .map(|member| &member.value)
        };
        let required = |checker: &mut Self, name: &str| {
            let found = field(name);
            if found.is_none() {
                checker.diagnostics.push(Diagnostic::error(
                    "M0003",
                    format!("the manifest has no `{name}`"),
                    range(root.start, root.start + 1),
                ));
            }
            found
        };
        let name = required(self, "name").and_then(|node| self.name(node));
        let version = required(self, "version").and_then(|node| self.version(node));
        let struck = field("struck").and_then(|node| {
            let text = self.string(node, "struck")?;
            let line = if is_release_line(text) {
                text.to_owned()
            } else if is_release(text) {
                release_line(text)
            } else {
                self.invalid(
                    node,
                    format!("`struck` is `{text}`, which isn't a compiler release line such as `0.5` or `1`, or a release such as `0.5.1`"),
                );
                return None;
            };
            Some((line, node_range(node)))
        });
        let kind = field("kind").map_or(Some(ProjectKind::Binary), |node| self.kind(node));
        let target = field("target").map_or(
            Some(crate::target::default_target().triple.to_owned()),
            |node| self.target(node),
        );
        let author = field("author").map(|node| self.author(node));
        let git_repo = field("git_repo").and_then(|node| {
            let text = self.string(node, "git_repo")?;
            if text.trim().is_empty() {
                self.invalid(node, "`git_repo` is empty".to_owned());
            }
            Some(text.to_owned())
        });
        let stl = field("stl").map_or(StlLayer::ALL.to_vec(), |node| self.stl(node));
        let assets = field("assets").map_or(Vec::new(), |node| self.assets(node));
        let dependencies = field("dependencies")
            .map_or(Vec::new(), |node| self.dependencies(node, "dependencies"));
        let dev_dependencies = field("dev_dependencies").map_or(Vec::new(), |node| {
            self.dependencies(node, "dev_dependencies")
        });
        let scripts = field("scripts").map_or(Vec::new(), |node| self.table(node, "scripts"));
        Some(Manifest {
            name: name?,
            version: version?,
            struck,
            kind: kind?,
            target: target?,
            author: author.flatten(),
            git_repo,
            stl,
            assets,
            dependencies,
            dev_dependencies,
            scripts,
        })
    }

    /// `assets`: names mapped to paths below `assets/`. A path that leaves
    /// the folder is M0008; whether the file is there is the resolver's
    /// check, which knows the project root.
    fn assets(&mut self, node: &Node) -> Vec<Asset> {
        let Json::Object(members) = &node.value else {
            self.invalid(
                node,
                format!("`assets` must be an object, not {}", node.value.kind()),
            );
            return Vec::new();
        };
        let mut assets = Vec::new();
        for member in members {
            let entry = format!("assets.{}", member.key);
            let Some(path) = self.string(&member.value, &entry) else {
                continue;
            };
            if path.trim().is_empty() {
                self.invalid(&member.value, format!("`{entry}` is empty"));
                continue;
            }
            let leaves = path.starts_with(['/', '\\'])
                || path.split(['/', '\\']).any(|part| part == "..")
                || path.contains(':');
            if leaves {
                self.error(
                    "M0008",
                    format!(
                        "the asset `{}` is at `{path}`, outside the `{ASSETS_FOLDER}/` folder: write a path below it, such as `fonts/inter.ttf`",
                        member.key
                    ),
                    node_range(&member.value),
                );
                continue;
            }
            assets.push(Asset {
                name: member.key.clone(),
                path: path.to_owned(),
                range: node_range(&member.value),
            });
        }
        assets
    }

    /// A letter, then letters, digits, `-` and `_`.
    fn name(&mut self, node: &Node) -> Option<String> {
        let text = self.string(node, "name")?;
        let mut chars = text.chars();
        let valid = chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && chars.all(|next| next.is_ascii_alphanumeric() || next == '-' || next == '_');
        if !valid {
            let problem = if text.is_empty() {
                "is empty".to_owned()
            } else {
                format!("`{text}` isn't a project name")
            };
            self.invalid(node, format!("the project name {problem}: it starts with a letter and holds letters, digits, `-` and `_`"));
            return None;
        }
        Some(text.to_owned())
    }

    fn version(&mut self, node: &Node) -> Option<String> {
        let text = self.string(node, "version")?;
        if !is_semver(text) {
            self.invalid(
                node,
                format!("`{text}` isn't a semantic version such as `0.1.0` or `1.0.0-beta.1`"),
            );
            return None;
        }
        Some(text.to_owned())
    }

    fn kind(&mut self, node: &Node) -> Option<ProjectKind> {
        match self.string(node, "kind")? {
            "binary" => Some(ProjectKind::Binary),
            "library" => Some(ProjectKind::Library),
            other => {
                self.invalid(
                    node,
                    format!("`{other}` isn't a project kind; use `binary` or `library`"),
                );
                None
            }
        }
    }

    fn target(&mut self, node: &Node) -> Option<String> {
        let text = self.string(node, "target")?;
        if crate::target::target(text).is_none() {
            self.error(
                "A0002",
                format!(
                    "the target `{text}` isn't supported; the supported targets are {}",
                    crate::target::supported_triples().join(", ")
                ),
                node_range(node),
            );
            return None;
        }
        Some(text.to_owned())
    }

    fn author(&mut self, node: &Node) -> Option<Author> {
        let members = self.members(node, "`author`", &AUTHOR_FIELDS)?;
        let mut author = Author::default();
        for member in members {
            let entry = format!("author.{}", member.key);
            let value = self.string(&member.value, &entry).map(str::to_owned);
            match member.key.as_str() {
                "name" => author.name = value,
                "email" => author.email = value,
                _ => {}
            }
        }
        Some(author)
    }

    fn stl(&mut self, node: &Node) -> Vec<StlLayer> {
        let items = match &node.value {
            Json::String(text) if text == "default" => return StlLayer::ALL.to_vec(),
            Json::Array(items) => items,
            other => {
                self.invalid(
                    node,
                    format!(
                        "`stl` must be `\"default\"` or a list of layers, not {}",
                        other.kind()
                    ),
                );
                return Vec::new();
            }
        };
        let mut layers = Vec::new();
        for item in items {
            let Some(name) = self.string(item, "stl") else {
                continue;
            };
            let layer = StlLayer::ALL.into_iter().find(|layer| layer.name() == name);
            let problem = match (name, layer) {
                ("core", _) => continue,
                (_, Some(layer)) if layers.contains(&layer) => format!("`{name}` is listed twice"),
                (_, Some(layer)) => {
                    layers.push(layer);
                    continue;
                }
                ("wasm", None) => {
                    "`wasm` isn't set in the manifest: the target triple selects it".to_owned()
                }
                (_, None) => format!(
                    "`{name}` isn't a standard-library layer; the layers are {}",
                    StlLayer::ALL
                        .map(|layer| format!("`{}`", layer.name()))
                        .join(", ")
                ),
            };
            self.error("M0005", problem, node_range(item));
        }
        layers
    }
}

/// A compiler release line: `MAJOR.MINOR` below 1.0, `MAJOR` from 1.0
/// (05 §14.01.09 "The compiler and the layers").
pub fn is_release_line(text: &str) -> bool {
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
    };
    match text.split_once('.') {
        Some(("0", minor)) => numeric(minor),
        Some(_) => false,
        None => numeric(text) && text != "0",
    }
}

/// The release line of a compiler version: `0.5` for `0.5.1`, `1` for
/// `1.2.0`.
pub fn release_line(version: &str) -> String {
    let mut parts = version.split(['.', '-', '+']);
    let major = parts.next().unwrap_or("0");
    if major == "0" {
        format!("0.{}", parts.next().unwrap_or("0"))
    } else {
        major.to_owned()
    }
}

/// `MAJOR.MINOR.PATCH` with no pre-release and no build part: a version a
/// requirement or a tag names.
pub fn is_release(text: &str) -> bool {
    is_semver(text) && !text.contains(['-', '+'])
}

/// A full commit id: 40 hexadecimal digits (or 64, for a SHA-256 repository).
pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A repository URL: `https://`, `ssh://`, `file://` or `git@host:path`
/// (05 §14.01.09 "Requirements").
pub fn is_repository_url(text: &str) -> bool {
    let after = |prefix: &str| text.strip_prefix(prefix).is_some_and(|rest| rest.len() > 1);
    after("https://")
        || after("ssh://")
        || after("file://")
        || text
            .strip_prefix("git@")
            .and_then(|rest| rest.split_once(':'))
            .is_some_and(|(host, path)| !host.is_empty() && !path.is_empty())
}

/// `MAJOR.MINOR.PATCH`, then an optional `-pre.release` and `+build`
/// (semver.org 2.0.0).
fn is_semver(text: &str) -> bool {
    let (rest, build) = match text.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (text, None),
    };
    let (core, pre) = match rest.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (rest, None),
    };
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
    };
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let core_parts: Vec<&str> = core.split('.').collect();
    core_parts.len() == 3
        && core_parts.iter().all(|part| numeric(part))
        && pre.is_none_or(|pre| {
            pre.split('.').all(|part| {
                identifier(part)
                    && (!part.bytes().all(|byte| byte.is_ascii_digit()) || numeric(part))
            })
        })
        && build.is_none_or(|build| build.split('.').all(identifier))
}

#[cfg(test)]
mod tests;
