use super::*;

// `signature.help`.

const TYPES: &str =
    "type Point = { x: i32; y: i32; }\nimpl Point = { let shift(this, dx: i32, dy: i32): Point; }";
const PREFIX: &str = "let add(a: i32, b: i32): i32 { return a + b; }\nimpl Point = { let shift(this, dx: i32, dy: i32): Point { return Point { x: this.x + dx; y: this.y + dy; }; } }\nlet main(): i32 {\n    let p = Point { x: 1; y: 2; };\n    ";
const SUFFIX: &str = "\n    return 0;\n}\n";

/// `signature.help` with `typed` written where the cursor is, given as
/// unsaved text: the cursor is at the end of `typed`.
fn signature_help(typed: &str) -> Value {
    let project = temp_project(TYPES, &format!("{PREFIX}{SUFFIX}"));
    let sai = sai(&project);
    let source = format!("{PREFIX}{typed}{SUFFIX}");
    call(
        &sai,
        "signature.help",
        json!({
            "path": "src/main.sr",
            "offset": PREFIX.len() + typed.len(),
            "sources": [
                { "path": "types/main.srd", "source": TYPES },
                { "path": "src/main.sr", "source": source }
            ]
        }),
    )
}

/// The parameters' labels, cut from the signature's label.
fn parameters(signature: &Value) -> Vec<String> {
    let label = signature["label"].as_str().expect("label");
    signature["parameters"]
        .as_array()
        .expect("parameters")
        .iter()
        .map(|parameter| {
            let start = parameter["start"].as_u64().unwrap() as usize;
            let end = parameter["end"].as_u64().unwrap() as usize;
            label[start..end].to_owned()
        })
        .collect()
}

#[test]
fn accepts_the_signature_at_an_unfinished_call() {
    let result = signature_help("let s = add(");
    let signature = &result["signature"];
    assert!(
        signature["label"] == "let add(a: i32, b: i32): i32",
        "the declaration's header {result:?}"
    );
    assert!(
        parameters(signature) == ["a: i32", "b: i32"],
        "both parameters {result:?}"
    );
    assert!(signature["active_parameter"] == 0, "the first {result:?}");
    assert!(
        signature["symbol"]["name"] == "add",
        "the callee {result:?}"
    );
}

#[test]
fn accepts_the_current_argument_after_a_comma() {
    for typed in [
        "let s = add(1, ",
        "let s = add(add(1, 2), 3",
        "let s = add(1, 2",
    ] {
        let result = signature_help(typed);
        let signature = &result["signature"];
        assert!(
            signature["active_parameter"] == 1,
            "the second argument in {typed:?} {result:?}"
        );
    }
    // Inside the inner call, the inner call's argument counts.
    let result = signature_help("let s = add(add(1, ");
    assert!(
        result["signature"]["active_parameter"] == 1,
        "the inner call's {result:?}"
    );
}

#[test]
fn accepts_no_signature_outside_a_call() {
    for typed in ["let s = 1", "let s = add(1, 2);", "let s = (1 + "] {
        let result = signature_help(typed);
        assert!(
            result["signature"].is_null(),
            "no call at {typed:?} {result:?}"
        );
    }
}

#[test]
fn accepts_a_method_call_without_its_receiver() {
    let result = signature_help("let q = p.shift(1, ");
    let signature = &result["signature"];
    assert!(
        parameters(signature) == ["dx: i32", "dy: i32"],
        "`this` is the receiver, not an argument {result:?}"
    );
    assert!(signature["active_parameter"] == 1, "`dy` {result:?}");
    // Through the type, the receiver is the first argument (03 §09.01 rule 2).
    let result = signature_help("let q = Point.shift(&p, ");
    let signature = &result["signature"];
    assert!(
        parameters(signature) == ["this", "dx: i32", "dy: i32"],
        "`this` is an argument {result:?}"
    );
    assert!(signature["active_parameter"] == 1, "`dx` {result:?}");
}
