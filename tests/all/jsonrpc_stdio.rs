use crate::common;

use common::TempProject;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// A project with one record and one function.
fn temp_project() -> TempProject {
    let project = TempProject::new("stdio");
    project.write("types/main.srd", "type Point = { x: i32; }");
    project.write("src/main.sr", "export let value(): i32 { return 1; }");
    project
}

#[test]
fn accepts_every_method_of_the_executable_over_protocol_only_stdout() {
    let project = temp_project();
    let root = project.0.to_string_lossy();
    let requests = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "sai.initialize",
            "params": { "supported_schema_versions": ["1.0.0"] }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "symbol.resolve",
            "params": { "module": "main", "name": "value" }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "symbol.inspect",
            "params": {
                "symbol": { "module": "main", "name": "value", "kind": "function" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "type.inspect",
            "params": { "type": { "module": "main", "name": "Point" } }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "code.check",
            "params": { "project_root": root }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "code.explain",
            "params": { "diagnostic_code": "T0002" }
        }),
    ];
    let input = requests
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_struck"))
        .arg("--stdio")
        .current_dir(&project.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());

    let responses = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(responses.len(), 6);
    for (index, response) in responses.iter().enumerate() {
        assert_eq!(response["id"], (index + 1) as u64);
        assert!(response.get("result").is_some());
        assert_eq!(response["result"]["meta"]["truncated"], false);
    }
    assert_eq!(responses[0]["result"]["schema_version"], "1.0.0");
    assert_eq!(responses[1]["result"]["symbol"]["name"], "value");
    assert_eq!(responses[2]["result"]["signature"]["result"]["name"], "i32");
    assert_eq!(responses[3]["result"]["kind"], "record");
    assert_eq!(
        responses[4]["result"]["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
    assert_eq!(responses[5]["result"]["code"], "T0002");
}

#[test]
fn accepts_disk_project_fixtures_that_match_golden_sai_results() {
    let fixture_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sai");
    for (project_name, golden) in [
        (
            "valid",
            include_str!("../fixtures/sai/golden/valid-check.json"),
        ),
        (
            "invalid",
            include_str!("../fixtures/sai/golden/invalid-check.json"),
        ),
    ] {
        let project_root = fixture_root.join(project_name);
        let sai = struck_lang::sai::Sai::new(&project_root);
        let result = sai
            .dispatch(
                "code.check",
                json!({ "project_root": project_root.to_string_lossy() }),
            )
            .unwrap();
        // The snapshot hashes the compiler version too, so the golden
        // leaves it out.
        let mut stripped = result.clone();
        let snapshot = stripped["meta"]
            .as_object_mut()
            .and_then(|meta| meta.remove("snapshot"))
            .unwrap_or_default();
        assert_eq!(snapshot.as_str().map(str::len), Some(32), "{result}");
        assert_eq!(stripped, serde_json::from_str::<Value>(golden).unwrap());
        assert_eq!(
            result,
            sai.dispatch(
                "code.check",
                json!({ "project_root": project_root.to_string_lossy() }),
            )
            .unwrap()
        );
    }

    let sai = struck_lang::sai::Sai::new(fixture_root.join("valid"));
    let mut initialization = sai
        .dispatch(
            "sai.initialize",
            json!({ "supported_schema_versions": ["1.0.0"] }),
        )
        .unwrap();
    // Each release moves the compiler version, so the golden leaves it out.
    let version = initialization
        .as_object_mut()
        .and_then(|fields| fields.remove("compiler_version"));
    assert_eq!(
        version.as_ref().and_then(Value::as_str),
        Some(env!("CARGO_PKG_VERSION")),
        "{initialization}"
    );
    assert_eq!(
        initialization,
        serde_json::from_str::<Value>(include_str!("../fixtures/sai/golden/initialize.json"))
            .unwrap()
    );
}

// Found by fuzzing SAI: deeply nested code overflowed the server's stack and
// killed the process. Every request must get an answer, and the server must
// keep running.
#[test]
fn accepts_deeply_nested_code_without_a_crash() {
    let project = temp_project();
    let root = project.0.to_string_lossy();
    let shapes: Vec<(&str, String)> = common::deep_sources(250)
        .into_iter()
        .chain(common::deep_sources(10_000))
        .collect();
    let input = shapes
        .iter()
        .enumerate()
        .map(|(id, (_, source))| {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": "code.check",
                "params": {
                    "project_root": root,
                    "sources": [{ "path": "src/main.sr", "source": source }]
                }
            })
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_struck"))
        .arg("--stdio")
        .current_dir(&project.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Write from another thread: the input is several megabytes, and the
    // server's replies would fill the stdout pipe before it was all sent.
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(
        output.status.success(),
        "server died: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let answered = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| serde_json::from_str::<Value>(line).unwrap()["result"].is_object())
        .count();
    assert_eq!(answered, shapes.len());
}
