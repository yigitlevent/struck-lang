//! `change.analyze`'s impact: what depends on each changed symbol
//! (05 §13.07 "Impact").

use super::*;

const SHAPES: &str = "export let origin(): Point { return Point { x: 0; y: 0; }; }\n\
     export let norm(p: Point): i32 { return p.x + p.y; }\n";
const MAIN: &str = "import shapes(origin, norm);\n\
     let main(): i32 { return twice(); }\n\
     let twice(): i32 { return norm(origin()) * 2; }\n";

/// `main` calls `twice`, which calls `shapes`' `norm` and `origin`, which
/// use the type `Point`; a test calls `twice`.
fn project() -> TempProject {
    let project = TempProject::new("sai-impact");
    project.write("types/shapes.srd", "type Point = { x: i32; y: i32; }\n");
    project.write("src/shapes.sr", SHAPES);
    project.write("src/main.sr", MAIN);
    project.write(
        "tests/main.tests.sr",
        "test \"twice\" {\n    assert(twice() == 0);\n}\n",
    );
    project
}

fn symbol(module: &str, name: &str, kind: &str) -> Value {
    json!({ "module": module, "name": name, "kind": kind })
}

/// The impact of `symbol` in `result`.
fn impact_of<'r>(result: &'r Value, name: &str) -> &'r Value {
    result["impact"]
        .as_array()
        .unwrap()
        .iter()
        .find(|impact| impact["symbol"]["name"] == name)
        .unwrap_or_else(|| panic!("the impact of {name} {result}"))
}

fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn accepts_the_call_sites_of_a_changed_function() {
    let project = project();
    let sai = sai(&project);
    let result = call(
        &sai,
        "change.analyze",
        json!({ "base": { "sources": [
            { "path": "src/shapes.sr", "source": SHAPES.replace("export let norm", "let norm") }
        ] } }),
    );
    let impact = impact_of(&result, "norm");
    let sites = impact["call_sites"].as_array().unwrap();
    assert_eq!(sites.len(), 1, "{result}");
    assert_eq!(sites[0]["path"], "src/main.sr", "{result}");
    let start = sites[0]["start_byte"].as_u64().unwrap();
    assert_eq!(
        &MAIN[start as usize..sites[0]["end_byte"].as_u64().unwrap() as usize],
        "norm",
        "{result}"
    );
    // Each call site is one `symbol.references` finds.
    let references = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": start }),
    );
    assert!(
        references["references"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reference| reference["range"] == sites[0]),
        "{references}"
    );
    let symbols = names(&impact["symbols"]);
    assert!(symbols.contains(&"twice".to_owned()), "{result}");
    assert!(symbols.contains(&"main".to_owned()), "{result}");
}

#[test]
fn accepts_the_modules_reached_through_a_type() {
    let project = project();
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({ "symbols": [symbol("shapes", "Point", "type")] }),
    );
    let impact = impact_of(&result, "Point");
    assert_eq!(
        impact["modules"],
        json!(["main", "shapes", "test:main"]),
        "{result}"
    );
    assert_eq!(names(&impact["interfaces"]), ["norm", "origin"], "{result}");
}

#[test]
fn accepts_the_tests_that_reach_a_changed_function() {
    let project = project();
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({ "symbols": [symbol("shapes", "norm", "function")] }),
    );
    let impact = impact_of(&result, "norm");
    assert_eq!(
        impact["tests"],
        json!([{ "module": "test:main", "name": "twice" }]),
        "{result}"
    );
}

#[test]
fn accepts_impact_without_a_base() {
    let project = project();
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({ "symbols": [symbol("main", "twice", "function")] }),
    );
    assert_eq!(result["changes"], json!([]), "{result}");
    let impact = impact_of(&result, "twice");
    assert_eq!(names(&impact["symbols"]), ["main"], "{result}");
    assert_eq!(impact["interfaces"], json!([]), "{result}");
}

#[test]
fn accepts_the_instantiations_of_a_generic_function() {
    let project = temp_project(
        "",
        "let first<T>(a: T, b: T): T { return a; }\n\
         let main(): i32 { return first(1, 2); }\n",
    );
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({ "symbols": [symbol("main", "first", "function")] }),
    );
    let impact = impact_of(&result, "first");
    assert_eq!(impact["instantiations"], json!(["first<i32>"]), "{result}");
}

#[test]
fn accepts_bounded_impact_with_a_continuation() {
    let project = project();
    let result = call(
        &sai(&project),
        "change.analyze",
        json!({
            "symbols": [symbol("shapes", "norm", "function"), symbol("shapes", "Point", "type")],
            "output_budget": { "max_items": 1 }
        }),
    );
    assert_eq!(result["impact"].as_array().unwrap().len(), 1, "{result}");
    assert!(result["meta"]["continuation"].is_string(), "{result}");
}

#[test]
fn rejects_neither_a_base_nor_symbols() {
    let project = project();
    let error = sai(&project)
        .dispatch("change.analyze", json!({}))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}

#[test]
fn rejects_an_unknown_symbol() {
    let project = project();
    let error = sai(&project)
        .dispatch(
            "change.analyze",
            json!({ "symbols": [symbol("main", "nowhere", "function")] }),
        )
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "symbol.not_found", "{error:?}");
}

#[test]
fn accepts_only_call_sites_that_symbol_references_finds() {
    let project = project();
    let sai = sai(&project);
    let result = call(
        &sai,
        "change.analyze",
        json!({ "symbols": [
            symbol("shapes", "Point", "type"),
            symbol("shapes", "norm", "function"),
            symbol("shapes", "origin", "function"),
            symbol("main", "twice", "function")
        ] }),
    );
    for impact in result["impact"].as_array().unwrap() {
        for site in impact["call_sites"].as_array().unwrap() {
            let references = call(
                &sai,
                "symbol.references",
                json!({ "path": site["path"], "offset": site["start_byte"] }),
            );
            assert!(
                references["target"]["symbol"] == impact["symbol"]
                    && references["references"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|reference| reference["range"] == *site),
                "{site} {references}"
            );
        }
    }
}
