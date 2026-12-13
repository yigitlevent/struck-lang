use super::*;

#[test]
fn accepts_resolving_and_inspects_symbols_and_types_from_the_shared_model() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let resolved = call(
        &sai,
        "symbol.resolve",
        json!({ "module": "main", "name": "add" }),
    );
    assert_eq!(resolved["symbol"]["kind"], "function");
    assert_eq!(resolved["symbol"]["module"], "main");
    assert_eq!(resolved["declaration"]["path"], "src/main.sr");
    assert_eq!(resolved["meta"]["truncated"], false);

    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "add", "kind": "function" }
        }),
    );
    assert_eq!(inspected["type"]["kind"], "function");
    assert_eq!(
        inspected["signature"]["parameters"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(inspected["signature"]["result"]["name"], "i32");
    assert_eq!(inspected["effects"]["status"], "known");
    assert_eq!(inspected["effects"]["names"], json!([]));

    let point = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Point" } }),
    );
    assert_eq!(point["kind"], "record");
    assert_eq!(point["fields"][0]["name"], "x");
    assert_eq!(point["fields"][1]["name"], "y");
    let shape = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Shape" } }),
    );
    assert_eq!(shape["kind"], "union");
    assert_eq!(shape["variants"][0]["name"], "Circle");
    assert_eq!(shape["variants"][0]["payload_kind"], "struct");
    let primitive = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "builtin", "name": "i32" } }),
    );
    assert_eq!(primitive["kind"], "primitive");
}

#[test]
fn accepts_reporting_stable_errors_for_missing_symbols_types_and_diagnostics() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    for (method, params, expected) in [
        (
            "symbol.resolve",
            json!({ "module": "main", "name": "absent" }),
            "symbol.not_found",
        ),
        (
            "symbol.resolve",
            json!({ "module": "absent", "name": "value" }),
            "module.not_found",
        ),
        (
            "symbol.inspect",
            json!({
                "symbol": { "module": "main", "name": "absent", "kind": "value" }
            }),
            "symbol.not_found",
        ),
        (
            "type.inspect",
            json!({ "type": { "module": "main", "name": "Absent" } }),
            "type.not_found",
        ),
        (
            "code.explain",
            json!({ "diagnostic_code": "unknown.code" }),
            "diagnostic.not_found",
        ),
    ] {
        let Err(SaiCallError::Operation(error)) = sai.dispatch(method, params) else {
            panic!("expected operation error from {method}");
        };
        assert_eq!(error.sai_code, expected);
    }
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "symbol.resolve",
        json!({ "module": "absent", "name": "value" }),
    ) else {
        panic!("expected missing-module error");
    };
    assert_eq!(error.details, json!({ "module": "absent" }));
}

#[test]
fn accepts_projects_with_read_only_overlays_and_strict_paths() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let original = fs::read_to_string(project.0.join("src/main.sr")).unwrap();
    let disk_params = json!({ "project_root": project.0.to_string_lossy() });
    let first = call(&sai, "code.check", disk_params.clone());
    let second = call(&sai, "code.check", disk_params);
    assert_eq!(first, second);
    let result = call(
        &sai,
        "code.check",
        json!({
            "project_root": project.0.to_string_lossy(),
            "sources": [{
                "path": "src/main.sr",
                "source": "let broken() { return missing; }"
            }]
        }),
    );
    assert_eq!(
        result["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
    assert!(result["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .any(|diagnostic| diagnostic["code"] == "R0005"));
    assert_eq!(
        fs::read_to_string(project.0.join("src/main.sr")).unwrap(),
        original
    );
    assert!(matches!(
        sai.dispatch(
            "code.check",
            json!({
                "project_root": project.0.to_string_lossy(),
                "sources": [
                    { "path": "src/main.sr", "source": "" },
                    { "path": "src/main.sr", "source": "" }
                ]
            })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "code.check",
        json!({
            "project_root": project.0.to_string_lossy(),
            "sources": [{ "path": "../escape.sr", "source": "" }]
        }),
    ) else {
        panic!("expected invalid-path error");
    };
    assert_eq!(error.sai_code, "project.invalid_source_path");
}

// Prelude symbols report the prelude's virtual path, and
// the prelude is never a checked user file.
#[test]
fn accepts_prelude_symbols_resolve_to_the_virtual_path() {
    let project = temp_project("", "let main() { let p: Probe = { value: 1 }; }");
    crate::project::set_test_prelude(&project.0, "type Probe = { pub value: i32; }");
    let sai = sai(&project);
    let resolved = call(
        &sai,
        "symbol.resolve",
        json!({ "module": "core", "name": "Probe" }),
    );
    assert_eq!(resolved["declaration"]["path"], "<core>/prelude.srd");

    let checked = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    assert!(
        checked["diagnostics"].as_array().unwrap().is_empty(),
        "{checked}"
    );
    assert_eq!(checked["checked_files"], json!(["src/main.sr"]));
}

#[test]
fn accepts_an_empty_project_checks_cleanly_with_the_prelude() {
    let project = TempProject::new("sai");
    let sai = sai(&project);
    let checked = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    assert!(
        checked["diagnostics"].as_array().unwrap().is_empty(),
        "{checked}"
    );
    assert!(checked["checked_files"].as_array().unwrap().is_empty());
}

/// `symbol.at` on `src/main.sr` at the start of the `nth` (from 0)
/// occurrence of `needle`, plus `skip` bytes.
fn symbol_at(sai: &Sai, source: &str, needle: &str, nth: usize, skip: usize) -> Value {
    let offset = source.match_indices(needle).nth(nth).expect("needle").0 + skip;
    call(
        sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )["target"]
        .clone()
}

#[test]
fn accepts_symbol_at_a_local_a_field_and_a_method_call() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);

    let local = symbol_at(&sai, AT_SOURCE, "p.sum", 0, 0);
    assert!(
        local["kind"] == "local" && local["name"] == "p",
        "the local `p` {local:?}"
    );
    assert!(local["type"]["name"] == "Point", "`p` is a Point {local:?}");
    let declared = range_text(AT_TYPES, AT_SOURCE, &local["declarations"][0]);
    assert!(
        declared.starts_with("let p"),
        "declared by its `let` {declared:?}"
    );

    let field = symbol_at(&sai, AT_SOURCE, "p.x", 0, 2);
    assert!(
        field["kind"] == "field" && field["name"] == "x",
        "the field `x` {field:?}"
    );
    assert!(field["type"]["name"] == "i32", "`x` is an i32 {field:?}");
    let declared = range_text(AT_TYPES, AT_SOURCE, &field["declarations"][0]);
    assert!(declared == "x: i32", "declared in the schema {declared:?}");

    let method = symbol_at(&sai, AT_SOURCE, "p.sum", 0, 3);
    assert!(
        method["kind"] == "method"
            && method["symbol"]
                == json!({ "module": "main", "name": "Point.sum", "kind": "method" }),
        "the method `Point.sum` {method:?}"
    );
    let range = range_text(AT_TYPES, AT_SOURCE, &method["range"]);
    assert!(range == "sum", "the range is the name {range:?}");
    let declarations = method["declarations"].as_array().unwrap();
    assert!(
        declarations.len() == 2
            && declarations[0]["path"] == "types/main.srd"
            && declarations[1]["path"] == "src/main.sr",
        "the schema signature, then the body {declarations:?}"
    );

    let function = symbol_at(&sai, AT_SOURCE, "helper(s", 0, 1);
    assert!(
        function["kind"] == "function" && function["symbol"]["name"] == "helper",
        "the function `helper` {function:?}"
    );
    let ty = symbol_at(&sai, AT_SOURCE, "Point {", 0, 0);
    assert!(
        ty["kind"] == "type" && ty["symbol"]["name"] == "Point",
        "the type `Point` {ty:?}"
    );
    let declared = range_text(AT_TYPES, AT_SOURCE, &ty["declarations"][0]);
    assert!(
        declared.starts_with("type Point"),
        "declared in the schema {declared:?}"
    );
}

#[test]
fn accepts_symbol_at_a_declaration_name() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    let helper = symbol_at(&sai, AT_SOURCE, "helper", 0, 2);
    assert!(
        helper["kind"] == "function" && helper["symbol"]["name"] == "helper",
        "the declared function {helper:?}"
    );
    let parameter = symbol_at(&sai, AT_SOURCE, "n: i32", 0, 0);
    assert!(
        parameter["kind"] == "local" && parameter["type"]["name"] == "i32",
        "the declared parameter {parameter:?}"
    );
}

#[test]
fn accepts_symbol_at_in_unsaved_source() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    let edited = AT_SOURCE
        .replace("let s = p.sum();", "let total = p.sum();")
        .replace("helper(s + p.x)", "helper(total + p.x)");
    let offset = edited.find("total + ").unwrap();
    let target = call(
        &sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset, "sources": [{ "path": "src/main.sr", "source": edited }] }),
    )["target"]
        .clone();
    assert!(
        target["kind"] == "local" && target["name"] == "total",
        "the overlay's text, not the file's {target:?}"
    );
}

#[test]
fn rejects_symbol_at_whitespace_with_null() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    let offset = AT_SOURCE.find("  ").map_or(0, |found| found + 1);
    let offset = if offset == 0 {
        AT_SOURCE.find("{ return n").unwrap() + 1
    } else {
        offset
    };
    let result = call(
        &sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    assert!(result["target"].is_null(), "nothing at a space {result:?}");
    let past = call(
        &sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": 100_000 }),
    );
    assert!(past["target"].is_null(), "nothing past the end {past:?}");
    let error = sai
        .dispatch(
            "symbol.at",
            json!({ "path": "src/missing.sr", "offset": 0 }),
        )
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("file.not_found"),
        "an unknown file {error:?}"
    );
}

#[test]
fn accepts_symbol_at_gives_a_functions_effects() {
    let source = "let greet(): unit { print(\"hi\"); }\nlet main(): i32 { greet(); return 0; }";
    let project = temp_project(AT_TYPES, source);
    let sai = sai(&project);
    let greet = symbol_at(&sai, source, "greet();", 0, 0);
    assert!(
        greet["effects"] == json!(["io"]),
        "the function's effects {greet:?}"
    );
    let pure_project = temp_project(AT_TYPES, AT_SOURCE);
    let pure = symbol_at(&Sai::new(pure_project.path()), AT_SOURCE, "helper(s", 0, 0);
    assert!(
        pure.get("effects").is_none(),
        "none for a pure function {pure:?}"
    );
}

#[test]
fn accepts_symbol_at_a_builtin_conversion() {
    let source = "let main(): i32 { let n: usize = 3; let w = i64.fromLossy(n); return 0; }";
    let project = temp_project(AT_TYPES, source);
    let sai = sai(&project);
    let target = symbol_at(&sai, source, "fromLossy", 0, 0);
    assert!(
        target["kind"] == "function"
            && target["symbol"]
                == json!({ "module": "builtin", "name": "i64.fromLossy", "kind": "function" })
            && target["type"]["kind"] == "function"
            && target["type"]["result"]["name"] == "i64",
        "the compiler-known conversion and its type {target:?}"
    );
}

// 06 §15.09 "Float to integer": a rounding is a function of the integer
// type, from the float to the `Option` of its `try` form.
#[test]
fn accepts_symbol_at_a_builtin_rounding() {
    let source =
        "let main(): i32 { let x: f64 = 2.5; let w = u8.tryRound(x); return i32.floor(x); }";
    let project = temp_project(AT_TYPES, source);
    let sai = sai(&project);
    let target = symbol_at(&sai, source, "tryRound", 0, 0);
    assert!(
        target["symbol"]
            == json!({ "module": "builtin", "name": "u8.tryRound", "kind": "function" })
            && target["type"]["parameters"][0]["name"] == "f64"
            && target["type"]["result"]["name"] == "Option",
        "the rounding and its type {target:?}"
    );
}

#[test]
fn accepts_symbol_at_in_a_file_with_a_parse_error() {
    let types = "type Point = { x: i32; y: i32; }";
    let project = temp_project(types, BROKEN_STATEMENT);
    let sai = sai(&project);
    let local = symbol_at(&sai, BROKEN_STATEMENT, "p.x", 0, 0);
    assert!(
        local["kind"] == "local" && local["type"]["name"] == "Point",
        "`p` is a Point despite the broken statement above {local:?}"
    );
}

#[test]
fn accepts_symbol_at_and_references_of_an_inherited_method() {
    let project = temp_project(INHERITED_TYPES, INHERITED_SOURCE);
    let sai = sai(&project);
    let method = symbol_at(&sai, INHERITED_SOURCE, "s.doubled", 0, 2);
    assert!(
        method["kind"] == "method" && method["symbol"]["name"] == "Square.doubled",
        "the inherited method {method:?}"
    );
    let declared = range_text(
        INHERITED_TYPES,
        INHERITED_SOURCE,
        &method["declarations"][0],
    );
    assert!(
        declared.starts_with("let doubled"),
        "declared by the trait's default {declared:?}"
    );

    let offset = INHERITED_SOURCE.find("s.doubled").unwrap() + 2;
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let references = result["references"].as_array().cloned().unwrap_or_default();
    assert!(
        references
            .iter()
            .any(|reference| reference["range"]["path"] == "src/main.sr")
            && references
                .iter()
                .any(|reference| reference["range"]["path"] == "types/main.srd"),
        "the call and the trait's method {result}"
    );
}

const VALUE_TYPES: &str = "type Square = { side: i32; } impl Square = { let area(this): i32; }";
const VALUE_SOURCE: &str = "impl Square = { let area(this) { return this.side * this.side; } }\
     let apply<F: Fn(Square) -> i32>(move f: F, s: Square): i32 { return f(s); }\
     let main(): i32 { let s = Square { side: 2; }; let f = Square.area; return f(s) + apply(Square.area, s); }";

// A method named as a value (03 §09.01) is found and referenced as in a call.
#[test]
fn accepts_symbol_at_and_references_of_a_method_value() {
    let project = temp_project(VALUE_TYPES, VALUE_SOURCE);
    let sai = sai(&project);
    let method = symbol_at(&sai, VALUE_SOURCE, "Square.area;", 0, 7);
    assert!(
        method["kind"] == "method" && method["symbol"]["name"] == "Square.area",
        "the method `Square.area` {method:?}"
    );
    let range = range_text(VALUE_TYPES, VALUE_SOURCE, &method["range"]);
    assert!(range == "area", "the range is the name {range:?}");

    let offset = VALUE_SOURCE.find("Square.area;").unwrap() + 7;
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let uses = result["references"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|reference| {
            reference["range"]["path"] == "src/main.sr"
                && range_text(VALUE_TYPES, VALUE_SOURCE, &reference["range"]) == "area"
        })
        .count();
    assert!(uses >= 2, "both values name it {result}");
}

const STATIC_CALL_SOURCE: &str =
    "impl Square = { let area(this) { return this.side * this.side; } }\
     let main(): i32 { let s = Square { side: 2; }; return Square.area(s); }";

// A method called through its type (06 §15.06) is found as in `s.area()`.
#[test]
fn accepts_symbol_at_a_static_call_of_a_method() {
    let project = temp_project(VALUE_TYPES, STATIC_CALL_SOURCE);
    let sai = sai(&project);
    let method = symbol_at(&sai, STATIC_CALL_SOURCE, "Square.area(", 0, 7);
    assert!(
        method["kind"] == "method" && method["symbol"]["name"] == "Square.area",
        "the method `Square.area` {method:?}"
    );
}

const UNION_TABLE_TYPES: &str = "table Shape | Circle { radius: i32; } | Dot;";
const UNION_TABLE_SOURCE: &str = "let main(): i32 {\
     let mut shapes: Table<Shape> = Table.new();\
     Table.push(mut shapes, Shape.Circle { radius: 3; });\
     return i32.fromLossy(Table.len(shapes.Circle));\
     }";

// A sub-table `shapes.Circle` names its variant (02 §07.02).
#[test]
fn accepts_symbol_at_and_references_of_a_sub_table() {
    let project = temp_project(UNION_TABLE_TYPES, UNION_TABLE_SOURCE);
    let sai = sai(&project);
    let variant = symbol_at(&sai, UNION_TABLE_SOURCE, "shapes.Circle", 0, 8);
    assert!(
        variant["kind"] == "variant" && variant["symbol"]["name"] == "Shape.Circle",
        "the variant {variant:?}"
    );
    let offset = UNION_TABLE_SOURCE.find("shapes.Circle").unwrap() + 8;
    let result = call(
        &sai,
        "symbol.references",
        json!({ "path": "src/main.sr", "offset": offset }),
    );
    let texts: Vec<&str> = result["references"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|reference| range_text(UNION_TABLE_TYPES, UNION_TABLE_SOURCE, &reference["range"]))
        .collect();
    assert!(
        texts.iter().filter(|text| **text == "Circle").count() >= 3,
        "the declaration, the push and the sub-table {texts:?} {result}"
    );
}

const DECLARED_SOURCE: &str = "\
let report(): unit { print(\"x\"); }

extern \"C\" {
    @effects(io)
    import let emit(x: i32): i32;
}
";

fn inspect_effects(sai: &Sai, name: &str, kind: &str) -> Value {
    call(
        sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": name, "kind": kind } }),
    )
}

#[test]
fn accepts_inspecting_a_computed_function_as_not_declared() {
    // 03 §09.03.01: a body's effects are computed.
    let project = temp_project("", DECLARED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.21.0");
    let result = inspect_effects(&sai, "report", "function");
    assert_eq!(result["effects"]["names"], json!(["io"]), "{result:?}");
    assert_eq!(
        result["effects_declared"],
        json!(false),
        "computed {result:?}"
    );
}

#[test]
fn accepts_inspecting_an_extern_as_declared() {
    let project = temp_project("", DECLARED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.21.0");
    let foreign = inspect_effects(&sai, "emit", "function");
    assert_eq!(
        foreign["effects"]["names"],
        json!(["io", "unsafe"]),
        "{foreign:?}"
    );
    assert_eq!(
        foreign["effects_declared"],
        json!(true),
        "stated {foreign:?}"
    );
}

#[test]
fn accepts_inspecting_effects_without_the_declared_flag_before_its_version() {
    let project = temp_project("", DECLARED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.20.0");
    let result = inspect_effects(&sai, "report", "function");
    assert!(result.get("effects_declared").is_none(), "{result:?}");
}
