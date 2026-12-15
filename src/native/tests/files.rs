//! Files (02 §07.06.21), natively as the interpreter runs them: a native
//! run starts in a folder holding the run's files, and the files it makes
//! or changes are compared with the interpreter's.

use super::*;

mod sweep {
    use super::*;

    /// Each file fixture gives its pinned result and changes the same
    /// files natively.
    #[test]
    fn accepts_each_file_fixture_natively() {
        if !clang_available() {
            eprintln!("skipping native runs: clang is not on PATH");
            return;
        }
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
                .unwrap();
        let fixtures: Vec<&serde_json::Value> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| fixture["run"].is_object() && fixture["concern"] == "files")
            .collect();
        assert!(fixtures.len() >= 7, "the file fixtures: {}", fixtures.len());
        crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
            |fixture| {
                let dir = root.join(
                    fixture["source"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("tests/fixtures/conformance/")
                        .trim_end_matches("/src/main.sr"),
                );
                let inputs: RunInputs = std::fs::read_to_string(dir.join("inputs.json"))
                    .map(|text| serde_json::from_str(&text).unwrap())
                    .unwrap_or_default();
                let project = TempProject::new("native-files");
                project.write(
                    "src/main.sr",
                    &std::fs::read_to_string(dir.join("src/main.sr")).unwrap(),
                );
                let pinned = fixture["run"]["returns"].as_str().unwrap_or_default();
                if let Some((did, _, _)) = compare_given(&project, None, &inputs) {
                    assert_eq!(did, Did::Returned(pinned.to_owned()), "{}", fixture["id"]);
                }
            },
        );
    }
}
