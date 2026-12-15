use super::*;
use crate::diagnostic::Severity;
use crate::test_support::TempProject;

/// A folder holding the project `app/` and, beside it, its packages.
struct Workspace {
    folder: TempProject,
}

impl Workspace {
    fn new() -> Self {
        let folder = TempProject::new("packages");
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

    fn write(&self, path: &str, text: &str) {
        self.folder.write(path, text);
    }

    /// A library `name` in the folder `name/`, with more manifest fields
    /// (`, "dependencies": …`).
    fn library(&self, name: &str, extra: &str) {
        self.write(
            &format!("{name}/struck.json"),
            &format!(r#"{{ "name": "{name}", "version": "0.1.0", "kind": "library"{extra} }}"#),
        );
    }

    /// The project's manifest with these `dependencies`.
    fn depends(&self, dependencies: &str) {
        self.write(
            "app/struck.json",
            &format!(
                r#"{{ "name": "app", "version": "0.1.0", "kind": "library", "dependencies": {dependencies} }}"#
            ),
        );
    }

    /// Writes the lock, as `struck package install` does.
    fn install(&self) {
        let installed = commands::install(&self.app(), &self.cache());
        assert!(installed.is_ok(), "the lock is written {installed:?}");
    }

    /// The errors of the project, through the whole pipeline.
    fn check(&self) -> Vec<Diagnostic> {
        let (app, cache) = (self.app(), self.cache());
        crate::driver::on_large_stack(move || {
            let project =
                crate::project::load_project_with_cache(&app, &cache).expect("the project loads");
            crate::driver::check_project(project)
                .analysis
                .diagnostics
                .into_iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .collect()
        })
    }

    fn codes(&self) -> Vec<String> {
        self.check().into_iter().map(|d| d.code).collect()
    }

    /// Asserts the project's error codes.
    fn expect(&self, codes: &[&str]) {
        let found = self.check();
        let shown: Vec<&str> = found.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(shown, codes, "{found:#?}");
    }
}

#[test]
fn accepts_a_path_dependency_with_its_lock() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    let lock = std::fs::read_to_string(workspace.app().join(lock::LOCK_FILE)).unwrap();
    assert!(
        lock.contains(r#""path": "../shapes""#) && !lock.contains("hash"),
        "a path package records its path alone {lock}"
    );
    workspace.expect(&[]);
}

#[test]
fn accepts_a_path_to_a_packages_manifest_like_its_folder() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.depends(r#"{ "shapes": { "path": "../shapes/struck.json" } }"#);
    workspace.install();
    workspace.expect(&[]);
}

#[test]
fn accepts_a_project_with_no_dependencies_and_no_lock() {
    let workspace = Workspace::new();
    workspace.expect(&[]);
    assert!(
        !workspace.app().join(lock::LOCK_FILE).exists(),
        "a check writes no lock"
    );
}

#[test]
fn rejects_a_project_with_dependencies_and_no_lock() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.expect(&["M0016"]);
}

#[test]
fn rejects_a_lock_that_does_not_match_the_manifest() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.library("colors", "");
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    workspace
        .depends(r#"{ "shapes": { "path": "../shapes" }, "colors": { "path": "../colors" } }"#);
    let found = workspace.check();
    assert!(
        found.len() == 1
            && found[0].code == "M0016"
            && found[0].message.contains("struck package install"),
        "it names the command that fixes it {found:?}"
    );
    workspace.install();
    workspace.expect(&[]);
}

#[test]
fn rejects_a_missing_folder() {
    let workspace = Workspace::new();
    workspace.depends(r#"{ "shapes": { "path": "../nowhere" } }"#);
    workspace.expect(&["M0011"]);
}

#[test]
fn rejects_a_folder_with_no_manifest() {
    let workspace = Workspace::new();
    workspace.write("shapes/src/lib.sr", "export let x(): i32 { return 0; }\n");
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.expect(&["M0011"]);
}

#[test]
fn rejects_a_package_that_is_a_binary() {
    let workspace = Workspace::new();
    workspace.write(
        "shapes/struck.json",
        r#"{ "name": "shapes", "version": "0.1.0" }"#,
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.expect(&["M0012"]);
}

#[test]
fn rejects_a_key_that_is_not_the_packages_name() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.depends(r#"{ "forms": { "path": "../shapes" } }"#);
    workspace.expect(&["M0013"]);
}

#[test]
fn rejects_two_packages_with_one_name_from_two_sources() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "other/shapes/struck.json",
        r#"{ "name": "shapes", "version": "0.1.0", "kind": "library" }"#,
    );
    workspace.library(
        "colors",
        r#", "dependencies": { "shapes": { "path": "../other/shapes" } }"#,
    );
    workspace
        .depends(r#"{ "shapes": { "path": "../shapes" }, "colors": { "path": "../colors" } }"#);
    workspace.expect(&["M0013"]);
}

#[test]
fn rejects_a_dependency_cycle() {
    let workspace = Workspace::new();
    workspace.library(
        "first",
        r#", "dependencies": { "second": { "path": "../second" } }"#,
    );
    workspace.library(
        "second",
        r#", "dependencies": { "first": { "path": "../first" } }"#,
    );
    workspace.depends(r#"{ "first": { "path": "../first" } }"#);
    workspace.expect(&["M0021"]);
}

#[test]
fn rejects_a_layer_the_project_leaves_out() {
    let workspace = Workspace::new();
    workspace.library("shapes", r#", "stl": ["alloc", "io"]"#);
    workspace.write(
        "app/struck.json",
        r#"{ "name": "app", "version": "0.1.0", "kind": "library", "stl": ["alloc"], "dependencies": { "shapes": { "path": "../shapes" } } }"#,
    );
    let found = workspace.check();
    assert!(
        found
            .iter()
            .any(|d| d.code == "M0018" && d.message.contains("`io`")),
        "it names the layer {found:?}"
    );
}

#[test]
fn rejects_a_key_that_is_a_module_of_the_project() {
    let workspace = Workspace::new();
    workspace.library("lib", "");
    workspace.depends(r#"{ "lib": { "path": "../lib" } }"#);
    workspace.expect(&["M0015"]);
}

#[test]
fn rejects_a_package_written_for_another_compiler() {
    let workspace = Workspace::new();
    workspace.library("shapes", r#", "struck": "0.1""#);
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    let found = workspace.check();
    assert!(
        found.len() == 1
            && found[0].code == "M0009"
            && found[0].message.contains("0.1")
            && found[0].message.contains(&compiler_line()),
        "both lines {found:?}"
    );
}

#[test]
fn rejects_a_project_written_for_another_compiler() {
    let workspace = Workspace::new();
    workspace.write(
        "app/struck.json",
        r#"{ "name": "app", "version": "0.1.0", "struck": "9", "kind": "library" }"#,
    );
    workspace.expect(&["M0009"]);
    workspace.write(
        "app/struck.json",
        &format!(
            r#"{{ "name": "app", "version": "0.1.0", "struck": "{}", "kind": "library" }}"#,
            compiler_line()
        ),
    );
    workspace.expect(&[]);
}

#[test]
fn rejects_an_error_in_a_dependencys_manifest_under_its_name() {
    let workspace = Workspace::new();
    workspace.library("shapes", r#", "colour": 1"#);
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    let found = workspace.check();
    assert!(
        found.len() == 1
            && found[0].code == "M0002"
            && found[0].primary.path == "shapes:struck.json",
        "{found:?}"
    );
}

/// `shapes`, with a type with a private field, a module that exports a
/// function and keeps another, and a helper module.
fn shapes(workspace: &Workspace) {
    workspace.library("shapes", "");
    workspace.write(
        "shapes/types/square.srd",
        "type Square = { pub side: i32; secret: i32; }\n",
    );
    workspace.write(
        "shapes/src/area.sr",
        "import util(double);\n\
         export let area(s: Square): i32 { return double(s.side * s.side); }\n\
         let hidden(): i32 { return 0; }\n",
    );
    workspace.write(
        "shapes/src/util.sr",
        "export let double(x: i32): i32 { return x * 2; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
}

#[test]
fn accepts_a_qualified_type_an_imported_type_and_an_imported_function() {
    let workspace = Workspace::new();
    shapes(&workspace);
    workspace.write(
        "app/src/lib.sr",
        "import shapes(Square);\n\
         import shapes:area(area);\n\
         export let twice(s: shapes:Square): i32 { return area(s) * 2; }\n\
         export let side(s: Square): i32 { return s.side; }\n",
    );
    workspace.expect(&[]);
}

#[test]
fn rejects_an_unqualified_type_of_a_dependency() {
    let workspace = Workspace::new();
    shapes(&workspace);
    workspace.write(
        "app/src/lib.sr",
        "export let side(s: Square): i32 { return 0; }\n",
    );
    workspace.expect(&["R0007"]);
}

#[test]
fn rejects_an_import_of_a_name_that_is_not_exported() {
    let workspace = Workspace::new();
    shapes(&workspace);
    workspace.write(
        "app/src/lib.sr",
        "import shapes:area(hidden);\nexport let one(): i32 { return 1; }\n",
    );
    workspace.expect(&["R0004"]);
}

#[test]
fn rejects_a_private_field_read_across_packages() {
    let workspace = Workspace::new();
    shapes(&workspace);
    workspace.write(
        "app/src/lib.sr",
        "export let peek(s: shapes:Square): i32 { return s.secret; }\n",
    );
    workspace.expect(&["R0024"]);
}

#[test]
fn accepts_one_module_and_type_name_in_two_packages() {
    let workspace = Workspace::new();
    shapes(&workspace);
    workspace.write(
        "app/src/util.sr",
        "export let double(x: i32): i32 { return x + x; }\n",
    );
    workspace.write("app/types/square.srd", "type Square = { pub side: i32; }\n");
    workspace.write(
        "app/src/lib.sr",
        "import util(double);\n\
         export let both(a: Square, b: shapes:Square): i32 { return double(a.side + b.side); }\n",
    );
    workspace.expect(&[]);
}

#[test]
fn rejects_a_name_of_a_dependencys_dependency() {
    let workspace = Workspace::new();
    workspace.library("colors", "");
    workspace.write("colors/types/rgb.srd", "type Rgb = { pub red: u8; }\n");
    workspace.library(
        "shapes",
        r#", "dependencies": { "colors": { "path": "../colors" } }"#,
    );
    workspace.write(
        "shapes/types/square.srd",
        "type Square = { pub side: i32; pub color: colors:Rgb; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    workspace.expect(&[]);
    workspace.write(
        "app/src/lib.sr",
        "export let red(c: colors:Rgb): u8 { return c.red; }\n",
    );
    workspace.expect(&["R0007"]);
    workspace.write(
        "app/src/lib.sr",
        "import colors(Rgb);\nexport let one(): i32 { return 1; }\n",
    );
    workspace.expect(&["R0002"]);
}

#[test]
fn rejects_an_error_inside_a_dependency_under_its_name() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "shapes/src/area.sr",
        "export let area(): i32 { return true; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    let found = workspace.check();
    assert!(
        found.len() == 1 && found[0].primary.path == "shapes:src/area.sr",
        "the path starts with the package's name {found:?}"
    );
}

#[test]
fn rejects_an_impl_of_a_dependencys_trait_for_a_dependencys_type() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "shapes/types/all.srd",
        "trait Describe = { let describe(this): i32; }\ntype Dot = { pub x: i32; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    workspace.write(
        "app/types/glue.srd",
        "impl shapes:Dot = { when shapes:Describe { let describe(this): i32; } }\n",
    );
    workspace.write(
        "app/src/glue.sr",
        "impl shapes:Dot = { when shapes:Describe { let describe(this): i32 { return 1; } } }\n",
    );
    let codes = workspace.codes();
    assert!(
        codes.contains(&"R0021".to_owned()),
        "{:?}",
        workspace.check()
    );
}

#[test]
fn accepts_an_impl_of_a_dependencys_trait_for_the_projects_type() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "shapes/types/show.srd",
        "trait Describe = { let describe(this): i32; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    workspace.write(
        "app/types/dot.srd",
        "type Dot = { pub x: i32; }\nimpl Dot = { when shapes:Describe { let describe(this): i32; } }\n",
    );
    workspace.write(
        "app/src/dot.sr",
        "impl Dot = { when shapes:Describe { let describe(this): i32 { return this.x; } } }\n",
    );
    workspace.expect(&[]);
}

#[test]
fn accepts_a_dev_dependency_only_in_tests() {
    let workspace = Workspace::new();
    workspace.library("checks", "");
    workspace.write("checks/types/probe.srd", "type Probe = { pub x: i32; }\n");
    workspace.write(
        "app/struck.json",
        r#"{ "name": "app", "version": "0.1.0", "kind": "library", "dev_dependencies": { "checks": { "path": "../checks" } } }"#,
    );
    workspace.install();
    workspace.write(
        "app/tests/lib.tests.sr",
        "test \"probe\" {\n    let p: checks:Probe = { x: 1; };\n    assert(p.x == 1);\n}\n",
    );
    workspace.expect(&[]);
    workspace.write(
        "app/src/lib.sr",
        "export let probe(p: checks:Probe): i32 { return p.x; }\n",
    );
    workspace.expect(&["R0007"]);
}

// 05 §14.01.09: a dependency's warnings are its authors' to fix, and are
// not shown; its errors are.
#[test]
fn accepts_a_dependency_with_warnings_and_hides_them() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "shapes/src/area.sr",
        "@effects(io) export let area(): i32 {\n    print(\"x\");\n    return 1;\n}\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    let (app, cache) = (workspace.app(), workspace.cache());
    let all = crate::driver::on_large_stack(move || {
        let project = crate::project::load_project_with_cache(&app, &cache).unwrap();
        crate::driver::check_project(project).analysis.diagnostics
    });
    assert!(all.is_empty(), "no warning of `shapes` {all:?}");
    workspace.write(
        "app/src/lib.sr",
        "@effects(io) export let one(): i32 {\n    print(\"x\");\n    return 1;\n}\n",
    );
    let (app, cache) = (workspace.app(), workspace.cache());
    let all = crate::driver::on_large_stack(move || {
        let project = crate::project::load_project_with_cache(&app, &cache).unwrap();
        crate::driver::check_project(project).analysis.diagnostics
    });
    assert!(
        all.len() == 1 && all[0].code == "W0006" && all[0].primary.path == "src/lib.sr",
        "the project's own warning stays {all:?}"
    );
}

// 06 §15.12: an impl may name a dependency's type imported in one file
// and qualified in the other; the two still pair.
#[test]
fn accepts_an_impl_naming_a_dependencys_type_two_ways() {
    let workspace = Workspace::new();
    workspace.library("shapes", "");
    workspace.write(
        "shapes/types/square.srd",
        "type Square = { pub side: i32; }\n",
    );
    workspace.depends(r#"{ "shapes": { "path": "../shapes" } }"#);
    workspace.install();
    workspace.write(
        "app/types/lib.srd",
        "trait Sized = { let size(this): i32; }\nimpl shapes:Square = { when Sized; }\n",
    );
    workspace.write(
        "app/src/lib.sr",
        "import shapes(Square);\n\
         impl Square = { when Sized { let size(this) { return this.side; } } }\n\
         export let one(s: Square): i32 { return s.size(); }\n",
    );
    workspace.expect(&[]);
}
