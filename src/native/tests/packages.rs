use super::*;

/// A binary with a dependency `shapes` at `packages/shapes`: its type, a
/// method, an impl of the project's trait and a function, with a helper
/// of the same name as one of the project's (05 §14.01.09).
fn with_a_dependency() -> TempProject {
    let project = TempProject::new("native-packages");
    project.write(
        "packages/shapes/struck.json",
        r#"{ "name": "shapes", "version": "0.1.0", "kind": "library" }"#,
    );
    project.write(
        "packages/shapes/types/square.srd",
        "type Square = { pub side: i32; }\n\
         impl Square = { let area(this): i32; }\n",
    );
    project.write(
        "packages/shapes/src/square.sr",
        "import build(helper);\n\
         impl Square = { let area(this): i32 { return helper(this.side * this.side); } }\n",
    );
    project.write(
        "packages/shapes/src/build.sr",
        "export let square(side: i32): Square { return Square { side: side; }; }\n\
         export let helper(n: i32): i32 { return n; }\n",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "dependencies": { "shapes": { "path": "packages/shapes" } } }"#,
    );
    project.write(
        "types/main.srd",
        "trait Sized = { let size(this): i32; }\n\
         impl shapes:Square = { when Sized { let size(this): i32; } }\n",
    );
    project.write(
        "src/main.sr",
        "import shapes:build(square);\n\
         impl shapes:Square = { when Sized { let size(this): i32 { return this.side; } } }\n\
         let helper(n: i32): i32 { return n * 100; }\n\
         let main(): i32 {\n\
         \x20   let s: shapes:Square = square(3);\n\
         \x20   return helper(s.area()) + s.size();\n\
         }\n",
    );
    let installed =
        crate::project::packages::commands::install(project.path(), &project.path().join("cache"));
    assert!(installed.is_ok(), "{installed:?}");
    project
}

#[test]
fn accepts_a_program_with_a_dependency_natively() {
    if let Some((did, _)) = compare_project(&with_a_dependency()) {
        assert_eq!(did, Did::Returned("903".to_owned()), "{did:?}");
    }
}
