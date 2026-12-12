use super::*;

const ALIAS_TYPES: &str = "type Fault = | Empty | Bad;\
     type Parsed = Result<(i64, usize), Fault>;\
     type Pair<T> = (T, T);";

const ALIAS_SOURCE: &str = "let first(p: Pair<i32>): i32 { let (a, _) = p; return a; }\
     let main(): i32 { return 0; }";

fn inspect(sai: &Sai, name: &str) -> Value {
    call(
        sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": name } }),
    )
}

// 01 §05.08: `type.inspect` gives an alias's kind and the type it names.
#[test]
fn accepts_inspecting_a_type_alias() {
    let project = TempProject::with_files("sai-alias", ALIAS_TYPES, ALIAS_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.42.0");
    let parsed = inspect(&sai, "Parsed");
    assert_eq!(parsed["kind"], "alias", "{parsed}");
    assert_eq!(parsed["base"]["kind"], "named", "{parsed}");
    assert_eq!(parsed["base"]["name"], "Result", "{parsed}");
    assert_eq!(parsed["fields"], json!([]), "no fields {parsed}");
    let pair = inspect(&sai, "Pair");
    assert_eq!(pair["type_parameters"], json!(["T"]), "{pair}");
    assert_eq!(pair["base"]["kind"], "tuple", "{pair}");
}

// Before 1.42.0, an alias is not a type `type.inspect` knows.
#[test]
fn accepts_no_alias_before_its_version() {
    let project = TempProject::with_files("sai-alias-old", ALIAS_TYPES, ALIAS_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.41.0");
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Parsed" } }),
    ) else {
        panic!("expected type.not_found");
    };
    assert_eq!(error.sai_code, "type.not_found");
}
