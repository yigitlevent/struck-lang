use super::*;

const TYPES: &str = "trait Shape = {\n\
                       let unit(): Self;\n\
                       let area(this): f64;\n\
                       let unitArea(): f64 { return Self.unit().area(); }\n\
                     }\n\
                     type Square = { side: f64; }\n\
                     impl Square = { let double(): Square; when Shape; }\n";

const SOURCE: &str = "impl Square = {\n\
                        let double() { return Self { side: 2.0 }; }\n\
                        when Shape {\n\
                          let unit() { return Self.double(); }\n\
                          let area(this) { return this.side * this.side; }\n\
                        }\n\
                      }\n";

fn target_at(sai: &Sai, path: &str, offset: usize) -> Value {
    call(sai, "symbol.at", json!({ "path": path, "offset": offset }))["target"].clone()
}

// `Self` in an impl is a use of the impl's type (01 §05.04.01).
#[test]
fn accepts_symbol_at_self_in_an_impl() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    for written in ["Self {", "Self.double"] {
        let target = target_at(&sai, "src/main.sr", SOURCE.find(written).unwrap());
        assert!(
            target["kind"] == "type"
                && target["name"] == "Self"
                && target["symbol"]["name"] == "Square",
            "`{written}` names the impl's type {target}"
        );
    }
}

// `Self` in a default body is the trait's `Self` (01 §05.04.01).
#[test]
fn accepts_symbol_at_self_in_a_default_body() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    let target = target_at(&sai, "types/main.srd", TYPES.find("Self.unit").unwrap());
    assert_eq!(target["name"], "Self", "{target}");
}

// A rename of the type leaves `Self` as written: it still names the type.
#[test]
fn accepts_renaming_a_type_that_leaves_self_as_written() {
    let project = temp_project(TYPES, SOURCE);
    let sai = sai(&project);
    sai.dispatch(
        "refactor.rename",
        json!({
            "symbol": { "module": "main", "name": "Square", "kind": "type" },
            "new_name": "Block"
        }),
    )
    .unwrap();
    let code = read(&project, "src/main.sr");
    assert!(
        !code.contains("Square") && code.matches("Self").count() == 2,
        "{code}"
    );
    let checked = call(&sai, "code.check", json!({}));
    assert_eq!(checked["diagnostics"], json!([]), "{checked}");
}
