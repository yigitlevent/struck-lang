//! JSON (02 §07.06.22), natively as the interpreter runs it.

use super::*;

mod sweep {
    use super::*;

    /// Each JSON fixture gives its pinned result and prints the same
    /// lines natively.
    #[test]
    fn accepts_each_json_fixture_natively() {
        compare_concern("json", 4);
    }
}

/// The manifest of every example reads and writes back unchanged with
/// two spaces of indent (02 §07.06.22), in both runs.
#[test]
fn accepts_each_manifest_written_back_unchanged() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut inputs = RunInputs::default();
    for entry in std::fs::read_dir(root.join("examples")).unwrap() {
        let manifest = entry.unwrap().path().join("struck.json");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            let name = format!("m{}.json", inputs.files.len());
            inputs.files.insert(name, text);
        }
    }
    assert!(
        inputs.files.len() >= 4,
        "the manifests: {:?}",
        inputs.files.keys()
    );
    let project = TempProject::with_source(
        "native-json-manifests",
        "let main(): usize {\
           let mut same: usize = 0;\
           let mut i: usize = 0;\
           let mut more = true;\
           while (more) {\
             match (File.readText(\"m{i}.json\")) {\
               | .Ok(text) => {\
                   let written: String = Json.parse(text) |> Result.unwrap() |> writeIndented(2) |> Result.unwrap();\
                   if (written == text.trimEnd()) {\
                     same = same + 1;\
                   }\
                   else {\
                     print(written);\
                   }\
                 }\
               | .Err(error) => { more = false; }\
             };\
             i = i + 1;\
           }\
           return same;\
         }",
    );
    if let Some((did, first, second)) = compare_given(&project, None, &inputs) {
        assert_eq!(
            did,
            Did::Returned(inputs.files.len().to_string()),
            "{first:?} {second:?}"
        );
    }
}
