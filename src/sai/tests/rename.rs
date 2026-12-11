use super::*;

fn rename(
    sai: &Sai,
    module: &str,
    name: &str,
    kind: &str,
    new_name: &str,
) -> Result<Value, SaiCallError> {
    sai.dispatch(
        "refactor.rename",
        json!({
            "symbol": { "module": module, "name": name, "kind": kind },
            "new_name": new_name
        }),
    )
}

fn rename_error(sai: &Sai, module: &str, name: &str, kind: &str, new_name: &str) -> SaiError {
    match rename(sai, module, name, kind, new_name) {
        Err(SaiCallError::Operation(error)) => error,
        other => panic!("expected a refused rename, got {other:?}"),
    }
}

// `refactor.rename` renames a type in its `.srd`
// declaration, its `impl` blocks in `.srd` and `.sr`, and every use.
#[test]
fn accepts_renaming_a_type_across_srd_and_sr() {
    let project = TempProject::with_files(
        "sai",
        "type Point = { x: i32; } impl Point = { let len(this): i32; }\
         type Shape = | Dot { at: Point } | Empty;",
 "impl Point = { let len(this): i32 { return this.x; } }\
         let make(): Point { return Point { x: 1; }; }\
         let size(move s: Shape): i32 { return match (s) { Shape.Dot d => { 1 } Shape.Empty => { 0 } }; }",
    );
    let sai = sai(&project);
    let renamed = rename(&sai, "main", "Point", "type", "Vec2").unwrap();
    let types = read(&project, "types/main.srd");
    let code = read(&project, "src/main.sr");
    assert!(
        !types.contains("Point") && !code.contains("Point"),
        "{types}\n{code}"
    );
    assert_eq!(types.matches("Vec2").count(), 3, "{types}");
    assert_eq!(code.matches("Vec2").count(), 3, "{code}");
    assert_eq!(renamed["edits"].as_array().unwrap().len(), 6, "{renamed}");
    assert!(
        !renamed["snapshot"].as_str().unwrap().is_empty(),
        "{renamed}"
    );
    let checked = call(&sai, "code.check", json!({}));
    assert_eq!(checked["diagnostics"], json!([]), "{checked}");
}

#[test]
fn accepts_renaming_a_function_and_its_imports() {
    let project = TempProject::new("sai");
    project.write(
        "src/main.sr",
        "export let add(a: i32, b: i32): i32 { return a + b; }\
         let twice(n: i32): i32 { return add(n, n); }",
    );
    project.write(
        "src/other.sr",
        "import main(add); let three(): i32 { return add(1, 2); }",
    );
    project.write(
        "src/aliased.sr",
        "import main(add as plus); let four(): i32 { return plus(2, 2); }",
    );
    let sai = sai(&project);
    rename(&sai, "main", "add", "function", "sum").unwrap();
    assert_eq!(
        read(&project, "src/main.sr"),
        "export let sum(a: i32, b: i32): i32 { return a + b; }\
         let twice(n: i32): i32 { return sum(n, n); }"
    );
    assert_eq!(
        read(&project, "src/other.sr"),
        "import main(sum); let three(): i32 { return sum(1, 2); }"
    );
    // An alias keeps its own name.
    assert_eq!(
        read(&project, "src/aliased.sr"),
        "import main(sum as plus); let four(): i32 { return plus(2, 2); }"
    );
    let checked = call(&sai, "code.check", json!({}));
    assert_eq!(checked["diagnostics"], json!([]), "{checked}");
}

#[test]
fn rejects_a_rename_that_collides_or_is_shadowed() {
    let source = "let add(a: i32, b: i32): i32 { return a + b; }\
         let twice(n: i32): i32 { let sum = 1; return add(n, n); }\
         let stop() { panic(\"stop\"); }";
    let project = TempProject::with_source("sai", source);
    let sai = sai(&project);

    let collision = rename_error(&sai, "main", "add", "function", "twice");
    assert_eq!(collision.sai_code, "rename.collision", "{collision:?}");
    assert!(collision.details["range"].is_object(), "{collision:?}");

    // A local may not shadow a function (R0010), so a local's name collides.
    let local = rename_error(&sai, "main", "add", "function", "sum");
    assert_eq!(local.sai_code, "rename.collision", "{local:?}");

    // A project function hides the prelude's `panic`, so `stop` would call
    // the renamed `add` instead.
    let shadowed = rename_error(&sai, "main", "add", "function", "panic");
    assert_eq!(shadowed.sai_code, "rename.shadowed", "{shadowed:?}");
    let at = shadowed.details["range"]["start_byte"].as_u64().unwrap() as usize;
    assert_eq!(at, source.find("panic").unwrap(), "{shadowed:?}");

    for name in ["let", "1add", "two words", "", "_", "_x"] {
        let invalid = rename_error(&sai, "main", "add", "function", name);
        assert_eq!(
            invalid.sai_code, "rename.invalid_name",
            "{name}: {invalid:?}"
        );
    }
    assert_eq!(read(&project, "src/main.sr"), source);
}

#[test]
fn rejects_renaming_a_variant_method_or_prelude_symbol() {
    let project = TempProject::with_files(
        "sai",
        "type Shape = | Empty | Dot;",
        "let f(): i32 { return 1; }",
    );
    let sai = sai(&project);
    let variant = rename_error(&sai, "main", "Shape.Dot", "variant", "Point");
    assert_eq!(variant.sai_code, "rename.unsupported", "{variant:?}");
    let missing = rename_error(&sai, "main", "g", "function", "h");
    assert_eq!(missing.sai_code, "symbol.not_found", "{missing:?}");
    let builtin = rename_error(&sai, "builtin", "i32", "type", "int");
    assert!(
        ["rename.unsupported", "symbol.not_found"].contains(&builtin.sai_code.as_str()),
        "{builtin:?}"
    );
}

// The C symbol of an `extern` item defaults to its Struck name, so renaming
// it would change what is linked.
#[test]
fn rejects_renaming_a_function_with_a_c_name() {
    let source = "extern \"C\" { import let make(x: i32): i32; export let double(n: i32): i32; }\
         let double(n: i32): i32 { return n + n; }";
    let project = TempProject::with_source("sai", source);
    let sai = sai(&project);
    for name in ["double", "make"] {
        let error = rename_error(&sai, "main", name, "function", "renamed");
        assert_eq!(error.sai_code, "rename.unsupported", "{name}: {error:?}");
    }
    assert_eq!(read(&project, "src/main.sr"), source);
}

// Each method call says what it resolved to, an
// inherent method, a trait's impl, a bound or a `dyn`, and through which trait.
#[test]
fn accepts_inspecting_how_each_method_call_resolves() {
    let project = temp_project(
        "type Counter = { count: i32; }\
         impl Counter = { let get(this): i32; }\
         @dyn trait Echo = { let echo(this): i32; }\
         impl Counter = { when Echo; }\
         type Pair<T> = { a: T; b: T; }\
         impl<T: Echo> Pair<T> = { when Echo; }",
        "impl Counter = { let get(this) { return this.count; } }\
         impl Counter = { when Echo { let echo(this) { return this.count; } } }\
         impl<T: Echo> Pair<T> = { when Echo { let echo(this) { return this.a.echo(); } } }\
         let total<T: Echo>(c: Counter, t: T, d: dyn Echo, p: Pair<Counter>): i32 {\
            return c.get() + c.echo() + t.echo() + d.echo() + p.echo();\
         }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "total", "kind": "function" } }),
    );
    let calls = inspected["method_calls"].as_array().expect("method calls");
    let resolved: Vec<(&str, &str, Option<&str>)> = calls
        .iter()
        .map(|call| {
            (
                call["name"].as_str().unwrap(),
                call["via"].as_str().unwrap(),
                call["trait"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        resolved,
        [
            ("get", "inherent", None),
            ("echo", "impl", Some("Echo")),
            ("echo", "bound", Some("Echo")),
            ("echo", "dyn", Some("Echo")),
            ("echo", "impl", Some("Echo")),
        ],
        "{inspected}"
    );
    let source = read(&project, "src/main.sr");
    let first = &calls[0]["range"];
    let text = &source[first["start_byte"].as_u64().unwrap() as usize
        ..first["end_byte"].as_u64().unwrap() as usize];
    assert_eq!(text, "c.get", "{inspected}");
    let plain = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "Counter.get", "kind": "method" } }),
    );
    assert!(plain.get("method_calls").is_none(), "{plain}");
}

#[test]
fn accepts_rename_dry_run_with_overlays_writing_nothing() {
    let project = temp_project(AT_TYPES, AT_SOURCE);
    let sai = sai(&project);
    let edited = AT_SOURCE.replace("helper(s + p.x)", "helper(s + p.y)");
    let result = call(
        &sai,
        "refactor.rename",
        json!({
            "symbol": { "module": "main", "name": "helper", "kind": "function" },
            "new_name": "assist",
            "dry_run": true,
            "sources": [{ "path": "src/main.sr", "source": edited }]
        }),
    );
    let edits = result["edits"].as_array().cloned().unwrap_or_default();
    assert!(
        edits.len() == 2 && edits.iter().all(|edit| edit["replacement"] == "assist"),
        "the declaration and the call {result:?}"
    );
    let on_disk = std::fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(on_disk == AT_SOURCE, "a dry run writes nothing");
    let error = sai
        .dispatch(
            "refactor.rename",
            json!({
                "symbol": { "module": "main", "name": "helper", "kind": "function" },
                "new_name": "assist",
                "sources": [{ "path": "src/main.sr", "source": edited }]
            }),
        )
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("dry_run"),
        "overlays only with a dry run {error:?}"
    );
}

#[test]
fn rejects_renaming_an_inherited_method_as_any_method() {
    // Methods aren't renamed yet (roadmap row 76); an inherited one is
    // refused the same way, at the impl and at the trait.
    let project = temp_project(INHERITED_TYPES, INHERITED_SOURCE);
    let sai = sai(&project);
    for name in ["Square.doubled", "Measure.doubled"] {
        let error = rename_error(&sai, "main", name, "method", "twice");
        assert_eq!(error.sai_code, "rename.unsupported", "{name} {error:?}");
    }
}

// A method named as a value is renamed as one in a call is: not yet, so
// the rename is refused and no file changes (03 §09.01).
#[test]
fn rejects_renaming_a_method_named_as_a_value() {
    let source = "impl Square = { let area(this) { return this.side * this.side; } }\
         let main(): i32 { let s = Square { side: 2; }; let f = Square.area; return f(s); }";
    let project = TempProject::with_files(
        "sai",
        "type Square = { side: i32; } impl Square = { let area(this): i32; }",
        source,
    );
    let sai = sai(&project);
    let error = rename_error(&sai, "main", "Square.area", "method", "size");
    assert_eq!(error.sai_code, "rename.unsupported", "{error:?}");
    assert_eq!(read(&project, "src/main.sr"), source);
}

// A `.sr` body that leaves out its types takes them from the `.srd`
// signature: a rename of the type edits the signature's text, which the
// body copies (06 §15.06 "Signatures in `.srd`, bodies in `.sr`").
#[test]
fn accepts_renaming_a_type_named_in_a_signature_the_body_copies() {
    let project = TempProject::with_files(
        "sai",
        "type Square = { side: f64; }\nimpl Square = { let double(): Square; }\n",
        "impl Square = {\n  let double() { return Square { side: 2.0 }; }\n}\n",
    );
    let sai = sai(&project);
    rename(&sai, "main", "Square", "type", "Block").unwrap();
    let types = read(&project, "types/main.srd");
    assert!(
        !types.contains("Square") && types.matches("Block").count() == 3,
        "{types}"
    );
}
