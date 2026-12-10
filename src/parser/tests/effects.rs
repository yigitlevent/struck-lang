use super::*;

#[test]
fn rejects_an_unknown_effect_name() {
    for source in [
        "let main() { } @effects(network) let send() { }",
        "let call(f: dyn Fn(i32) -> i32 @effects(netwrk)) { }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert_eq!(codes, ["P0012"], "{source}: {:?}", output.diagnostics);
    }
}

#[test]
fn rejects_effects_on_extern_data() {
    let output = parse_code("extern \"C\" { @effects(io) import let counter: i32; }");
    let codes: Vec<&str> = output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(codes, ["P0001"], "{:?}", output.diagnostics);
}

#[test]
fn rejects_a_second_effects_attribute_and_effects_on_an_extern_export() {
    for source in [
        "@effects(io) @effects(alloc) let send() { }",
        "extern \"C\" { @effects(io) export let send(n: i32): i32; }",
    ] {
        let output = parse_code(source);
        let codes: Vec<&str> = output
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        assert_eq!(codes, ["P0001"], "{source}: {:?}", output.diagnostics);
    }
}

#[test]
fn rejects_effects_on_a_code_module_method() {
    let output = parse_code("impl Logger = { @effects(io) let write(this) { } }");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "P0001" && diagnostic.message.contains(".srd")),
        "{:?}",
        output.diagnostics
    );
}
