use super::*;

const SCHEMA: &str = "type Square = { side: i32; }

impl Square = {
  let scaled(this, by: i32): i32;
}
";

const CODE: &str = "impl Square = {
  let scaled(this, by) { return this.side * by; }
}

export let scale(x: i32, y: i32): i32 { return x * y; }

export let largest<T: Ord + Copy>(a: T, b: T): T {
  if (a > b) { return a; }
  return b;
}

export let grow(mut values: Vec<i32>, move extra: Vec<i32>) {
  for (let value in extra) { Vec.push(mut values, value); }
}

export let viaPointer(p: Pointer<i32>): i32 { return 0; }

let main(): i32 {
  let s = Square { side: 2; };
  return scale(1, 2) + s.scaled(3);
}
";

fn project() -> TempProject {
    let project = TempProject::new("sai");
    project.write("types/main.srd", SCHEMA);
    project.write("src/main.sr", CODE);
    project
}

fn usage(sai: &Sai, name: &str, kind: &str) -> Value {
    let result = call(
        sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": name, "kind": kind },
            "examples": true
        }),
    );
    result["usage"].clone()
}

/// The usage of the prelude method `name`.
fn prelude_usage(sai: &Sai, name: &str) -> Value {
    let result = call(
        sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "core", "name": name, "kind": "method" },
            "examples": true
        }),
    );
    result["usage"].clone()
}

fn mistake_codes(usage: &Value) -> Vec<String> {
    usage["mistakes"]
        .as_array()
        .unwrap_or_else(|| panic!("mistakes {usage:?}"))
        .iter()
        .map(|mistake| mistake["code"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn accepts_a_checked_example_for_a_function() {
    let project = project();
    let usage = usage(&sai(&project), "scale", "function");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(example.contains("scale(x, y)"), "the call {example}");
    assert!(usage.get("reason").is_none(), "{usage:?}");
}

#[test]
fn accepts_a_checked_example_for_a_method() {
    let project = project();
    let usage = usage(&sai(&project), "Square.scaled", "method");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(example.contains("Square { side: 0; }"), "{example}");
    assert!(example.contains(".scaled(by)"), "receiver form {example}");
}

#[test]
fn accepts_a_checked_example_for_a_generic_function() {
    let project = project();
    let usage = usage(&sai(&project), "largest", "function");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(example.contains("largest(a, b)"), "{example}");
}

// 04 §11.03.08: a field of a generic record gets a value of the type's
// argument, here `f64` for `T: Float`, not the stand-in.
#[test]
fn accepts_a_checked_example_for_a_method_of_a_generic_record() {
    let project = TempProject::new("sai");
    project.write(
        "types/main.srd",
        "type Pair<T> = { left: T; right: T; }\n\nimpl<T: Float> Pair<T> = {\n  let total(this): T;\n}\n",
    );
    project.write(
        "src/main.sr",
        "impl<T: Float> Pair<T> = {\n  let total(this) { return this.left + this.right; }\n}\n\nlet main(): i32 { return 0; }\n",
    );
    let usage = usage(&sai(&project), "Pair.total", "method");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(
        example.contains("Pair { left: 0.0; right: 0.0; }"),
        "{example}"
    );
}

// A record whose fields the example can't name is built by one of its
// own functions: one that gives the type, or else an `Option` of it.
#[test]
fn accepts_an_example_built_by_a_constructor_when_the_fields_are_private() {
    let project = TempProject::with_source("sai", "let main(): i32 { return 0; }\n");
    let model = sai(&project);
    for (name, built) in [
        ("Duration.asMillis", "= Duration."),
        ("Date.weekday", "= Date."),
        ("Time.hour", "Time.of(0, 0, 0, 0) |> Option.unwrap()"),
    ] {
        let usage = prelude_usage(&model, name);
        let example = usage["example"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {usage:?}"));
        assert!(
            example.contains(built) && !example.contains('{'),
            "{name}: {example}"
        );
    }
}

// An array is its length of one value, and a union with no unit variant
// is built by a variant with fields.
#[test]
fn accepts_an_example_value_for_an_array_and_a_union_with_fields() {
    let project = TempProject::with_source("sai", "let main(): i32 { return 0; }\n");
    let usage = prelude_usage(&sai(&project), "IpAddress.isLoopback");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(
        example.contains("IpAddress.V4 { bytes: [0, 0, 0, 0]; }"),
        "{example}"
    );
}

#[test]
fn accepts_call_marks_in_an_example() {
    let project = project();
    let usage = usage(&sai(&project), "grow", "function");
    let example = usage["example"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(example.contains("let mut values"), "{example}");
    assert!(
        example.contains("grow(mut values, move extra)"),
        "{example}"
    );
}

#[test]
fn accepts_an_example_left_out_with_its_reason() {
    let project = project();
    let usage = usage(&sai(&project), "viaPointer", "function");
    assert!(usage.get("example").is_none(), "{usage:?}");
    let reason = usage["reason"]
        .as_str()
        .unwrap_or_else(|| panic!("{usage:?}"));
    assert!(
        reason.to_lowercase().contains("pointer"),
        "names the type {reason}"
    );
}

#[test]
fn accepts_mistakes_that_name_ownership_codes_for_a_mut_parameter() {
    let project = project();
    let usage = usage(&sai(&project), "grow", "function");
    let codes = mistake_codes(&usage);
    for code in ["T0083", "T0013", "O0004", "O0001"] {
        assert!(codes.contains(&code.to_owned()), "{code} in {codes:?}");
    }
    let first = &usage["mistakes"][0];
    assert!(
        first["rule"].is_string() && first["summary"].is_string(),
        "catalog entry {first:?}"
    );
}

#[test]
fn accepts_mistakes_for_a_bound() {
    let project = project();
    let codes = mistake_codes(&usage(&sai(&project), "largest", "function"));
    assert!(codes.contains(&"T0037".to_owned()), "{codes:?}");
    assert!(!codes.contains(&"O0004".to_owned()), "no mut {codes:?}");
}

#[test]
fn accepts_related_symbols_from_the_graph() {
    let project = project();
    let usage = usage(&sai(&project), "scale", "function");
    let related = usage["related"].as_array().expect("related");
    assert!(
        related.iter().any(|symbol| symbol["name"] == "main"),
        "the caller {related:?}"
    );
}

#[test]
fn accepts_no_usage_without_examples() {
    let project = project();
    let result = call(
        &sai(&project),
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "scale", "kind": "function" } }),
    );
    assert!(result.get("usage").is_none(), "{result:?}");
}

/// A method of a type only the standard library may name (R0023).
fn private_owner(info: &crate::semantic::SymbolInfo) -> bool {
    let key = crate::resolver::SymbolKey {
        module: Vec::new(),
        name: info.symbol.name.clone(),
        kind: crate::resolver::SymbolKind::Method,
    };
    key.split_member()
        .is_some_and(|(owner, _)| crate::project::PRIVATE_TYPES.contains(&owner))
}

#[test]
fn accepts_an_example_or_a_reason_for_every_public_prelude_function() {
    let project = TempProject::with_source("sai", "let main() { }\n");
    let loaded = crate::project::load_project(project.path()).expect("load");
    let checked = crate::driver::check_project(loaded);
    let symbols: Vec<_> = checked
        .model
        .symbols
        .iter()
        .filter(|info| {
            matches!(info.symbol.module.as_str(), "core" | "builtin")
                && info.signature.is_some()
                && (info.exported
                    || info.symbol.kind == crate::semantic::SemanticSymbolKind::Method)
                && !private_owner(info)
        })
        .collect();
    assert!(symbols.len() > 50, "prelude functions {}", symbols.len());
    let usages = crate::sai::usage::usages(&checked, &symbols);
    let mut checked_examples = 0;
    for (info, usage) in symbols.iter().zip(&usages) {
        assert!(
            usage.example.is_some() != usage.reason.is_some(),
            "{:?}: {usage:?}",
            info.symbol
        );
        checked_examples += usize::from(usage.example.is_some());
    }
    assert!(
        checked_examples * 10 >= symbols.len() * 7,
        "most check: {checked_examples} of {}",
        symbols.len()
    );
}
