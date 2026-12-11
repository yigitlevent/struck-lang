use super::*;

/// Two modules, `main` and `geo`, each declaring a `Circle`.
fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write(
        "types/main.srd",
        "type Circle = { radius: f64; }\n\
         impl Circle = { let area(this): f64; }\n",
    );
    project.write(
        "src/main.sr",
        "impl Circle = { let area(this) { return this.radius; } }\n\
         let circleArea(r: f64): f64 { return r; }\n\
         let makeCircle(): Circle { return Circle { radius: 1.0 }; }\n\
         let main(): i32 { return 0; }\n",
    );
    project.write("types/geo.srd", "type Circle = { r: f64; }\n");
    project
}

fn search(sai: &Sai, query: &str, limit: Option<u32>) -> Value {
    let mut params = json!({ "query": query });
    if let Some(limit) = limit {
        params["limit"] = json!(limit);
    }
    call(sai, "symbol.search", params)
}

fn found(result: &Value) -> Vec<(String, String)> {
    result["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| {
            (
                symbol["name"].as_str().unwrap().to_owned(),
                symbol["range"]["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

// The exact name first, then a prefix, then the rest; each group by name,
// then by path (04 §11.03.15).
#[test]
fn accepts_search_ranked_exact_then_prefix_then_the_rest() {
    let project = project();
    let sai = sai(&project);
    let result = search(&sai, "circle", None);
    let names = found(&result);
    assert_eq!(
        names,
        [
            ("Circle", "types/geo.srd"),
            ("Circle", "types/main.srd"),
            ("circleArea", "src/main.sr"),
            ("makeCircle", "src/main.sr"),
        ]
        .map(|(name, path)| (name.to_owned(), path.to_owned())),
        "{result}"
    );
    assert_eq!(result["meta"]["truncated"], false, "{result}");
    // Two runs give the same bytes.
    assert_eq!(result, search(&sai, "circle", None));
}

// The query's letters match in order, case ignored, and a method names its
// impl's type as its container.
#[test]
fn accepts_search_of_letters_in_order() {
    let project = project();
    let sai = sai(&project);
    let result = search(&sai, "AR", None);
    let symbols = result["symbols"].as_array().unwrap();
    let area = symbols
        .iter()
        .find(|symbol| symbol["name"] == "area")
        .unwrap_or_else(|| panic!("`area` matches `AR` {result}"));
    assert!(
        area["kind"] == "method" && area["container"] == "Circle",
        "{area}"
    );
    assert!(
        symbols.iter().any(|symbol| symbol["name"] == "circleArea"),
        "`circleArea` has `a` then `r` {result}"
    );
    assert!(
        symbols.iter().all(|symbol| symbol["name"] != "main"),
        "`main` has no `r` {result}"
    );
}

// The prelude's declarations are searched after the project's.
#[test]
fn accepts_search_of_a_prelude_name() {
    let project = project();
    let sai = sai(&project);
    let result = search(&sai, "Vec", None);
    let first = &result["symbols"][0];
    assert!(
        first["name"] == "Vec"
            && first["kind"] == "type"
            && first["range"]["path"]
                .as_str()
                .unwrap()
                .starts_with("<core>/"),
        "{result}"
    );
}

#[test]
fn accepts_search_bounded_by_its_limit() {
    let project = project();
    let sai = sai(&project);
    let result = search(&sai, "circle", Some(2));
    assert_eq!(found(&result).len(), 2, "{result}");
    assert_eq!(result["meta"]["truncated"], true, "{result}");
}

#[test]
fn accepts_an_empty_search_giving_nothing() {
    let project = project();
    let sai = sai(&project);
    let result = search(&sai, "", None);
    assert_eq!(result["symbols"], json!([]), "{result}");
    assert_eq!(result["meta"]["truncated"], false, "{result}");
}
