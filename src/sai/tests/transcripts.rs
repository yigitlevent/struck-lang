//! Replaying recorded SAI sessions (04 §11.01.01).

use super::*;

#[test]
fn accepts_a_replayed_transcript_with_the_folder_written_root() {
    let folder = crate::test_support::TempProject::new("sai-transcript");
    let transcript = folder.path().join("session.jsonl");
    let lines = [
        json!({ "files": { "types/main.srd": "", "src/main.sr": "let main(): i32 { return 1; }\n" } }),
        json!({ "method": "sai.initialize", "params": { "supported_schema_versions": ["1.5.0"], "project_root": "{root}" } }),
        json!({ "method": "code.check", "params": { "project_root": "{root}" } }),
        json!({ "method": "no.such_method", "params": {} }),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(&transcript, text).unwrap();
    let replayed = crate::sai::transcript::replay(&transcript);
    let heads: Vec<&str> = replayed
        .lines()
        .filter(|line| line.starts_with("== "))
        .collect();
    assert_eq!(
        heads,
        ["== sai.initialize", "== code.check", "== no.such_method"],
        "one response a request {replayed}"
    );
    assert!(
        replayed.contains("\"error\":\"method not found\""),
        "an unknown method's error {replayed}"
    );
    assert!(
        !replayed.contains("struck-sai-replay") && !replayed.contains("\"snapshot\""),
        "no folder or snapshot {replayed}"
    );
}
