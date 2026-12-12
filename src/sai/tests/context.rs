use super::*;

const SCHEMA: &str = "/// A square, by its side.
export type Square = { side: i32; }

impl Square = {
  /// Its area.
  let area(this): i32;
}
";

const CODE: &str = "import util(triple);

impl Square = {
  let area(this) { return this.side * this.side; }
}

/// Doubles a number.
export let double(x: i32): i32 {
  print(\"doubling\");
  return x * 2;
}

let main(): i32 { return double(Square { side: 2; }.area()) + triple(1); }
";

const UTIL: &str = "// Triples.
export let triple(x: i32): i32 { return x * 3; }
";

fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write("types/main.srd", SCHEMA);
    project.write("src/main.sr", CODE);
    project.write("src/util.sr", UTIL);
    project
}

fn render(sai: &Sai, params: Value) -> Value {
    call(sai, "context.render", params)
}

/// Each item's `(path, text)`.
fn items(result: &Value) -> Vec<(String, String)> {
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["path"].as_str().unwrap().to_owned(),
                item["text"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn method() -> Value {
    json!({ "module": "main", "name": "Square.area", "kind": "method" })
}

#[test]
fn accepts_a_module_with_each_declaration_in_file_order() {
    let project = project();
    let result = render(&sai(&project), json!({ "module": "main" }));
    assert_eq!(result["format"], "struck", "{result:?}");
    let found = items(&result);
    let starts: Vec<(&str, &str)> = found
        .iter()
        .map(|(path, text)| (path.as_str(), text.lines().next().unwrap_or("")))
        .collect();
    assert_eq!(
        starts,
        vec![
            ("src/main.sr", "import util(triple);"),
            ("src/main.sr", "impl Square = {"),
            ("src/main.sr", "/// Doubles a number."),
            ("src/main.sr", "// @effects(io), computed"),
            ("types/main.srd", "/// A square, by its side."),
            ("types/main.srd", "impl Square = {"),
        ],
        "{result:?}"
    );
}

#[test]
fn accepts_a_signature_shown_above_its_body() {
    let project = project();
    let result = render(&sai(&project), json!({ "module": "main" }));
    let found = items(&result);
    assert_eq!(
        found[1].1,
        "impl Square = {\n  // let area(this): i32;\n  let area(this) { return this.side * this.side; }\n}",
        "{result:?}"
    );
}

#[test]
fn accepts_computed_effects_above_a_function() {
    let project = project();
    let result = render(&sai(&project), json!({ "module": "main" }));
    let found = items(&result);
    assert!(
        found[2].1.starts_with(
            "/// Doubles a number.\n// @effects(io), computed\nexport let double(x: i32): i32 {"
        ),
        "{result:?}"
    );
}

#[test]
fn accepts_a_module_whose_struck_form_parses() {
    let project = project();
    let result = render(&sai(&project), json!({ "module": "main" }));
    let mut files: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (path, text) in items(&result) {
        files.entry(path).or_default().push(text);
    }
    assert_eq!(files.len(), 2, "{result:?}");
    for (path, texts) in files {
        let source = crate::source::SourceFile::new(path.clone(), texts.join("\n\n")).unwrap();
        let parsed = crate::parser::parse(&source);
        assert!(
            parsed.diagnostics.is_empty(),
            "{path} parses {:?}\n{}",
            parsed.diagnostics,
            source.text()
        );
    }
}

#[test]
fn accepts_a_symbol_with_each_of_its_declarations() {
    let project = project();
    let result = render(&sai(&project), json!({ "symbol": method() }));
    assert_eq!(
        items(&result),
        vec![
            (
                "src/main.sr".to_owned(),
                "  // let area(this): i32;\n  let area(this) { return this.side * this.side; }"
                    .to_owned()
            ),
            (
                "types/main.srd".to_owned(),
                "  /// Its area.\n  let area(this): i32;".to_owned()
            ),
        ],
        "{result:?}"
    );
    assert_eq!(
        result["items"][0]["symbols"],
        json!([method()]),
        "{result:?}"
    );
}

#[test]
fn accepts_a_path_with_the_comment_above_a_declaration() {
    let project = project();
    let result = render(&sai(&project), json!({ "path": "src/util.sr" }));
    assert_eq!(
        items(&result),
        vec![("src/util.sr".to_owned(), UTIL.trim_end().to_owned())],
        "{result:?}"
    );
}

#[test]
fn accepts_a_folder_as_a_path() {
    let project = project();
    let result = render(&sai(&project), json!({ "path": "src/" }));
    assert!(
        items(&result)
            .iter()
            .all(|(path, _)| path.starts_with("src/")),
        "{result:?}"
    );
    assert_eq!(items(&result).len(), 5, "{result:?}");
}

#[test]
fn accepts_the_symbols_that_changed_from_a_base() {
    let project = project();
    let result = render(
        &sai(&project),
        json!({
            "base": { "sources": [ {
                "path": "src/util.sr",
                "source": "// Triples.\nexport let triple(x: i32): i32 {\n  print(\"tripling\");\n  return x * 3;\n}\n"
            } ] }
        }),
    );
    assert_eq!(
        items(&result),
        vec![("src/util.sr".to_owned(), UTIL.trim_end().to_owned())],
        "only the changed function {result:?}"
    );
}

#[test]
fn accepts_the_json_form_with_each_symbols_facts() {
    let project = project();
    let result = render(
        &sai(&project),
        json!({ "path": "src/main.sr", "format": "json" }),
    );
    assert_eq!(result["format"], "json", "{result:?}");
    let double = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|item| item["facts"].as_array().unwrap())
        .find(|facts| facts["symbol"]["name"] == "double")
        .unwrap_or_else(|| panic!("double's facts {result:?}"));
    assert_eq!(double["exported"], true, "{double:?}");
    assert_eq!(double["effects"]["names"], json!(["io"]), "{double:?}");
    let struck = render(&sai(&project), json!({ "path": "src/main.sr" }));
    assert!(
        struck["items"][0].get("facts").is_none(),
        "no facts in the Struck form {struck:?}"
    );
}

#[test]
fn accepts_a_struck_form_smaller_than_the_json_form() {
    let project = TempProject::new("sai");
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/benchmarks/dispatch");
    for file in ["types/main.srd", "src/main.sr"] {
        project.write(file, &std::fs::read_to_string(root.join(file)).unwrap());
    }
    let sai = sai(&project);
    let struck = render(&sai, json!({ "module": "main" }));
    let json_form = render(&sai, json!({ "module": "main", "format": "json" }));
    let bytes = |result: &Value| {
        let mut result = result.clone();
        result["meta"] = Value::Null;
        result.to_string().len()
    };
    assert!(
        bytes(&struck) < bytes(&json_form),
        "{} < {}",
        bytes(&struck),
        bytes(&json_form)
    );
}

#[test]
fn accepts_items_cut_by_a_budget_and_continued() {
    let project = project();
    let sai = sai(&project);
    let first = render(
        &sai,
        json!({ "module": "main", "output_budget": { "max_items": 4 } }),
    );
    assert_eq!(first["meta"]["truncated"], true, "{first:?}");
    let token = first["meta"]["continuation"].as_str().unwrap();
    let rest = render(&sai, json!({ "module": "main", "continuation": token }));
    assert_eq!(
        items(&first).len() + items(&rest).len(),
        6,
        "{first:?} {rest:?}"
    );
}

#[test]
fn accepts_the_same_bytes_from_two_runs() {
    let project = project();
    let first = render(&sai(&project), json!({ "module": "main" }));
    let second = render(&sai(&project), json!({ "module": "main" }));
    assert_eq!(first.to_string(), second.to_string(), "deterministic");
}

#[test]
fn rejects_two_queries() {
    let project = project();
    let error = sai(&project)
        .dispatch(
            "context.render",
            json!({ "module": "main", "path": "src/" }),
        )
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}

#[test]
fn rejects_no_query() {
    let project = project();
    let error = sai(&project)
        .dispatch("context.render", json!({}))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}

#[test]
fn rejects_an_unknown_module() {
    let project = project();
    let error = sai(&project)
        .dispatch("context.render", json!({ "module": "nope" }))
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "module.not_found", "{error:?}");
}

#[test]
fn rejects_a_path_with_no_source() {
    let project = project();
    let error = sai(&project)
        .dispatch("context.render", json!({ "path": "src/nope.sr" }))
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "path.not_found", "{error:?}");
}
