use super::*;

/// A library `geometry` with three modules and a manifest.
fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write(
        "struck.json",
        r#"{
  "name": "geometry",
  "version": "0.2.0",
  "kind": "library",
  "stl": ["alloc"],
  "dependencies": { "units": { "url": "https://github.com/a/units", "version": "1.0.0" } },
  "dev_dependencies": { "checks": { "path": "../checks" } }
}"#,
    );
    project.write(
        "types/shapes.srd",
        "type Square = { side: i32 };\n\
         trait Sized { let size(self): i32; }\n",
    );
    project.write(
        "src/shapes.sr",
        "export let area(square: Square): i32 { return square.side * square.side; }\n\
         let hidden(): i32 { return 0; }\n",
    );
    project.write(
        "src/geo/util.sr",
        "export let double(x: i32): i32 { return x * 2; }\n\
         export let unit: i32 = 1;\n",
    );
    project.write(
        "src/main.sr",
        "import geo:util(double);\nexport let twice(x: i32): i32 { return double(x); }\n",
    );
    project
}

fn describe(sai: &Sai, params: Value) -> Value {
    call(sai, "project.describe", params)
}

fn module<'a>(result: &'a Value, name: &str) -> &'a Value {
    result["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|module| module["module"] == name)
        .unwrap_or_else(|| panic!("module {name} {result:?}"))
}

#[test]
fn accepts_the_package_facts_of_the_manifest() {
    let project = project();
    let older = describe(&sai(&project), json!({}));
    assert_eq!(
        older["package"]["dependencies"],
        json!([ { "name": "units", "requirement": "1.0.0" } ]),
        "before 1.47.0 a dependency is its name and requirement {older:?}"
    );
    let current = sai(&project);
    call(
        &current,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.47.0"] }),
    );
    let result = describe(&current, json!({}));
    assert_eq!(
        result["package"],
        json!({
            "name": "geometry",
            "version": "0.2.0",
            "kind": "library",
            "target": crate::layout::default_target().triple,
            "stl": ["core", "alloc"],
            "dependencies": [ {
                "name": "units",
                "requirement": "1.0.0",
                "url": "https://github.com/a/units",
                "version": "1.0.0"
            } ],
            "dev_dependencies": [ { "name": "checks", "requirement": "../checks", "path": "../checks" } ]
        }),
        "{result:?}"
    );
    assert_eq!(result["entry_points"], json!([]), "a library {result:?}");
}

#[test]
fn accepts_each_module_with_its_files_and_export_counts() {
    let project = project();
    let result = describe(&sai(&project), json!({}));
    let names: Vec<&str> = result["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|module| module["module"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["geo:util", "main", "shapes"],
        "sorted {result:?}"
    );
    assert_eq!(
        module(&result, "shapes"),
        &json!({
            "module": "shapes",
            "files": ["src/shapes.sr", "types/shapes.srd"],
            "types": 1, "functions": 1, "traits": 1, "values": 0
        }),
        "{result:?}"
    );
    let util = module(&result, "geo:util");
    assert_eq!(util["functions"], 1, "{result:?}");
    assert_eq!(util["values"], 1, "{result:?}");
}

#[test]
fn accepts_a_binary_with_its_entry_point() {
    let project = TempProject::with_source(
        "sai",
        "let helper(): i32 { return 1; }\nlet main(): i32 { return helper(); }\n",
    );
    let result = describe(&sai(&project), json!({}));
    assert_eq!(result["package"], Value::Null, "no manifest {result:?}");
    assert_eq!(
        result["entry_points"],
        json!([ { "module": "main", "name": "main", "kind": "function" } ]),
        "{result:?}"
    );
}

#[test]
fn accepts_a_project_with_errors_and_still_describes_its_modules() {
    let project = project();
    project.write(
        "src/shapes.sr",
        "export let area(square: Square): i32 { return nope; }\n",
    );
    let result = describe(&sai(&project), json!({}));
    assert!(
        !result["diagnostics"].as_array().unwrap().is_empty(),
        "the error {result:?}"
    );
    assert_eq!(module(&result, "shapes")["functions"], 1, "{result:?}");
}

#[test]
fn accepts_test_modules_as_modules() {
    let project = project();
    project.write(
        "tests/main.tests.sr",
        "test \"twice\" { assert(twice(2) == 4); }\n",
    );
    let result = describe(&sai(&project), json!({}));
    assert_eq!(
        module(&result, "test:main")["files"],
        json!(["tests/main.tests.sr"]),
        "{result:?}"
    );
}

#[test]
fn accepts_the_same_bytes_from_two_runs() {
    let project = project();
    let first = describe(&sai(&project), json!({}));
    let second = describe(&sai(&project), json!({}));
    assert_eq!(first.to_string(), second.to_string(), "deterministic");
}

#[test]
fn accepts_modules_cut_by_a_budget_and_continued() {
    let project = project();
    let sai = sai(&project);
    let first = describe(&sai, json!({ "output_budget": { "max_items": 2 } }));
    assert_eq!(first["meta"]["truncated"], true, "{first:?}");
    let token = first["meta"]["continuation"].as_str().unwrap();
    let second = describe(&sai, json!({ "continuation": token }));
    let count = |result: &Value| result["modules"].as_array().unwrap().len();
    assert_eq!(count(&first) + count(&second), 3, "{first:?} {second:?}");
}

#[test]
fn rejects_an_unknown_parameter() {
    let project = project();
    let error = sai(&project)
        .dispatch("project.describe", json!({ "verbose": true }))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}

// A dependency's modules are not the project's (05 §14.01.09).
#[test]
fn accepts_a_project_with_a_dependency_and_lists_only_its_own_modules() {
    let folder = TempProject::new("sai-package");
    folder.write(
        "shapes/struck.json",
        r#"{ "name": "shapes", "version": "0.1.0", "kind": "library" }"#,
    );
    folder.write(
        "shapes/src/area.sr",
        "export let area(): i32 { return 1; }\n",
    );
    folder.write(
        "app/struck.json",
        r#"{ "name": "app", "version": "0.1.0", "kind": "library", "dependencies": { "shapes": { "path": "../shapes" } } }"#,
    );
    folder.write(
        "app/src/lib.sr",
        "import shapes:area(area);\nexport let twice(): i32 { return area() * 2; }\n",
    );
    let app = folder.path().join("app");
    let installed = crate::project::packages::commands::install(&app, &folder.path().join("cache"));
    assert!(installed.is_ok(), "{installed:?}");
    let result = describe(&Sai::new(&app), json!({}));
    let modules: Vec<&Value> = result["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["module"])
        .collect();
    assert_eq!(modules, vec!["lib"], "{result:?}");
    assert_eq!(result["diagnostics"], json!([]), "{result:?}");
}
