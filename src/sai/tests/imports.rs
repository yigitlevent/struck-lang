use super::*;

/// `main` imports `shapes`, which imports `geo:util`.
fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write(
        "src/geo/util.sr",
        "export let double(x: i32): i32 { return x * 2; }\n\
         export let triple(x: i32): i32 { return x * 3; }\n\
         let hidden(): i32 { return 0; }\n",
    );
    project.write(
        "src/shapes.sr",
        "import geo:util(double, triple as thrice);\n\
         export let area(x: i32): i32 { return double(x) + thrice(x); }\n",
    );
    project.write(
        "src/main.sr",
        "import shapes(area);\n\
         let main(): i32 { return area(2); }\n",
    );
    project
}

fn imports(sai: &Sai, params: Value) -> Value {
    call(sai, "module.imports", params)
}

/// The text a range covers.
fn text_at(project: &TempProject, range: &Value) -> String {
    let text = read(project, range["path"].as_str().unwrap());
    let start = range["start_byte"].as_u64().unwrap() as usize;
    let end = range["end_byte"].as_u64().unwrap() as usize;
    text[start..end].to_owned()
}

/// Each `(module, depth)` of one of the result's lists.
fn modules(result: &Value, list: &str) -> Vec<(String, u64)> {
    result[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["module"].as_str().unwrap().to_owned(),
                entry["depth"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn accepts_the_direct_imports_of_a_module_with_the_names_taken() {
    let project = project();
    let result = imports(&sai(&project), json!({ "module": "shapes" }));
    let imported = result["imports"].as_array().unwrap();
    assert_eq!(imported.len(), 1, "one import {result:?}");
    assert_eq!(imported[0]["module"], "geo:util", "{result:?}");
    let names = imported[0]["names"].as_array().unwrap();
    let taken = names
        .iter()
        .map(|name| {
            (
                name["name"].as_str().unwrap().to_owned(),
                name["alias"].as_str().map(str::to_owned),
                text_at(&project, &name["range"]),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        taken,
        vec![
            ("double".to_owned(), None, "double".to_owned()),
            (
                "triple".to_owned(),
                Some("thrice".to_owned()),
                "triple as thrice".to_owned()
            ),
        ],
        "names and their ranges {result:?}"
    );
    assert!(
        text_at(&project, &imported[0]["range"]).starts_with("import geo:util"),
        "the import's range {result:?}"
    );
}

#[test]
fn accepts_the_exports_of_a_module() {
    let project = project();
    let result = imports(&sai(&project), json!({ "module": "geo:util" }));
    let exports = result["exports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(exports, vec!["double", "triple"], "{result:?}");
    assert_eq!(result["exports"][0]["kind"], "function", "{result:?}");
}

#[test]
fn accepts_the_transitive_dependents_and_imports() {
    let project = project();
    let sai = sai(&project);
    let util = imports(&sai, json!({ "module": "geo:util" }));
    assert_eq!(
        modules(&util, "dependents"),
        vec![("shapes".to_owned(), 1), ("main".to_owned(), 2)],
        "{util:?}"
    );
    let main = imports(&sai, json!({ "module": "main" }));
    assert_eq!(
        modules(&main, "reaches"),
        vec![("shapes".to_owned(), 1), ("geo:util".to_owned(), 2)],
        "{main:?}"
    );
}

#[test]
fn accepts_a_depth_that_stops_the_closure() {
    let project = project();
    let result = imports(&sai(&project), json!({ "module": "geo:util", "depth": 1 }));
    assert_eq!(
        modules(&result, "dependents"),
        vec![("shapes".to_owned(), 1)],
        "{result:?}"
    );
}

#[test]
fn accepts_a_cycle_of_imports_listing_each_module_once() {
    let project = TempProject::new("sai");
    project.write(
        "src/a.sr",
        "import b(fromB);\nexport let fromA(): i32 { return 1; }\nlet useB(): i32 { return fromB(); }\n",
    );
    project.write(
        "src/b.sr",
        "import a(fromA);\nexport let fromB(): i32 { return fromA(); }\n",
    );
    let result = imports(&sai(&project), json!({ "module": "a" }));
    assert_eq!(
        modules(&result, "reaches"),
        vec![("b".to_owned(), 1)],
        "{result:?}"
    );
    assert_eq!(
        modules(&result, "dependents"),
        vec![("b".to_owned(), 1)],
        "{result:?}"
    );
}

#[test]
fn rejects_an_unknown_module() {
    let project = project();
    let error = sai(&project)
        .dispatch("module.imports", json!({ "module": "nowhere" }))
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "module.not_found", "{error:?}");
}

#[test]
fn rejects_unknown_parameters() {
    let project = project();
    let error = sai(&project)
        .dispatch("module.imports", json!({ "module": "main", "extra": 1 }))
        .unwrap_err();
    assert!(
        matches!(error, SaiCallError::InvalidParams(_)),
        "unknown fields are rejected {error:?}"
    );
}

#[test]
fn accepts_a_result_cut_at_its_budget_and_continued() {
    let project = project();
    let sai = sai(&project);
    let first = imports(
        &sai,
        json!({ "module": "geo:util", "output_budget": { "max_items": 1 } }),
    );
    assert_eq!(first["meta"]["truncated"], true, "{first:?}");
    let token = first["meta"]["continuation"].as_str().unwrap().to_owned();
    let rest = imports(&sai, json!({ "module": "geo:util", "continuation": token }));
    assert_eq!(rest["meta"]["truncated"], false, "{rest:?}");
    let count = |result: &Value| {
        ["imports", "exports", "dependents", "reaches"]
            .iter()
            .map(|list| result[*list].as_array().unwrap().len())
            .sum::<usize>()
    };
    let whole = imports(&sai, json!({ "module": "geo:util" }));
    assert_eq!(count(&first) + count(&rest), count(&whole), "{rest:?}");
}

#[test]
fn accepts_the_same_bytes_from_two_runs() {
    let project = project();
    let sai = sai(&project);
    let first = imports(&sai, json!({ "module": "shapes" }));
    let second = imports(&sai, json!({ "module": "shapes" }));
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap(),
        "deterministic"
    );
}
