use super::*;

/// `Shape` with three impls in `main`, one of them generic, and one in
/// `geo`; only `Circle` writes the default `twice`.
const MAIN_TYPES: &str = "trait Shape = {\n\
  let area(this): f64;\n\
  let twice(this): f64 { return this.area() * 2.0; }\n\
}\n\
type Circle = { r: f64; }\n\
impl Circle = { when Shape; }\n\
type Square = { side: f64; }\n\
impl Square = { when Shape; }\n\
type Pair<T> = { a: T; b: T; }\n\
impl<T: Copy> Pair<T> = { when Shape; }\n\
";
const MAIN_CODE: &str = "impl Circle = {\n\
  when Shape {\n\
    let area(this) { return this.r * this.r * 3.0; }\n\
    let twice(this) { return this.area() + this.area(); }\n\
  }\n\
}\n\
impl Square = {\n\
  when Shape {\n\
    let area(this) { return this.side * this.side; }\n\
  }\n\
}\n\
impl<T: Copy> Pair<T> = {\n\
  when Shape {\n\
    let area(this) { return 1.0; }\n\
  }\n\
}\n\
let main(): i32 { return 0; }\n\
";
const GEO_TYPES: &str = "type Hexagon = { side: f64; }\n\
impl Hexagon = { when Shape; }\n\
";
const GEO_CODE: &str = "impl Hexagon = {\n\
  when Shape {\n\
    let area(this) { return this.side * 2.6; }\n\
  }\n\
}\n\
";

fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write("types/main.srd", MAIN_TYPES);
    project.write("src/main.sr", MAIN_CODE);
    project.write("types/geo.srd", GEO_TYPES);
    project.write("src/geo.sr", GEO_CODE);
    project
}

fn implementations(sai: &Sai, name: &str, kind: &str) -> Value {
    call(
        sai,
        "symbol.implementations",
        json!({ "symbol": { "module": "main", "name": name, "kind": kind } }),
    )
}

/// Each implementation as (its type, the text at its range, its path,
/// whether it is inherited).
fn listed(project: &TempProject, result: &Value) -> Vec<(String, String, String, bool)> {
    result["implementations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|found| {
            let path = found["range"]["path"].as_str().unwrap().to_owned();
            let text = read(project, &path);
            let start = found["range"]["start_byte"].as_u64().unwrap() as usize;
            let end = found["range"]["end_byte"].as_u64().unwrap() as usize;
            (
                found["type"].as_str().unwrap().to_owned(),
                text[start..end].to_owned(),
                path,
                found["inherited"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn owned(rows: &[(&str, &str, &str, bool)]) -> Vec<(String, String, String, bool)> {
    rows.iter()
        .map(|(ty, text, path, inherited)| {
            (
                ty.to_string(),
                text.to_string(),
                path.to_string(),
                *inherited,
            )
        })
        .collect()
}

// A trait's impls, each at the trait its `.srd` section names, by path and
// position (04 §11.03.15).
#[test]
fn accepts_the_impls_of_a_trait_in_two_modules() {
    let project = project();
    let sai = sai(&project);
    let result = implementations(&sai, "Shape", "trait");
    assert_eq!(
        listed(&project, &result),
        owned(&[
            ("Hexagon", "Shape", "types/geo.srd", false),
            ("Circle", "Shape", "types/main.srd", false),
            ("Square", "Shape", "types/main.srd", false),
            ("Pair<T>", "Shape", "types/main.srd", false),
        ]),
        "{result}"
    );
}

// A trait's method: the method in each impl that writes it, and the impl
// itself where it inherits the default.
#[test]
fn accepts_a_method_written_in_one_impl_and_inherited_in_others() {
    let project = project();
    let sai = sai(&project);
    let result = implementations(&sai, "Shape.twice", "method");
    assert_eq!(
        listed(&project, &result),
        owned(&[
            ("Circle", "twice", "src/main.sr", false),
            ("Hexagon", "Shape", "types/geo.srd", true),
            ("Square", "Shape", "types/main.srd", true),
            ("Pair<T>", "Shape", "types/main.srd", true),
        ]),
        "{result}"
    );
    let result = implementations(&sai, "Shape.area", "method");
    assert_eq!(
        listed(&project, &result),
        owned(&[
            ("Hexagon", "area", "src/geo.sr", false),
            ("Circle", "area", "src/main.sr", false),
            ("Square", "area", "src/main.sr", false),
            ("Pair<T>", "area", "src/main.sr", false),
        ]),
        "{result}"
    );
}

// Anything but a trait or a trait's method has no implementations.
#[test]
fn accepts_no_implementations_of_a_type_or_its_method() {
    let project = project();
    let sai = sai(&project);
    for (name, kind) in [
        ("Circle", "type"),
        ("Circle.area", "method"),
        ("Shape.perimeter", "method"),
        ("Missing", "trait"),
    ] {
        let result = implementations(&sai, name, kind);
        assert_eq!(result["implementations"], json!([]), "{name}: {result}");
    }
}

// `symbol.at` on a trait's method gives the trait's method, which
// `symbol.implementations` takes (04 §11.03.15).
#[test]
fn accepts_symbol_at_a_trait_method() {
    let project = project();
    let sai = sai(&project);
    for word in ["area", "twice"] {
        let at = call(
            &sai,
            "symbol.at",
            json!({ "path": "types/main.srd", "offset": MAIN_TYPES.find(word).unwrap() }),
        );
        let target = &at["target"];
        assert!(
            target["kind"] == "method"
                && target["symbol"]
                    == json!({ "module": "main", "name": format!("Shape.{word}"), "kind": "method" }),
            "{word}: {at}"
        );
    }
}
