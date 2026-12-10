use super::*;

// `type.inspect` shows generic arguments and
// type parameters.
#[test]
fn accepts_inspecting_generic_arguments_and_type_parameters() {
    let project = temp_project(
        "type Pair<T, U = i32> = { first: T; second: U; }\
         type Wrap<T> = { pair: Pair<T, bool>; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let wrap = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Wrap" } }),
    );
    assert_eq!(wrap["type_parameters"], json!(["T"]), "{wrap}");
    let pair = &wrap["fields"][0]["type"];
    assert_eq!(pair["kind"], "named", "{wrap}");
    assert_eq!(pair["name"], "Pair", "{wrap}");
    assert_eq!(
        pair["arguments"],
        json!([
            { "kind": "parameter", "name": "T" },
            { "kind": "primitive", "name": "bool" }
        ]),
        "{wrap}"
    );
    let pair = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Pair" } }),
    );
    assert_eq!(pair["type_parameters"], json!(["T", "U"]), "{pair}");
    assert_eq!(
        pair["fields"][0]["type"],
        json!({ "kind": "parameter", "name": "T" }),
        "{pair}"
    );
}

// A generic function's bounds are its constraints,
// and a type lists each impl of one generic trait.
#[test]
fn accepts_inspecting_the_bounds_of_a_generic_function() {
    let project = temp_project(
        "type Meters = { value: f32; }\
         trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
         trait From<T> = { let from(move value: T): Self; }\
         impl From<i32> for Meters = { let from(value: i32): Self; }\
         impl From<f32> for Meters = { let from(value: f32): Self; }",
        "impl From<i32> for Meters = { let from(value) { return { value: 1.0 }; } }\
         impl From<f32> for Meters = { let from(value) { return { value: value }; } }\
         let first<S: Stream<Item = E>, E>(mut s: S): Option<E> where E: Copy { return s.next(); }",
    );
    let sai = sai(&project);
    let first = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "first", "kind": "function" } }),
    );
    assert_eq!(
        first["constraints"],
        json!(["S: Stream<Item = E>", "E: Copy"]),
        "{first}"
    );
    let meters = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Meters" } }),
    );
    assert_eq!(
        meters["traits"].as_array().map(Vec::len),
        Some(2),
        "{meters}"
    );
}

// A generic's effects come from its body; one that
// drops a value of its type parameter can't know them.
#[test]
fn accepts_inspecting_the_effects_of_generic_functions() {
    let project = temp_project(
        "",
        "let same<T: Copy>(value: T): T { return value; }\
         let boxed<T: Copy>(value: T): T { let b = Box.new(value); return value; }\
         let forget<T>(move value: T): unit {}",
    );
    let sai = sai(&project);
    let effects = |name: &str| {
        call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        )["effects"]
            .clone()
    };
    assert_eq!(effects("same"), json!({ "status": "known", "names": [] }));
    assert_eq!(
        effects("boxed"),
        json!({ "status": "known", "names": ["alloc"] })
    );
    assert_eq!(
        effects("forget"),
        json!({ "status": "unknown", "names": [] })
    );
}

// Generic types, traits and methods have their
// bounds as constraints too, a method its impl's before its own.
#[test]
fn accepts_inspecting_the_bounds_of_generic_types_traits_and_methods() {
    let project = temp_project(
        "type Sorted<T: Copy + Ord> = { value: T; }\
         trait Scaled<T: Ord> = { let scale(this): T; }\
         trait Echo = { let echo(this): i32; }\
         type Pair<T> = { a: T; b: T; }\
         impl<T: Echo> Echo for Pair<T> = { let echo(this): i32; }\
         type Counter = { count: i32; }\
         impl Counter = { let pick<U: Copy>(this, value: U): U; }",
        "impl<T: Echo> Echo for Pair<T> = { let echo(this) { return this.a.echo(); } }\
         impl Counter = { let pick<U: Copy>(this, value) { return value; } }",
    );
    let sai = sai(&project);
    let constraints = |name: &str, kind: &str| {
        call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": kind } }),
        )["constraints"]
            .clone()
    };
    assert_eq!(constraints("Sorted", "type"), json!(["T: Copy", "T: Ord"]));
    assert_eq!(constraints("Scaled", "trait"), json!(["T: Ord"]));
    assert_eq!(constraints("Pair.echo", "method"), json!(["T: Echo"]));
    assert_eq!(constraints("Counter.pick", "method"), json!(["U: Copy"]));
    assert_eq!(constraints("Counter", "type"), json!([]));
}

#[test]
fn accepts_laying_out_instantiations_and_tuples_with_their_arguments() {
    let project = temp_project(
        "type Pair<A, B> = { first: A; second: B; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let small_first = layout_of(&sai, "Pair<u8, i64>");
    assert_eq!(small_first["type"]["name"], "Pair<u8, i64>");
    assert_eq!(small_first["size"], 16, "{small_first}");
    assert_eq!(small_first["fields"][1]["offset"], 8, "{small_first}");
    assert_eq!(
        small_first["fields"][1]["type"],
        json!({ "kind": "primitive", "name": "i64" })
    );
    let large_first = layout_of(&sai, "Pair<i64, u8>");
    assert_eq!(large_first["size"], 16, "{large_first}");
    assert_eq!(large_first["padding"], 7, "{large_first}");
    let mixed = layout_of(&sai, "Pair<u8, u16>");
    assert_eq!(mixed["size"], 4, "{mixed}");
    let tuple = layout_of(&sai, "(u8, i64)");
    assert_eq!(tuple["type"]["name"], "(u8, i64)");
    assert_eq!(tuple["size"], 16, "{tuple}");
    assert_eq!(tuple["fields"][1]["name"], "1");
    assert_eq!(tuple["fields"][1]["offset"], 8, "{tuple}");
    // A generic type named without arguments has no layout of its own.
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "layout.inspect",
        json!({ "type": { "module": "main", "name": "Pair" }, "target": "x86_64-unknown-linux-gnu" }),
    ) else {
        panic!("a bare generic type is not laid out");
    };
    assert_eq!(error.sai_code, "layout.unsupported_type");
}

const PROJECTION_TYPES: &str =
    "trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
     type Holder<S: Stream> = { item: S.Item; }";

/// The `projection` `TypeExpr` of `S.Item`, `Stream`'s `Item` of `S`.
fn stream_item() -> Value {
    json!({
        "kind": "projection",
        "base": { "kind": "parameter", "name": "S" },
        "module": "main",
        "name": "Stream",
        "associated": "Item"
    })
}

#[test]
fn accepts_inspecting_a_field_whose_type_is_a_projection() {
    let project = temp_project(PROJECTION_TYPES, "let x: i32 = 0;");
    let sai = sai(&project);
    let holder = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Holder" } }),
    );
    assert_eq!(holder["fields"][0]["type"], stream_item(), "{holder}");
}

#[test]
fn accepts_symbol_at_a_local_whose_type_is_a_projection() {
    let source = "let first<S: Stream>(mut s: S, move fallback: S.Item): S.Item {\n\
                  \x20   let next: Option<S.Item> = s.next();\n\
                  \x20   return match (next) { Option.Some some => { some.value }; Option.None => { fallback }; };\n\
                  }\n";
    let project = temp_project(PROJECTION_TYPES, source);
    let sai = sai(&project);
    let offset = source.rfind("fallback").unwrap();
    let target = call(
        &sai,
        "symbol.at",
        json!({ "path": "src/main.sr", "offset": offset }),
    )["target"]
        .clone();
    assert!(
        target["kind"] == "local" && target["name"] == "fallback",
        "the parameter {target}"
    );
    assert_eq!(target["type"], stream_item(), "{target}");
}
