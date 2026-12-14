//! `parallel for` (03 §10.02), run in the interpreter and natively with
//! one, two and eight workers.

use super::*;
use crate::native::{build, run_with_workers, Link};
use crate::opt::Passes;

#[test]
fn accepts_a_parallel_for_over_many_elements() {
    returns(
        "let main(): i64 {\
           let n: usize = 100000;\
           let mut out: Vec<i64> = Vec.new();\
           let mut k: usize = 0;\
           while (k < n) { Vec.push(mut out, 0); k = k + 1; }\
           let scale: i64 = 3;\
           parallel for (let i in 0..n) { out[i] = scale * 2; }\
           parallel for (let c in Slice.chunksMut(mut out, 1000)) { c[0] = c[0] + 1; }\
           let mut total: i64 = 0;\
           for (let x in Slice.sequence(out)) { total = total + x; }\
           return total;\
         }",
        "600100",
    );
}

#[test]
fn accepts_one_abort_report_when_an_iteration_aborts() {
    aborts(
        "@effects(alloc, block, panic) let main(): i32 {\
           let mut out: Vec<i32> = Vec.new();\
           let mut k = 0;\
           while (k < 1000) { Vec.push(mut out, 0); k = k + 1; }\
           let big: i32 = 2147483647;\
           parallel for (let i in 0..1000) { if (i == 700) { out[i] = big + 1; } }\
           return out[0];\
         }",
        "overflow at src/main.sr:1:234",
    );
}

#[test]
fn accepts_a_parallel_for_inside_a_parallel_for() {
    returns(
        "let main(): i64 {\
           let mut out: Vec<i64> = Vec.new();\
           let mut k = 0;\
           while (k < 8) { Vec.push(mut out, 0); k = k + 1; }\
           parallel for (let c in Slice.chunksMut(mut out, 4)) {\
             parallel for (let x in Slice.sequenceMut(c)) { x = 5; }\
           }\
           let mut total: i64 = 0;\
           for (let x in Slice.sequence(out)) { total = total + x; }\
           return total;\
         }",
        "40",
    );
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    /// Each `parallel` run fixture: what it returns natively, at each level
    /// and with each worker count, is its pinned value.
    #[test]
    fn accepts_each_parallel_run_fixture_with_one_two_and_eight_workers() {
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
            .filter(|fixture| {
                fixture["run"]["returns"].is_string() && fixture["concern"] == "parallel"
            })
            .collect();
        crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
            |fixture| {
                let returns = fixture["run"]["returns"].as_str().unwrap();
                let dir = root.join(
                    fixture["source"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("tests/fixtures/conformance/")
                        .trim_end_matches("/src/main.sr"),
                );
                let project = TempProject::new("native-parallel");
                for file in ["src/main.sr", "types/main.srd"] {
                    if let Ok(text) = std::fs::read_to_string(dir.join(file)) {
                        project.write(file, &text);
                    }
                }
                let (did, _) = compare_project(&project).expect("clang is here");
                assert_eq!(did, Did::Returned(returns.to_owned()), "{}", fixture["id"]);
                let exe = project.path().join("program");
                let loaded = load_project(project.path()).unwrap();
                on_large_stack({
                    let exe = exe.clone();
                    move || {
                        let checked = check_project(loaded);
                        build(
                            &checked,
                            "main",
                            "-O2",
                            Passes::for_level("-O2"),
                            &Link::default(),
                            &exe,
                        )
                    }
                })
                .unwrap_or_else(|error| panic!("{}: {error}", fixture["id"]));
                for workers in [1, 2, 8] {
                    let native = run_with_workers(&exe, None, Some(workers)).unwrap();
                    assert_eq!(
                        native.returned().as_deref(),
                        Some(returns),
                        "{} with {workers} workers: {native:?}",
                        fixture["id"]
                    );
                }
            },
        );
        let ran = fixtures.len();
        assert!(ran >= 3, "{ran} parallel run fixtures");
    }
}
