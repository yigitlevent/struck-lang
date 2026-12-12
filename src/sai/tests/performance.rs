//! `performance.inspect` (04 §11.04).

use super::*;

const TYPES: &str = "@dyn trait Shape = { let area(this): i32; }\n\
     type Square = { side: i32; }\n\
     impl Square = { when Shape; }\n";
const SOURCE: &str =
    "impl Square = { when Shape { let area(this) { return this.side * this.side; } } }\n\
     @effects(alloc) let main(): i32 {\n\
       let b = Box.new(5);\n\
       let square = Square { side: 3; };\n\
       let shape: View<dyn Shape> = square;\n\
       return b + shape.area() + helper();\n\
     }\n\
     let helper(): i32 { return 1; }\n";

fn inspect(sai: &Sai, params: Value) -> Value {
    call(sai, "performance.inspect", params)
}

fn kinds(section: &Value) -> Vec<String> {
    section
        .as_array()
        .unwrap()
        .iter()
        .map(|fact| fact["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn accepts_the_sections_of_a_small_program_at_each_level() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    for level in ["-O0", "-O2"] {
        let report = inspect(&sai, json!({ "level": level }));
        assert_eq!(report["entry"], "main", "{report}");
        assert_eq!(report["level"], level, "{report}");
        assert_eq!(report["diagnostics"], json!([]), "{report}");
        let guaranteed = kinds(&report["guaranteed"]);
        // At -O2 the box of `b` is elided, so its allocation is gone.
        assert_eq!(
            guaranteed.iter().any(|kind| kind == "allocation"),
            level == "-O0",
            "{report}"
        );
        assert!(
            guaranteed.iter().any(|kind| kind == "dynamic call"),
            "{report}"
        );
        for section in ["estimates", "optimizer", "unavailable"] {
            assert!(report[section].is_array(), "{section} {report}");
        }
    }
}

#[test]
fn accepts_the_facts_of_one_function() {
    let project = temp_project(TYPES, SOURCE);
    let report = inspect(&sai(&project), json!({ "function": "main" }));
    for section in ["guaranteed", "estimates", "optimizer"] {
        for fact in report[section].as_array().unwrap() {
            assert_eq!(fact["function"], "_S.main.main", "{section} {report}");
        }
    }
    assert!(
        !report["guaranteed"].as_array().unwrap().is_empty(),
        "{report}"
    );
}

#[test]
fn accepts_a_project_with_errors_as_its_diagnostics() {
    let project = temp_project(TYPES, "let main(): i32 { return true; }\n");
    let report = inspect(&sai(&project), json!({}));
    let codes = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(!codes.is_empty(), "{report}");
    assert_eq!(report["guaranteed"], json!([]), "{report}");
}

#[test]
fn rejects_an_entry_that_is_not_there() {
    let project = temp_project(TYPES, SOURCE);
    let error = sai(&project)
        .dispatch("performance.inspect", json!({ "entry": "nowhere" }))
        .unwrap_err();
    let SaiCallError::Operation(error) = error else {
        panic!("an operation error {error:?}");
    };
    assert_eq!(error.sai_code, "build.failed", "{error:?}");
    assert!(error.details["message"].is_string(), "{error:?}");
}

#[test]
fn rejects_an_unknown_level() {
    let project = temp_project(TYPES, SOURCE);
    let error = sai(&project)
        .dispatch("performance.inspect", json!({ "level": "-O3" }))
        .unwrap_err();
    assert!(matches!(error, SaiCallError::InvalidParams(_)), "{error:?}");
}
