//! Replaying recorded SAI sessions, the stage harness's inputs for the SAI
//! (04 §11.01.01).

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

mod sweep {
    use super::*;
    use crate::driver::on_large_stack;
    use crate::driver::stage_compare::{compare_projects, missing_counterparts, struck_compiler};
    use crate::sai::fuzz_tests::{corpus, declared_names, mutate, requests};
    use crate::test_support::Rng;

    /// Every test of the SAI, the JSON-RPC server and the language server
    /// has a counterpart or a named replacement in `compiler/tests/sai/`,
    /// `compiler/tests/lsp/` or `compiler/tests/jsonrpc.tests.sr`
    /// (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_sai_and_language_server_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read_folder = |folder: &str, suffix: &str| -> Vec<String> {
            let mut paths: Vec<_> = fs::read_dir(root.join(folder))
                .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
                .unwrap_or_default();
            paths.retain(|path: &std::path::PathBuf| path.to_string_lossy().ends_with(suffix));
            paths.sort();
            paths
                .iter()
                .map(|path| fs::read_to_string(path).unwrap())
                .collect()
        };
        let read = |path: &str| fs::read_to_string(root.join(path)).unwrap_or_default();
        let mut rust = read_folder("src/sai/tests", ".rs");
        rust.extend(read_folder("src/lsp/tests", ".rs"));
        rust.push(read("src/sai/fuzz_tests.rs"));
        rust.push(read("src/jsonrpc/tests.rs"));
        let mut struck = read_folder("compiler/tests/sai", ".tests.sr");
        struck.extend(read_folder("compiler/tests/lsp", ".tests.sr"));
        struck.push(read("compiler/tests/jsonrpc.tests.sr"));
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    /// Fuzz cases written as transcripts: a mutated fixture, then every
    /// request about it.
    fn fuzz_transcripts(folder: &std::path::Path, cases: usize) {
        let mut rng = Rng::from_env(0x5eed_5a1f_7a5c_e1e7);
        let corpus = corpus();
        for case in 0..cases {
            let original = &corpus[rng.below(corpus.len())];
            let donor = &corpus[rng.below(corpus.len())].code;
            let types = original.types.clone();
            let code = mutate(&mut rng, &original.code, donor);
            let mut offsets = vec![0, code.len()];
            offsets.extend((0..3).map(|_| rng.below(code.len() + 1)));
            let names = declared_names(&format!("{types}\n{code}"));
            let version = if case % 2 == 0 { "1.0.0" } else { "1.5.0" };
            let mut text = format!(
                "{}\n",
                json!({ "files": { "types/main.srd": types, "src/main.sr": code } })
            );
            for (method, params) in requests("{root}", &names, &types, &code, version, &offsets) {
                text.push_str(&format!(
                    "{}\n",
                    json!({ "method": method, "params": params })
                ));
            }
            fs::write(folder.join(format!("fuzz-{case}.jsonl")), text).unwrap();
        }
    }

    /// The Struck SAI of `compiler/` answers every recorded session of this
    /// one's tests, and fuzz sessions, as this one does (04 §11.01.01).
    #[test]
    fn accepts_the_struck_sai_responses_equal_to_these() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let folder = crate::test_support::TempProject::new("sai-transcripts");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["sai::tests::", "--skip", "sweep::", "--test-threads", "8"])
            .env("STRUCK_SAI_RECORD", folder.path())
            .env_remove("STRUCK_COMPARE")
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "the SAI tests failed while recording");
        fuzz_transcripts(folder.path(), 64);
        let mut transcripts: Vec<_> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "jsonl")
            })
            .collect();
        transcripts.sort();
        let failures = compare_projects(&compiler.path, "sai", &transcripts, |path| {
            on_large_stack(|| crate::sai::transcript::replay(path))
        });
        assert!(
            failures.is_empty(),
            "the Struck SAI differs on {} of {} transcripts:\n{}",
            failures.len(),
            transcripts.len(),
            failures.join("\n")
        );
    }
}
