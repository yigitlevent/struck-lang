use super::*;

/// The project `app/` with a dependency `shapes` beside it (05 §14.01.09).
const APP: &str = "import shapes:area(area);\n\
                   export let twice(s: shapes:Square): i32 { return area(s) * 2; }\n\
                   export let thrice(s: shapes:Square): i32 { return area(s) * 3; }\n";

fn workspace() -> (TempProject, Sai) {
    let folder = TempProject::new("sai-packages");
    folder.write(
        "shapes/struck.json",
        r#"{ "name": "shapes", "version": "0.1.0", "kind": "library" }"#,
    );
    folder.write(
        "shapes/types/square.srd",
        "type Square = { pub side: i32; }\n",
    );
    folder.write(
        "shapes/src/area.sr",
        "export let area(s: Square): i32 { return s.side * s.side; }\n",
    );
    folder.write(
        "app/struck.json",
        r#"{ "name": "app", "version": "0.1.0", "kind": "library", "dependencies": { "shapes": { "path": "../shapes" } } }"#,
    );
    folder.write("app/src/lib.sr", APP);
    let app = folder.path().join("app");
    let installed = crate::project::packages::commands::install(&app, &folder.path().join("cache"));
    assert!(installed.is_ok(), "{installed:?}");
    let sai = Sai::new(&app);
    (folder, sai)
}

#[test]
fn rejects_renaming_a_dependencys_symbol() {
    let (_folder, sai) = workspace();
    let refused = sai.dispatch(
        "refactor.rename",
        json!({
            "symbol": { "module": "shapes:area", "name": "area", "kind": "function" },
            "new_name": "surface"
        }),
    );
    match refused {
        Err(SaiCallError::Operation(error)) => {
            assert_eq!(error.sai_code, "rename.unsupported", "{error:?}")
        }
        other => panic!("a dependency is its authors' to rename {other:?}"),
    }
}

#[test]
fn accepts_inspecting_a_dependencys_function() {
    let (_folder, sai) = workspace();
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "shapes:area", "name": "area", "kind": "function" } }),
    );
    assert_eq!(
        inspected["declaration"]["path"], "shapes:src/area.sr",
        "declared in the dependency's file {inspected}"
    );
}

#[test]
fn accepts_the_references_of_a_dependencys_function_in_the_project() {
    let (_folder, sai) = workspace();
    let offset = APP.find("area(s)").expect("a call");
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/lib.sr", "offset": offset }),
    );
    let paths: Vec<&str> = result["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| reference["range"]["path"].as_str().unwrap())
        .collect();
    assert!(
        paths.iter().filter(|path| **path == "src/lib.sr").count() == 2
            && paths.contains(&"shapes:src/area.sr"),
        "both calls and the declaration {result}"
    );
}

#[test]
fn accepts_an_outline_of_a_dependencys_file() {
    let (_folder, sai) = workspace();
    let outline = call(
        &sai,
        "symbol.outline",
        json!({ "path": "shapes:src/area.sr" }),
    );
    assert_eq!(outline["symbols"][0]["name"], "area", "{outline}");
}
