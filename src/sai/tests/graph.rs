//! `symbol.graph` (05 §13.04 "Symbol graph").

use super::*;

const TYPES: &str = "trait Shape = {\n\
  let area(this): f64;\n\
}\n\
type Circle = { pub r: f64; }\n\
impl Circle = { when Shape; }\n\
type Square = { pub side: f64; }\n\
impl Square = { when Shape; }\n\
type Pair<T> = { pub a: T; pub b: T; }\n\
type Kind = | Small | Big { size: i32 }\n";

const CODE: &str = "import util(helper);\n\
impl Circle = {\n\
  when Shape {\n\
    let area(this) { return this.r * this.r; }\n\
  }\n\
}\n\
impl Square = {\n\
  when Shape {\n\
    let area(this) { return this.side; }\n\
  }\n\
}\n\
let first<T: Copy>(p: Pair<T>): T { return p.a; }\n\
let limit: i32 = 3;\n\
let main(): i32 {\n\
  let c = Circle { r: 1.0 };\n\
  let _ = c.area();\n\
  let x = first(Pair { a: 1; b: 2 });\n\
  let _ = first(Pair { a: true; b: false });\n\
  let k: Kind = Kind.Small;\n\
  return x + helper() + limit;\n\
}\n";

const UTIL: &str = "export let helper(): i32 { return 2; }\n";

fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write("types/main.srd", TYPES);
    project.write("src/main.sr", CODE);
    project.write("src/util.sr", UTIL);
    project
}

fn graph(sai: &Sai, params: Value) -> Value {
    call(sai, "symbol.graph", params)
}

/// A node as a short string: `main:first`, `module util`,
/// `main:first<i32>`.
fn node(value: &Value) -> String {
    match value["node"].as_str().unwrap() {
        "symbol" => format!(
            "{}:{}",
            value["symbol"]["module"].as_str().unwrap(),
            value["symbol"]["name"].as_str().unwrap()
        ),
        "module" => format!("module {}", value["module"].as_str().unwrap()),
        "instantiation" => format!(
            "{}:{}",
            value["generic"]["module"].as_str().unwrap(),
            value["written"].as_str().unwrap()
        ),
        "test" => format!("test {}", value["name"].as_str().unwrap()),
        other => panic!("a node kind {other}"),
    }
}

/// Each edge as `(from, kind, to)`.
fn edges(result: &Value) -> Vec<(String, String, String)> {
    result["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|edge| {
            (
                node(&edge["from"]),
                edge["kind"].as_str().unwrap().to_owned(),
                node(&edge["to"]),
            )
        })
        .collect()
}

fn has(result: &Value, from: &str, kind: &str, to: &str) -> bool {
    edges(result)
        .iter()
        .any(|edge| edge.0 == from && edge.1 == kind && edge.2 == to)
}

fn symbol(name: &str, kind: &str) -> Value {
    json!({ "module": "main", "name": name, "kind": kind })
}

#[test]
fn accepts_a_project_that_checks() {
    let project = project();
    let result = call(&sai(&project), "code.check", json!({}));
    assert_eq!(result["diagnostics"], json!([]), "{result}");
}

#[test]
fn accepts_call_edges() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("main", "function") }),
    );
    assert!(has(&result, "main:main", "call", "main:first"), "{result}");
    assert!(has(&result, "main:main", "call", "util:helper"), "{result}");
    assert!(
        has(&result, "main:main", "call", "main:Circle.area"),
        "a method call {result}"
    );
}

#[test]
fn accepts_value_edges() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("main", "function") }),
    );
    assert!(has(&result, "main:main", "value", "main:limit"), "{result}");
}

#[test]
fn accepts_type_use_edges() {
    let project = project();
    let sai = sai(&project);
    let main = graph(&sai, json!({ "symbol": symbol("main", "function") }));
    assert!(has(&main, "main:main", "type_use", "main:Circle"), "{main}");
    let first = graph(&sai, json!({ "symbol": symbol("first", "function") }));
    assert!(
        has(&first, "main:first", "type_use", "main:Pair"),
        "{first}"
    );
}

#[test]
fn accepts_field_edges_with_the_field_named() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("first", "function") }),
    );
    let field = result["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|edge| edge["kind"] == "field")
        .unwrap_or_else(|| panic!("a field edge {result}"));
    assert_eq!(node(&field["to"]), "main:Pair", "{result}");
    assert_eq!(field["label"], "a", "{result}");
}

#[test]
fn accepts_variant_edges() {
    let project = project();
    let sai = sai(&project);
    let kind = graph(&sai, json!({ "symbol": symbol("Kind", "type") }));
    assert!(
        has(&kind, "main:Kind", "variant", "main:Kind.Small"),
        "{kind}"
    );
    assert!(
        has(&kind, "main:Kind", "variant", "main:Kind.Big"),
        "{kind}"
    );
    let main = graph(&sai, json!({ "symbol": symbol("main", "function") }));
    assert!(
        has(&main, "main:main", "variant", "main:Kind.Small"),
        "{main}"
    );
}

#[test]
fn accepts_the_implementors_of_a_trait() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("Shape", "trait"), "edges": ["implements"], "direction": "in" }),
    );
    assert_eq!(
        edges(&result),
        vec![
            (
                "main:Circle".to_owned(),
                "implements".to_owned(),
                "main:Shape".to_owned()
            ),
            (
                "main:Square".to_owned(),
                "implements".to_owned(),
                "main:Shape".to_owned()
            ),
        ],
        "{result}"
    );
}

#[test]
fn accepts_the_instantiations_of_a_generic() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("first", "function"), "edges": ["instantiation"] }),
    );
    assert_eq!(
        edges(&result),
        vec![
            (
                "main:first".to_owned(),
                "instantiation".to_owned(),
                "main:first<bool>".to_owned()
            ),
            (
                "main:first".to_owned(),
                "instantiation".to_owned(),
                "main:first<i32>".to_owned()
            ),
        ],
        "{result}"
    );
}

#[test]
fn accepts_import_edges() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "module": "main", "edges": ["import"] }),
    );
    assert_eq!(
        edges(&result),
        vec![(
            "module main".to_owned(),
            "import".to_owned(),
            "module util".to_owned()
        )],
        "{result}"
    );
}

#[test]
fn accepts_a_depth_that_follows_edges_further() {
    let project = project();
    let sai = sai(&project);
    let one = graph(
        &sai,
        json!({ "symbol": symbol("main", "function"), "direction": "out", "edges": ["call", "field"] }),
    );
    assert!(!has(&one, "main:first", "field", "main:Pair"), "{one}");
    let two = graph(
        &sai,
        json!({ "symbol": symbol("main", "function"), "direction": "out", "depth": 2,
                "edges": ["call", "field"] }),
    );
    assert!(has(&two, "main:first", "field", "main:Pair"), "{two}");
}

#[test]
fn accepts_a_filter_on_edge_kinds() {
    let project = project();
    let result = graph(
        &sai(&project),
        json!({ "symbol": symbol("main", "function"), "edges": ["value"] }),
    );
    assert!(
        edges(&result).iter().all(|edge| edge.1 == "value"),
        "{result}"
    );
    assert!(!edges(&result).is_empty(), "{result}");
}

#[test]
fn accepts_a_whole_project_query_as_a_summary_with_a_continuation() {
    let project = project();
    let sai = sai(&project);
    let whole = graph(&sai, json!({}));
    let total = whole["summary"]["edges"].as_u64().unwrap();
    assert_eq!(
        total as usize,
        whole["edges"].as_array().unwrap().len(),
        "{whole}"
    );
    let first = graph(&sai, json!({ "output_budget": { "max_items": 3 } }));
    assert_eq!(first["meta"]["truncated"], true, "{first}");
    assert_eq!(
        first["summary"], whole["summary"],
        "the summary is whole {first}"
    );
    let mut seen = first["edges"].as_array().unwrap().len();
    let mut token = first["meta"]["continuation"].as_str().map(str::to_owned);
    while let Some(next) = token {
        let page = graph(
            &sai,
            json!({ "output_budget": { "max_items": 3 }, "continuation": next }),
        );
        seen += page["edges"].as_array().unwrap().len();
        token = page["meta"]["continuation"].as_str().map(str::to_owned);
    }
    assert_eq!(seen as u64, total, "every edge once");
}

#[test]
fn accepts_the_same_bytes_from_two_runs() {
    let project = project();
    let first = graph(&sai(&project), json!({}));
    let second = graph(&sai(&project), json!({}));
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap(),
        "deterministic"
    );
}

#[test]
fn rejects_a_symbol_and_a_module_together() {
    let project = project();
    let error = sai(&project)
        .dispatch(
            "symbol.graph",
            json!({ "symbol": symbol("main", "function"), "module": "main" }),
        )
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}

#[test]
fn rejects_an_unknown_symbol() {
    let project = project();
    let error = sai(&project)
        .dispatch(
            "symbol.graph",
            json!({ "symbol": symbol("nothing", "function") }),
        )
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "symbol.not_found", "{error:?}");
}

/// The graph of the check-time project against its check (04 §11.01
/// "Check time"): `cargo test --release --lib prints_graph_time --
/// --ignored --nocapture`.
#[test]
#[ignore = "a timing, not a check"]
fn prints_graph_time_against_check_time() {
    let modules = std::env::var("STRUCK_CHECK_MODULES")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(25);
    let project = crate::driver::tests::sized_project("graph-timed", modules);
    let sai = sai(&project);
    let started = std::time::Instant::now();
    call(&sai, "code.check", json!({}));
    let check = started.elapsed();
    let started = std::time::Instant::now();
    let whole = graph(&sai, json!({ "output_budget": { "max_items": 2000 } }));
    let graph_time = started.elapsed();
    println!(
        "check {check:?}, graph after it {graph_time:?}, {} edges",
        whole["summary"]["edges"]
    );
}
