//! 06 §15.08 "Pipeline-directed names": tools see the function a short
//! stage calls.

use super::*;

const TYPES: &str = "type Meter = { value: i32; }\n\
    impl Meter = {\n\
      let make(value: i32): Meter;\n\
      let add(this, more: i32): Meter;\n\
    }\n";

const SOURCE: &str = "impl Meter = {\n\
      let make(value: i32): Meter { return Meter { value: value }; }\n\
      let add(this, more: i32): Meter { return Meter { value: this.value + more }; }\n\
    }\n\
    let main(): i32 {\n\
      let m = Meter.make(1) |> add(2) |> Meter.add(3);\n\
      let mut numbers: Vec<i32> = Vec.new();\n\
      numbers |> push(mut $, m.value);\n\
      return numbers |> sum;\n\
    }\n";

fn at(sai: &Sai, needle: &str) -> Value {
    let offset = SOURCE.find(needle).expect("needle");
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )["target"]
        .clone()
}

#[test]
fn accepts_hover_on_a_short_stage_as_the_function_it_calls() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let sum = at(&sai, "sum;");
    assert_eq!(
        sum["symbol"],
        json!({ "module": "core", "name": "Vec.sum", "kind": "method" }),
        "{sum}"
    );
    let add = at(&sai, "add(2)");
    assert_eq!(
        add["symbol"],
        json!({ "module": "main", "name": "Meter.add", "kind": "method" }),
        "{add}"
    );
    assert_eq!(range_text(TYPES, SOURCE, &add["range"]), "add", "{add}");
}

#[test]
fn accepts_references_that_find_the_short_stage() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let offset = SOURCE.find("Meter.add(3)").expect("needle") + "Meter.".len();
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let uses: Vec<(&str, &str)> = result["references"]
        .as_array()
        .expect("references")
        .iter()
        .filter(|reference| reference["declaration"] == json!(false))
        .map(|reference| {
            let range = &reference["range"];
            (
                range["path"].as_str().unwrap(),
                range_text(TYPES, SOURCE, range),
            )
        })
        .collect();
    assert_eq!(
        uses,
        [("src/main.sr", "add"), ("src/main.sr", "add")],
        "the short stage and the qualified one: {result}"
    );
}

#[test]
fn accepts_inspecting_the_method_call_of_a_short_stage() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "main", "kind": "function" } }),
    );
    let calls = inspected["method_calls"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let names: Vec<(&str, &str)> = calls
        .iter()
        .map(|call| {
            (
                call["name"].as_str().unwrap(),
                range_text(TYPES, SOURCE, &call["range"]),
            )
        })
        .collect();
    assert!(
        names.contains(&("add", "add")),
        "the short stage is a method call at its name: {inspected}"
    );
}
