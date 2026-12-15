use super::*;

const NOMINAL_TYPES: &str = "type Length = nominal f32;\
     type Stack<T> = nominal Vec<T>;\
     type Tag = nominal Vec<u8>;";

const NOMINAL_SOURCE: &str = "let main(): i32 { let side = Length.from(2.0); return 0; }";

fn inspect(sai: &Sai, name: &str) -> Value {
    call(
        sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": name } }),
    )
}

// 01 §05.07: `type.inspect` gives a nominal type's kind and base, and the
// traits it takes from the base; `Show` is never one of them.
#[test]
fn accepts_inspecting_a_nominal_type_and_its_base() {
    let project = TempProject::with_files("sai-nominal", NOMINAL_TYPES, NOMINAL_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.28.0");
    let length = inspect(&sai, "Length");
    assert_eq!(length["kind"], "nominal", "{length}");
    assert_eq!(length["base"]["kind"], "primitive", "{length}");
    assert_eq!(length["base"]["name"], "f32", "{length}");
    assert_eq!(length["fields"], json!([]), "no fields {length}");
    let stack = inspect(&sai, "Stack");
    assert_eq!(stack["type_parameters"], json!(["T"]), "{stack}");
    assert_eq!(stack["base"]["kind"], "named", "{stack}");
    let tag = inspect(&sai, "Tag");
    let derived = tag["derived_traits"].clone();
    assert_eq!(
        derived,
        json!([
            { "trait": "Clone", "derived": true },
            { "trait": "Eq", "derived": true },
            {
                "trait": "Hash",
                "derived": false,
                "blocked_by": "its base type `core:Vec<u8, core:Global>` has none"
            },
            {
                "trait": "Ord",
                "derived": false,
                "blocked_by": "its base type `core:Vec<u8, core:Global>` has none"
            }
        ]),
        "{tag}"
    );
}

// 01 §05.07: a nominal type has its base's layout.
#[test]
fn accepts_the_layout_of_a_nominal_type_as_its_base() {
    let project = TempProject::with_files("sai-nominal-layout", NOMINAL_TYPES, NOMINAL_SOURCE);
    let sai = sai(&project);
    let length = layout_of(&sai, "Length");
    assert_eq!(length["size"], 4, "{length}");
    assert_eq!(length["alignment"], 4, "{length}");
}

// Before 1.28.0, a nominal type is reported as a record with no base.
#[test]
fn accepts_no_nominal_kind_before_its_version() {
    let project = TempProject::with_files("sai-nominal-old", NOMINAL_TYPES, NOMINAL_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.27.0");
    let length = inspect(&sai, "Length");
    assert_eq!(length["kind"], "record", "{length}");
    assert_eq!(length.get("base"), None, "{length}");
}
