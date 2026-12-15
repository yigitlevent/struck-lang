use super::*;
use crate::diagnostic::Severity;
use crate::test_support::TempProject;
use std::process::Command;

/// A folder with git repositories, a project `app/` and a package cache.
struct Workspace {
    folder: TempProject,
}

impl Workspace {
    fn new() -> Self {
        let folder = TempProject::new("package-git");
        folder.write(
            "app/struck.json",
            r#"{ "name": "app", "version": "0.1.0", "kind": "library" }"#,
        );
        folder.write("app/src/lib.sr", "export let one(): i32 { return 1; }\n");
        Self { folder }
    }

    fn app(&self) -> PathBuf {
        self.folder.path().join("app")
    }

    fn cache(&self) -> PathBuf {
        self.folder.path().join("cache")
    }

    fn manifest(&self) -> String {
        std::fs::read_to_string(self.app().join(MANIFEST_FILE)).unwrap()
    }

    fn lock(&self) -> Lock {
        let text = std::fs::read_to_string(self.app().join(super::super::lock::LOCK_FILE)).unwrap();
        Lock::parse(&text).expect("a lock")
    }

    /// The project's manifest with these `dependencies`.
    fn depends(&self, dependencies: &str) {
        self.folder.write(
            "app/struck.json",
            &format!(
                r#"{{ "name": "app", "version": "0.1.0", "kind": "library", "dependencies": {dependencies} }}"#
            ),
        );
    }

    /// A git repository in `name/`.
    fn repository(&self, name: &str) -> Repo {
        let path = self.folder.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        let repo = Repo { path };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo
    }

    fn add(&self, target: &str) -> Result<Vec<Change>, CommandError> {
        add(
            &self.app(),
            &AddRequest {
                target: target.to_owned(),
                ..AddRequest::default()
            },
            &self.cache(),
        )
    }

    /// The codes of the project's errors, read from the lock and `cache`.
    fn check_with(&self, cache: &Path) -> Vec<String> {
        let (app, cache) = (self.app(), cache.to_owned());
        crate::driver::on_large_stack(move || {
            let project = crate::project::load_project_with_cache(&app, &cache).unwrap();
            crate::driver::check_project(project)
                .analysis
                .diagnostics
                .into_iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .map(|diagnostic| diagnostic.code)
                .collect()
        })
    }

    fn check(&self) -> Vec<String> {
        self.check_with(&self.cache())
    }
}

struct Repo {
    path: PathBuf,
}

impl Repo {
    fn url(&self) -> String {
        format!("file://{}", self.path.display())
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "tag.gpgsign=false",
            ])
            .args(args)
            .current_dir(&self.path)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// Writes a library `name` at `version` in `folder` (`""` for the
    /// root), commits it and gives the commit.
    fn release(&self, folder: &str, name: &str, version: &str) -> String {
        let base = if folder.is_empty() {
            self.path.clone()
        } else {
            self.path.join(folder)
        };
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::write(
            base.join(MANIFEST_FILE),
            format!(r#"{{ "name": "{name}", "version": "{version}", "kind": "library" }}"#),
        )
        .unwrap();
        std::fs::write(
            base.join("src/lib.sr"),
            format!(
                "export let version(): i32 {{ return {}; }}\n",
                version.replace('.', "")
            ),
        )
        .unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", version]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn tag(&self, tag: &str) {
        self.git(&["tag", "--force", tag]);
    }
}

fn shown(changes: &[Change]) -> Vec<String> {
    changes.iter().map(ToString::to_string).collect()
}

#[test]
fn accepts_adding_the_newest_version_tag() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    for (version, tag) in [
        ("1.0.0", "v1.0.0"),
        ("1.2.0", "1.2.0"),
        ("1.3.0", "v1.3.0-beta.1"),
    ] {
        repo.release("", "color", version);
        repo.tag(tag);
    }
    repo.tag("nightly");
    let changes = workspace.add(&repo.url()).expect("added");
    assert_eq!(
        shown(&changes),
        vec!["added color 1.2.0"],
        "pre-releases are ignored"
    );
    let manifest = workspace.manifest();
    assert!(
        manifest.contains(r#""version": "1.2.0""#) && manifest.contains(r#""struck": ""#),
        "the requirement and the compiler line {manifest}"
    );
    let locked = workspace.lock().packages;
    assert!(
        locked.len() == 1
            && locked[0]
                .commit
                .as_ref()
                .is_some_and(|commit| commit.len() == 40)
            && locked[0]
                .hash
                .as_ref()
                .is_some_and(|hash| hash.starts_with("sha256-")),
        "{locked:?}"
    );
    assert!(workspace.check().is_empty(), "{:?}", workspace.check());
}

#[test]
fn accepts_folder_tags_and_ignores_the_others() {
    let workspace = Workspace::new();
    let repo = workspace.repository("kit");
    repo.release("packages/color", "color", "1.0.0");
    repo.tag("color-v1.0.0");
    repo.release("packages/cli", "cli", "2.0.0");
    repo.tag("cli-v2.0.0");
    repo.tag("v9.0.0");
    workspace.depends(&format!(
        r#"{{ "color": {{ "url": "{}", "folder": "packages/color", "version": "1.0.0" }} }}"#,
        repo.url()
    ));
    install(&workspace.app(), &workspace.cache()).expect("installed");
    let changes =
        update(&workspace.app(), None, Mode::Breaking, &workspace.cache()).expect("updated");
    assert!(changes.is_empty(), "only `color-v` tags count {changes:?}");
    assert_eq!(
        workspace.lock().packages[0].version.as_deref(),
        Some("1.0.0")
    );
    assert!(workspace.check().is_empty(), "{:?}", workspace.check());
}

#[test]
fn accepts_github_folder_urls_as_a_repository_and_a_folder() {
    let url = "https://github.com/someone/kit".to_owned();
    let color = Some("packages/color".to_owned());
    assert_eq!(
        git::github_folder("https://github.com/someone/kit/tree/main/packages/color"),
        Some((url.clone(), color.clone()))
    );
    assert_eq!(
        git::github_folder("https://github.com/someone/kit/blob/dev/packages/color/struck.json"),
        Some((url.clone(), color))
    );
    assert_eq!(
        git::github_folder("https://github.com/someone/kit.git"),
        Some((url, None))
    );
    assert_eq!(
        git::github_folder("https://github.com/someone/kit/blob/main/README.md"),
        None
    );
}

#[test]
fn accepts_a_commit_with_no_tags_that_update_leaves() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    let commit = repo.release("", "color", "0.1.0");
    let error = workspace.add(&repo.url()).expect_err("no version");
    assert_eq!(error.code, Some("M0020"), "{error}");
    assert!(
        !workspace.manifest().contains("dependencies"),
        "a failed add writes nothing"
    );
    let changes = add(
        &workspace.app(),
        &AddRequest {
            target: repo.url(),
            commit: Some(commit.clone()),
            ..AddRequest::default()
        },
        &workspace.cache(),
    )
    .expect("added");
    assert_eq!(
        shown(&changes),
        vec![format!("added color commit {}", &commit[..7])]
    );
    repo.release("", "color", "0.2.0");
    repo.tag("v0.2.0");
    let changes =
        update(&workspace.app(), None, Mode::Breaking, &workspace.cache()).expect("updated");
    assert!(changes.is_empty(), "a commit is never moved {changes:?}");
    assert!(workspace.check().is_empty(), "{:?}", workspace.check());
}

/// `color` with tags 1.0.0, 1.1.0, 1.9.0 and 2.0.0, which the project
/// needs at 1.0.0, and `shapes`, a path package that needs it at
/// `shapes_needs`.
fn two_requirements(workspace: &Workspace, shapes_needs: &str) -> Repo {
    let repo = workspace.repository("color");
    for version in ["1.0.0", "1.1.0", "1.9.0", "2.0.0"] {
        repo.release("", "color", version);
        repo.tag(&format!("v{version}"));
    }
    workspace.folder.write(
        "shapes/struck.json",
        &format!(
            r#"{{ "name": "shapes", "version": "0.1.0", "kind": "library", "dependencies": {{ "color": {{ "url": "{}", "version": "{shapes_needs}" }} }} }}"#,
            repo.url()
        ),
    );
    workspace.depends(&format!(
        r#"{{ "color": {{ "url": "{}", "version": "1.0.0" }}, "shapes": {{ "path": "../shapes" }} }}"#,
        repo.url()
    ));
    repo
}

#[test]
fn accepts_the_highest_minimum_and_no_newer_version() {
    let workspace = Workspace::new();
    two_requirements(&workspace, "1.1.0");
    install(&workspace.app(), &workspace.cache()).expect("installed");
    let color = workspace.lock().package("color").cloned().expect("locked");
    assert_eq!(
        color.version.as_deref(),
        Some("1.1.0"),
        "not 1.9.0 {color:?}"
    );
    assert!(workspace.check().is_empty(), "{:?}", workspace.check());
}

#[test]
fn rejects_two_major_versions_of_one_package() {
    let workspace = Workspace::new();
    two_requirements(&workspace, "2.0.0");
    let error = install(&workspace.app(), &workspace.cache()).expect_err("two majors");
    assert!(
        error.code == Some("M0014") && error.message.contains("shapes"),
        "it names the requesters {error}"
    );
}

#[test]
fn accepts_each_update_mode() {
    for (mode, expected) in [
        (Mode::Safe, "1.4.9"),
        (Mode::Minor, "1.9.0"),
        (Mode::Breaking, "2.1.0"),
    ] {
        let workspace = Workspace::new();
        let repo = workspace.repository("color");
        for version in ["1.4.2", "1.4.9", "1.9.0", "2.1.0"] {
            repo.release("", "color", version);
            repo.tag(&format!("v{version}"));
        }
        workspace.depends(&format!(
            r#"{{ "color": {{ "url": "{}", "version": "1.4.2" }} }}"#,
            repo.url()
        ));
        install(&workspace.app(), &workspace.cache()).expect("installed");
        let changes =
            update(&workspace.app(), Some("color"), mode, &workspace.cache()).expect("updated");
        assert_eq!(
            shown(&changes),
            vec![format!("updated color 1.4.2 -> {expected}")],
            "{mode:?}"
        );
        assert!(
            workspace
                .manifest()
                .contains(&format!(r#""version": "{expected}""#)),
            "the requirement is raised {}",
            workspace.manifest()
        );
    }
}

#[test]
fn rejects_a_tag_whose_manifest_states_another_version() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    repo.release("", "color", "0.9.0");
    repo.tag("v1.0.0");
    let error = workspace.add(&repo.url()).expect_err("the versions differ");
    assert!(
        error.code == Some("M0019") && error.message.contains("0.9.0"),
        "{error}"
    );
}

#[test]
fn accepts_the_locked_commit_after_its_tag_moves() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    let first = repo.release("", "color", "1.0.0");
    repo.tag("v1.0.0");
    workspace.add(&repo.url()).expect("added");
    repo.release("", "color", "1.0.0");
    repo.tag("v1.0.0");
    let changes = install(&workspace.app(), &workspace.cache()).expect("installed");
    assert!(changes.is_empty(), "{changes:?}");
    assert_eq!(
        workspace.lock().packages[0].commit.as_deref(),
        Some(first.as_str())
    );
    assert!(workspace.check().is_empty(), "{:?}", workspace.check());
}

#[test]
fn rejects_a_cached_package_whose_content_changed() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    let commit = repo.release("", "color", "1.0.0");
    repo.tag("v1.0.0");
    workspace.add(&repo.url()).expect("added");
    let cached = cache_folder(&workspace.cache(), &repo.url(), None, &commit).join("src/lib.sr");
    let mut permissions = cached.metadata().unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&cached, permissions).unwrap();
    std::fs::write(&cached, "export let version(): i32 { return 0; }\n").unwrap();
    assert_eq!(workspace.check(), vec!["M0017"]);
}

#[test]
fn rejects_a_check_with_an_empty_cache_without_fetching() {
    let workspace = Workspace::new();
    let repo = workspace.repository("color");
    repo.release("", "color", "1.0.0");
    repo.tag("v1.0.0");
    workspace.add(&repo.url()).expect("added");
    // With the repository gone, a check that fetched would fail otherwise.
    std::fs::remove_dir_all(&repo.path).unwrap();
    let empty = workspace.folder.path().join("empty-cache");
    assert_eq!(workspace.check_with(&empty), vec!["M0017"]);
    assert!(!empty.exists(), "a check writes no cache");
}
