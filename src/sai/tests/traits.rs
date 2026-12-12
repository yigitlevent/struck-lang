use super::*;

#[test]
fn accepts_explaining_known_codes_and_pages_large_results_with_bound_continuations() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let explained = call(&sai, "code.explain", json!({ "diagnostic_code": "T0002" }));
    assert_eq!(explained["rule"], "type.mismatch");
    assert!(explained["repairs"].as_array().unwrap().is_empty());

    let first = call(
        &sai,
        "type.inspect",
        json!({
            "type": { "module": "main", "name": "Point" },
            "output_budget": { "max_items": 1 }
        }),
    );
    assert_eq!(first["fields"].as_array().unwrap().len(), 1);
    assert_eq!(first["fields"][0]["name"], "x");
    assert_eq!(first["meta"]["truncated"], true);
    let token = first["meta"]["continuation"].as_str().unwrap();

    let second = call(
        &sai,
        "type.inspect",
        json!({
            "type": { "module": "main", "name": "Point" },
            "output_budget": { "max_items": 1 },
            "continuation": token
        }),
    );
    assert_eq!(second["fields"].as_array().unwrap().len(), 1);
    assert_eq!(second["fields"][0]["name"], "y");
    assert_eq!(second["meta"]["truncated"], false);
    assert_eq!(second["meta"]["continuation"], Value::Null);

    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "type.inspect",
        json!({
            "type": { "module": "main", "name": "Shape" },
            "continuation": token
        }),
    ) else {
        panic!("expected continuation mismatch error");
    };
    assert_eq!(error.sai_code, "continuation.invalid");
}

#[test]
fn accepts_validating_output_budget_limits_and_continuation_syntax() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    assert!(matches!(
        sai.dispatch(
            "type.inspect",
            json!({
                "type": { "module": "main", "name": "Point" },
                "output_budget": {}
            })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
    assert!(matches!(
        sai.dispatch(
            "type.inspect",
            json!({
                "type": { "module": "main", "name": "Point" },
                "output_budget": { "max_bytes": 1 }
            })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
    assert!(matches!(
        sai.dispatch(
            "type.inspect",
            json!({
                "type": { "module": "main", "name": "Point" },
                "output_budget": { "max_items": 2_001 }
            })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "type.inspect",
        json!({
            "type": { "module": "main", "name": "Point" },
            "continuation": "not-a-token"
        }),
    ) else {
        panic!("expected invalid continuation error");
    };
    assert_eq!(error.sai_code, "continuation.invalid");
}

#[test]
fn accepts_byte_budget_limits_each_page_and_continuations_cover_all_items() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let fields = (0..20)
        .map(|index| format!("field_{index}: i32;"))
        .collect::<Vec<_>>()
        .join(" ");
    let types_dir = project.0.join("types");
    fs::create_dir_all(&types_dir).unwrap();
    fs::write(
        types_dir.join("main.srd"),
        format!("type Many = {{ {fields} }} type Huge = | Payload {{ {fields} }}"),
    )
    .unwrap();
    let sai = sai(&project);
    let mut continuation: Option<String> = None;
    let mut names = Vec::new();
    let mut page_count = 0;
    loop {
        let mut params = json!({
            "type": { "module": "main", "name": "Many" },
            "output_budget": { "max_bytes": 600 }
        });
        if let Some(token) = continuation.take() {
            params
                .as_object_mut()
                .unwrap()
                .insert("continuation".to_owned(), Value::String(token));
        }
        let page = call(&sai, "type.inspect", params);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 600);
        names.extend(
            page["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|field| field["name"].as_str().unwrap().to_owned()),
        );
        page_count += 1;
        if !page["meta"]["truncated"].as_bool().unwrap() {
            break;
        }
        continuation = Some(page["meta"]["continuation"].as_str().unwrap().to_owned());
        assert!(page_count < 20);
    }
    assert_eq!(names.len(), 20);
    let mut expected = (0..20)
        .map(|index| format!("field_{index}"))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(names, expected);

    assert!(matches!(
        sai.dispatch(
            "type.inspect",
            json!({
                "type": { "module": "main", "name": "Huge" },
                "output_budget": { "max_bytes": 600, "max_items": 1 }
            })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
}

// A `&dyn Fn` parameter shows as a dynamic function type
// with its effects.
#[test]
fn accepts_inspecting_a_dyn_fn_parameter_with_its_effects() {
    let project = temp_project(
        "",
        "let apply(f: dyn Fn(i32) -> i32 @effects(io, alloc), x: i32): i32 { return f(x); }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "apply", "kind": "function" }
        }),
    );
    let parameter = &inspected["signature"]["parameters"][0]["type"];
    assert_eq!(parameter["kind"], "reference", "{inspected}");
    assert_eq!(
        parameter["target"]["kind"], "dynamic_function",
        "{inspected}"
    );
    assert_eq!(
        parameter["target"]["effects"],
        json!(["alloc", "io"]),
        "{inspected}"
    );
    assert_eq!(parameter["target"]["result"]["name"], "i32", "{inspected}");
}

// A trait is inspected like a type, and a type
// lists the traits it implements.
#[test]
fn accepts_inspecting_traits_and_the_traits_a_type_implements() {
    let project = temp_project(
        "type Counter = { count: i32; }\
         trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
         trait Convert<T> = { let from(move value: T): Self; }\
         impl Counter = { when Stream { type Item = i32; } }\
         impl Counter = { when Convert<i32>; }",
        "impl Counter = { when Stream { let next(this) { return Option.None; } } }\
         impl Counter = { when Convert<i32> { let from(value) { return { count: value }; } } }",
    );
    let sai = sai(&project);
    let sequence = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Stream" } }),
    );
    assert_eq!(sequence["kind"], "trait", "{sequence}");
    assert_eq!(sequence["associated_types"], json!(["Item"]), "{sequence}");
    let from = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Convert" } }),
    );
    assert_eq!(from["type_parameters"], json!(["T"]), "{from}");
    let counter = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Counter" } }),
    );
    assert_eq!(
        counter["traits"],
        json!([
            {
                "kind": "named",
                "module": "main",
                "name": "Convert",
                "arguments": [{ "kind": "primitive", "name": "i32" }]
            },
            { "kind": "named", "module": "main", "name": "Stream", "arguments": [] }
        ]),
        "{counter}"
    );
    let resolved = call(
        &sai,
        "symbol.resolve",
        json!({ "module": "main", "name": "Stream" }),
    );
    assert!(resolved.to_string().contains("\"trait\""), "{resolved}");
}

// An `Fn` bound is a constraint.
#[test]
fn accepts_inspecting_an_fn_bound() {
    let project = temp_project(
        "",
        "let apply<F: Fn(i32) -> i32>(move f: F): i32 { return f(1); }",
    );
    let sai = sai(&project);
    let apply = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "apply", "kind": "function" } }),
    );
    assert_eq!(
        apply["constraints"],
        json!(["F: Fn(i32) -> i32"]),
        "{apply}"
    );
}

// A `where` predicate on another type is a
// constraint too.
#[test]
fn accepts_inspecting_a_where_predicate_on_another_type() {
    let project = temp_project(
        "type Pair<T> = { a: T; b: T; }\
         trait Echo = { let echo(this): i32; }\
         impl<T: Echo> Pair<T> = { when Echo; }",
        "impl<T: Echo> Pair<T> = { when Echo { let echo(this) { return this.a.echo(); } } }\
         let both<T>(move p: Pair<T>): i32 where T: Copy, Pair<T>: Echo { return p.echo(); }",
    );
    let sai = sai(&project);
    let both = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "both", "kind": "function" } }),
    );
    assert_eq!(
        both["constraints"],
        json!(["T: Copy", "Pair<T>: Echo"]),
        "{both}"
    );
}

// A `dyn Trait` parameter shows its trait and its
// associated types.
#[test]
fn accepts_inspecting_a_dyn_trait_parameter_with_its_associated_types() {
    let project = TempProject::with_files(
        "sai",
        "@dyn trait Stream = { type Item; let next(mut this): Option<Self.Item>; }",
        "let first(mut s: dyn Stream<Item = i32>): Option<i32> { return s.next(); }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "first", "kind": "function" }
        }),
    );
    let parameter = &inspected["signature"]["parameters"][0]["type"];
    assert_eq!(parameter["kind"], "reference", "{inspected}");
    assert_eq!(parameter["mutable"], true, "{inspected}");
    assert_eq!(parameter["target"]["kind"], "dynamic_trait", "{inspected}");
    assert_eq!(parameter["target"]["name"], "Stream", "{inspected}");
    assert_eq!(
        parameter["target"]["associated"]["Item"]["name"], "i32",
        "{inspected}"
    );
}

// A `dyn` type's `+ Send + Sync` (1.12.0, 03 §10.01).
#[test]
fn accepts_inspecting_the_capabilities_a_dyn_type_states() {
    let project = TempProject::with_files(
        "sai",
        "@dyn trait Echo = { let echo(this): i32; }",
        "let run(f: dyn Fn() -> i32 + Send, s: dyn Echo + Sync + Send, g: dyn Fn() -> i32): i32 { return f() + s.echo() + g(); }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "run", "kind": "function" }
        }),
    );
    let parameters = &inspected["signature"]["parameters"];
    assert_eq!(
        parameters[0]["type"]["target"]["capabilities"],
        json!(["Send"]),
        "{inspected}"
    );
    assert_eq!(
        parameters[1]["type"]["target"]["capabilities"],
        json!(["Send", "Sync"]),
        "{inspected}"
    );
    assert!(
        parameters[2]["type"]["target"]
            .get("capabilities")
            .is_none(),
        "absent when none: {inspected}"
    );
}

// The operator traits are prelude traits, and a
// type's operator impls echo in its `traits`, `Rhs` filled in.
#[test]
fn accepts_inspecting_operator_traits_and_a_types_operator_impls() {
    let project = TempProject::with_files(
        "sai",
        "type Vec2 = { x: f32; y: f32; }\
         impl Vec2 = { when Add { type Output = Vec2; let add(move this: Self, move other: Self): Vec2; } }\
         impl Vec2 = { when Eq; }",
 "impl Vec2 = { when Add { let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; } } }\
         impl Vec2 = { when Eq { let eq(this, other) { return this.x == other.x && this.y == other.y; } } }",
    );
    let sai = sai(&project);
    let add = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "core", "name": "Add" } }),
    );
    assert_eq!(add["kind"], "trait", "{add}");
    assert_eq!(add["type_parameters"], json!(["Rhs"]), "{add}");
    assert_eq!(add["associated_types"], json!(["Output"]), "{add}");
    let vec2 = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Vec2" } }),
    );
    assert_eq!(
        vec2["traits"],
        json!([
            {
                "kind": "named",
                "module": "core",
                "name": "Add",
                "arguments": [{ "kind": "named", "module": "main", "name": "Vec2", "arguments": [] }]
            },
            { "kind": "named", "module": "core", "name": "Eq", "arguments": [] }
        ]),
        "{vec2}"
    );
}

// A valid `impl Copy` shows in the type's `traits`;
// an invalid one (T0052) does not.
#[test]
fn accepts_inspecting_which_user_types_are_copy() {
    let project = TempProject::with_files(
        "sai",
        "type Point = { x: i32; } impl Point = { when Copy; }\
         type Guard = { id: i32; } impl Guard = { let drop(mut this): unit; }\
         impl Guard = { when Copy; }",
        "impl Guard = { let drop(mut this) {} }",
    );
    let sai = sai(&project);
    let point = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Point" } }),
    );
    assert_eq!(
        point["traits"],
        json!([{ "kind": "named", "module": "core", "name": "Copy", "arguments": [] }]),
        "{point}"
    );
    let guard = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Guard" } }),
    );
    assert!(guard.get("traits").is_none(), "{guard}");
}

// A call through an `Fn` bound, a trait bound
// or a `dyn` has a stated set, which never holds `panic`. A static bound
// takes `panic` at the call that picks the closure or impl; a `dyn` call
// may always panic; a generic that calls through a bound may panic.
#[test]
fn rejects_a_false_pure_through_a_bound_or_a_dyn() {
    let project = temp_project(
        "@dyn trait Check = { let check(this): i32; }\
         type Calm = { v: i32; }\
         type Wild = { v: i32; }\
         impl Calm = { when Check; }\
         impl Wild = { when Check; }",
        "impl Calm = { when Check { let check(this) { return this.v; } } }\
         impl Wild = { when Check { let check(this) { panic(\"wild\"); return 0; } } }\
         let apply<F>(move f: F): i32 where F: Fn() -> i32 { return f(); }\
         let forward<G>(move g: G): i32 where G: Fn() -> i32 { return apply(move g); }\
         let viaBound<C>(item: C): i32 where C: Check { return item.check(); }\
         let viaDyn(f: dyn Fn() -> i32): i32 { return f(); }\
         let viaDynTrait(item: dyn Check): i32 { return item.check(); }\
         let fnBoundCalm(): i32 { return apply(() => { return 1; }); }\
         let fnBoundWild(): i32 { return apply(() => { panic(\"x\"); return 0; }); }\
         let forwardWild(): i32 { return forward(() => { panic(\"y\"); return 0; }); }\
         let traitBoundCalm(): i32 { let calm = Calm { v: 1 }; return viaBound(calm); }\
         let traitBoundWild(): i32 { let wild = Wild { v: 1 }; return viaBound(wild); }\
         let dynCaller(): i32 { return viaDyn(() => { return 1; }); }",
    );
    let sai = sai(&project);
    let check = call(
        &sai,
        "code.check",
        json!({ "project_root": project.path() }),
    );
    assert_eq!(check["diagnostics"], json!([]), "{check}");
    for (name, names) in [
        ("viaBound", json!(["panic"])),
        ("viaDyn", json!(["panic"])),
        ("viaDynTrait", json!(["panic"])),
        ("fnBoundCalm", json!([])),
        ("fnBoundWild", json!(["panic"])),
        ("forwardWild", json!(["panic"])),
        ("traitBoundCalm", json!([])),
        ("traitBoundWild", json!(["panic"])),
        ("dynCaller", json!(["panic"])),
    ] {
        let inspected = call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        );
        assert_eq!(
            inspected["effects"],
            json!({ "status": "known", "names": names }),
            "`{name}`: {inspected}"
        );
    }
}

#[test]
fn accepts_inspecting_an_inherited_method() {
    let project = temp_project(INHERITED_TYPES, INHERITED_SOURCE);
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "Square.doubled", "kind": "method" }
        }),
    );
    assert_eq!(
        inspected["signature"]["result"]["name"], "i32",
        "the trait's signature {inspected}"
    );
    assert_eq!(
        inspected["inherited_from"],
        json!({ "module": "main", "name": "Measure", "kind": "trait" }),
        "inherited from the trait {inspected}"
    );
    let own = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "Square.area", "kind": "method" }
        }),
    );
    assert!(
        own.get("inherited_from").is_none_or(Value::is_null),
        "a written method isn't inherited {own}"
    );
}

#[test]
fn accepts_inspecting_an_inherited_method_as_declared_and_an_impl_method_as_computed() {
    // 03 §09.03.01: a trait states its methods' effects; an impl's body is
    // computed.
    let project = temp_project(INHERITED_TYPES, INHERITED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.21.0");
    for (name, declared) in [("Square.doubled", true), ("Square.area", false)] {
        let inspected = call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "method" } }),
        );
        assert_eq!(
            inspected["effects_declared"],
            json!(declared),
            "`{name}`: {inspected}"
        );
    }
}

#[test]
fn accepts_inspecting_a_section_method_with_the_trait_as_its_signature_source() {
    // 01 §05.04.06: the `.srd` section doesn't write the signature.
    let project = temp_project(
        "type Point = { x: i64; } trait Size = { let size(this): i64; } impl Point = { when Size; }",
        "impl Point = { when Size { let size(this) { return this.x; } } }\nlet main(): i64 { return Point { x: 1 }.size(); }",
    );
    let sai = sai(&project);
    let symbol = json!({ "symbol": { "module": "main", "name": "Point.size", "kind": "method" } });
    let before = call(&sai, "symbol.inspect", symbol.clone());
    assert!(
        before.get("signature_from").is_none(),
        "not before 1.22.0 {before}"
    );
    initialize_at(&sai, "1.22.0");
    let inspected = call(&sai, "symbol.inspect", symbol);
    assert_eq!(
        inspected["signature"]["result"]["name"], "i64",
        "{inspected}"
    );
    assert_eq!(
        inspected["signature_from"],
        json!({ "module": "main", "name": "Size", "kind": "trait" }),
        "{inspected}"
    );
}

const SHAPE_SCHEMA: &str = "type Circle = { radius: f64; }\n\
trait Shape = {\n  let area(this): f64;\n  let scale(mut this, by: f64): unit;\n}\n\
impl Circle = {\n  when Shape;\n}\n";

/// Runs `code.fix` round after round, as `struck fix` does, and returns
/// the last result and the fixed `src/main.sr`.
fn fix_until_done(project: &TempProject) -> (Value, String) {
    let sai = sai(project);
    let mut last = Value::Null;
    for _ in 0..8 {
        last = call(&sai, "code.fix", json!({}));
        if last["edits"] == json!([]) {
            break;
        }
    }
    let text = fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    (last, text)
}

/// The fixed text checks clean and is what `struck format` prints.
fn assert_fixed_and_formatted(last: &Value, text: &str) {
    assert_eq!(last["diagnostics"], json!([]), "{last}\n{text}");
    let source = crate::source::SourceFile::new("src/main.sr".to_owned(), text.to_owned())
        .expect("the fixed file fits a source file");
    let formatted = crate::format::format(&source).expect("the fixed file formats");
    assert_eq!(formatted, text, "the fix is not formatted");
}

// A `when` section's missing method gets a stub in the `.sr` (01 §05.04.06).
#[test]
fn accepts_fixing_a_missing_method_in_a_section_that_exists() {
    let project = TempProject::with_files(
        "sai",
        SHAPE_SCHEMA,
        "impl Circle = {\n  when Shape {\n    let area(this) { return this.radius; }\n  }\n}\n",
    );
    let (last, text) = fix_until_done(&project);
    assert!(
        text.contains(
            "    let scale(this, by) {\n      panic(\"not implemented: Circle.scale\");\n    }\n"
        ),
        "{text}"
    );
    assert_fixed_and_formatted(&last, &text);
}

#[test]
fn accepts_fixing_two_missing_methods_with_no_section() {
    let project = TempProject::with_files("sai", SHAPE_SCHEMA, "impl Circle = {\n}\n");
    let (last, text) = fix_until_done(&project);
    assert_eq!(text.matches("when Shape {").count(), 1, "{text}");
    assert!(
        text.contains("panic(\"not implemented: Circle.area\");")
            && text.contains("panic(\"not implemented: Circle.scale\");"),
        "{text}"
    );
    assert_fixed_and_formatted(&last, &text);
}

#[test]
fn accepts_fixing_a_missing_method_with_no_impl_block() {
    let project = TempProject::with_files("sai", SHAPE_SCHEMA, "let main(): i32 { return 0; }\n");
    let (last, text) = fix_until_done(&project);
    assert!(text.contains("impl Circle = {\n  when Shape {\n"), "{text}");
    assert_eq!(text.matches("panic(\"not implemented").count(), 2, "{text}");
    assert_fixed_and_formatted(&last, &text);
}

#[test]
fn accepts_fixing_a_missing_method_in_a_section_with_no_body() {
    let project =
        TempProject::with_files("sai", SHAPE_SCHEMA, "impl Circle = {\n  when Shape;\n}\n");
    let (last, text) = fix_until_done(&project);
    assert_eq!(text.matches("panic(\"not implemented").count(), 2, "{text}");
    assert_fixed_and_formatted(&last, &text);
}

#[test]
fn accepts_fixing_a_missing_method_in_an_impl_block_on_one_line() {
    let project = TempProject::with_files("sai", SHAPE_SCHEMA, "impl Circle = {}\n");
    let (last, text) = fix_until_done(&project);
    assert_eq!(text.matches("panic(\"not implemented").count(), 2, "{text}");
    assert_fixed_and_formatted(&last, &text);
}
