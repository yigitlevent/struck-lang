use super::*;

#[test]
fn accepts_union_matches_with_payloads_and_literals() {
    let got = returns(
        "type Shape = | Circle { radius: i32 } | Square { side: i32 } | Empty;",
 "let area(move shape: Shape): i32 {\
           return match (shape) {\
             Circle { radius } => { 3 * radius * radius }\
             Square s => { s.side * s.side }\
             Empty => { 0 }\
           };\
         }\
         let main(): i32 {\
           return area(Shape.Circle { radius: 2; }) + area(Shape.Square { side: 3; }) + area(Shape.Empty);\
         }",
    );
    assert_eq!(got, "21", "12 + 9 + 0 {got:?}");
}

#[test]
fn accepts_partial_application() {
    let got = returns(
        "",
        "let sub(a: i32, b: i32): i32 { return a - b; }\
         let main(): i32 { let fromTen = sub(10, $); return fromTen(3); }",
    );
    assert_eq!(got, "7", "{got:?}");
}

#[test]
fn accepts_recursion_and_references() {
    let got = returns(
        "",
        "let fact(n: i64): i64 { return if (n <= 1) { 1 } else { n * fact(n - 1) }; }\
         let bump(mut slot: i64) { slot = slot + 1; }\
         let main(): i64 { let mut n = fact(10); bump(mut n); let r: View<i64> = n; return r; }",
    );
    assert_eq!(got, "3628801", "{got:?}");
}

#[test]
fn accepts_globals_nested_functions_wrapping_and_anonymous_variants() {
    let got = returns(
        "type Shape = | Circle { radius: i32 } | { side: i32 }",
 "let BASE = 100;\
         let measure(move shape: Shape): i32 { return match (shape) { Circle c => { c.radius } { side } => { side } }; }\
         let main(): i32 {\
           let twice(n: i32): i32 { return n * 2; }\
           let w = Wrapping { value: 250u8; } + Wrapping { value: 10u8; };\
           let square: Shape = { side: 3; };\
           let four = 4u8;\
           return BASE + twice(measure(move square)) + rank(w.value.cmp(four));\
         }\
         let rank(move order: Ordering): i32 { return match (order) { Less => { 1 } Equal => { 2 } Greater => { 3 } }; }",
    );
    assert_eq!(got, "108", "100 + 6 + rank(4 vs 4) {got:?}");
}

#[test]
fn accepts_nested_values_destroyed_after_their_owner_in_reverse_declaration_order() {
    let (_, log) = drops(
        "type Pair = { a: Guard; b: Guard; } impl Pair = { let drop(mut this): unit; }",
        "impl Pair = { let drop(this) { } }\
         let main(): i32 { let pair = Pair { b: Guard { id: 1; }; a: Guard { id: 2; }; }; return 0; }",
    );
    assert_eq!(
        log,
        [
            "Pair { a: Guard { id: 2 }, b: Guard { id: 1 } }",
            "Guard { id: 1 }",
            "Guard { id: 2 }"
        ],
        "{log:?}"
    );
}

#[test]
fn accepts_a_moved_value_destroyed_by_its_new_owner_only() {
    let (_, log) = drops(
        "",
        "let consume(move guard: Guard) { }\
         let main(): i32 { let a = Guard { id: 1; }; let b = Guard { id: 2; }; consume(move a); return 0; }",
    );
    assert_eq!(log, ["Guard { id: 1 }", "Guard { id: 2 }"], "{log:?}");
}

/// A conformance fixture's `run` expectation in `manifest.json`: what `main`
/// returns or the abort report, and the destruction log.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedRun {
    #[serde(default)]
    returns: Option<String>,
    #[serde(default)]
    aborts: Option<String>,
    /// The code `Process.exit` ended the run with (02 §07.06.10).
    #[serde(default)]
    exits: Option<i32>,
    #[serde(default)]
    destroyed: Vec<String>,
    /// The allocation budget the run has, if any.
    #[serde(default)]
    budget: Option<usize>,
    /// Each `print` message, in call order.
    #[serde(default)]
    printed: Vec<String>,
    /// The bytes written to standard output, as text (02 §07.06.09).
    #[serde(default)]
    output: String,
    /// Each line written to standard error, in order.
    #[serde(default)]
    errors: Vec<String>,
    /// Each file the run made or changed, with its text, by path
    /// (04 §11.01.06 "Run inputs").
    #[serde(default)]
    changed_files: std::collections::BTreeMap<String, String>,
    /// The run reads the fixture's `inputs.json` (04 §11.01.06 "Run
    /// inputs"), so the pin depends on that file.
    #[serde(default)]
    inputs: bool,
}

/// The inputs of the fixture in `dir`: its `inputs.json`, or `None` when it
/// has none. A field the file doesn't know is an error.
fn fixture_inputs(dir: &std::path::Path) -> Result<Option<RunInputs>, String> {
    let path = dir.join("inputs.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[test]
fn accepts_a_fixture_with_run_inputs() {
    let project = TempProject::new("fixture-inputs");
    project.write(
        "inputs.json",
        r#"{ "lines": ["4", "quit"], "files": { "data/orbits.txt": "mercury 0.39\n" },
             "arguments": ["--fast"], "environment": { "HOME": "/home/test" },
             "clock": { "start": 0, "step": 1000 }, "entropy": 7 }"#,
    );
    let inputs = fixture_inputs(project.path());
    let lines = inputs
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(|inputs| inputs.lines.clone());
    assert_eq!(
        lines,
        Some(vec!["4".to_owned(), "quit".to_owned()]),
        "{inputs:?}"
    );
    let empty = TempProject::new("fixture-no-inputs");
    assert_eq!(fixture_inputs(empty.path()), Ok(None));
}

#[test]
fn rejects_run_inputs_with_an_unknown_field() {
    let project = TempProject::new("fixture-bad-inputs");
    project.write("inputs.json", r#"{ "lines": [], "stdin": "4" }"#);
    let error = fixture_inputs(project.path()).err().unwrap_or_default();
    assert!(
        error.contains("inputs.json") && error.contains("unknown field `stdin`"),
        "{error:?}"
    );
}

/// Whether `run` is what the fixture `id` pins: its return or abort report,
/// its destruction log and what it printed.
fn check_pinned_run(id: &str, expected: &ExpectedRun, run: &Run) -> Result<(), String> {
    match (&expected.returns, &expected.aborts) {
        (Some(value), _) if run.outcome != Outcome::Returned(value.clone()) => {
            return Err(format!(
                "{id}: main's return: expected {value:?}, got {:?}",
                run.outcome
            ));
        }
        (_, Some(report)) if run.report.as_deref() != Some(report.as_str()) => {
            return Err(format!(
                "{id}: abort report: expected {report:?}, got {:?} ({:?})",
                run.report, run.outcome
            ));
        }
        _ => {}
    }
    if let Some(code) = expected.exits {
        if run.outcome != Outcome::Exited(code) {
            return Err(format!(
                "{id}: exit: expected {code}, got {:?}",
                run.outcome
            ));
        }
    }
    if run.destroyed != expected.destroyed {
        return Err(format!(
            "{id}: destruction log: expected {:?}, got {:?}",
            expected.destroyed, run.destroyed
        ));
    }
    if run.printed != expected.printed {
        return Err(format!(
            "{id}: printed: expected {:?}, got {:?}",
            expected.printed, run.printed
        ));
    }
    if run.output != expected.output {
        return Err(format!(
            "{id}: standard output: expected {:?}, got {:?}",
            expected.output, run.output
        ));
    }
    if run.errors != expected.errors {
        return Err(format!(
            "{id}: standard error: expected {:?}, got {:?}",
            expected.errors, run.errors
        ));
    }
    let changed: std::collections::BTreeMap<String, String> =
        run.changed_files.iter().cloned().collect();
    if changed != expected.changed_files {
        return Err(format!(
            "{id}: changed files: expected {:?}, got {changed:?}",
            expected.changed_files
        ));
    }
    Ok(())
}

/// Fills in, with `STRUCK_BLESS=1` set, the `returns`/`aborts` and
/// `destroyed` pins of every fixture that already has a `run` key — which
/// can be `"run": {}`. Choosing to pin a run stays a manual decision.
fn run_pinned_by_bless(
    id: &str,
    run: &Run,
    budget: Option<usize>,
    inputs: bool,
) -> serde_json::Value {
    let (kind, value): (&str, serde_json::Value) = match &run.outcome {
        Outcome::Returned(value) => ("returns", value.clone().into()),
        Outcome::Exited(code) => ("exits", (*code).into()),
        Outcome::Aborted(_) => {
            let report = run
                .report
                .clone()
                .unwrap_or_else(|| panic!("{id}: an abort must have a report to pin"));
            ("aborts", report.into())
        }
        Outcome::Unsupported(why) => panic!("{id}: the interpreter cannot pin this run yet: {why}"),
        Outcome::Fault(why) => panic!("{id}: the interpreter faulted on a checked program: {why}"),
        Outcome::Limit(limit) => panic!("{id}: a fixture's run has no limit: {limit:?}"),
    };
    let mut pin = serde_json::json!({ kind: value, "destroyed": run.destroyed });
    if !run.printed.is_empty() {
        pin["printed"] = run.printed.clone().into();
    }
    if !run.output.is_empty() {
        pin["output"] = run.output.clone().into();
    }
    if !run.errors.is_empty() {
        pin["errors"] = run.errors.clone().into();
    }
    if !run.changed_files.is_empty() {
        let files: serde_json::Map<String, serde_json::Value> = run
            .changed_files
            .iter()
            .map(|(path, text)| (path.clone(), text.clone().into()))
            .collect();
        pin["changed_files"] = files.into();
    }
    if let Some(budget) = budget {
        pin["budget"] = budget.into();
    }
    if inputs {
        pin["inputs"] = true.into();
    }
    pin
}

fn bless_run_pins(blessed: &str, old_text: &str, path: &std::path::Path) {
    if std::env::var("STRUCK_BLESS").ok().as_deref() != Some("1") {
        return;
    }
    std::fs::write(path, blessed)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", path.display()));
    let changed = crate::manifest::changed_fixtures(old_text, blessed);
    if changed.is_empty() {
        println!("bless: every run pin was already correct");
    } else {
        println!("bless: re-pinned the runs of {}", changed.join(", "));
    }
}

#[test]
fn accepts_an_empty_run_pin_for_blessing_to_fill() {
    let parsed = serde_json::from_value::<ExpectedRun>(serde_json::json!({}));
    assert!(
        parsed.is_ok(),
        "`\"run\": {{}}` must parse so a blessing can fill it, got {:?}",
        parsed.err()
    );
}

#[test]
fn accepts_a_pipeline_stage_whose_placeholder_takes_the_piped_value() {
    let got = returns(
        "type Scale = { by: i32; }\
         impl Scale = { let apply(this, a: i32, b: i32): i32; }",
        "impl Scale = { let apply(this, a, b) { return (a - b) * this.by; } }\
         let sub(a: i32, b: i32): i32 { return a - b; }\
         let main(): i32 {\
           let scale = Scale { by: 10; };\
           let a = 3 |> sub(10, $);\
           let b = 3 |> sub(10);\
           let c = 2 |> scale.apply(5, $);\
           return a * 100 + b + c;\
         }",
    );
    assert_eq!(got, "723", "`x |> f(a, $)` is `f(a, x)`, got {got:?}");
}

// A fixture whose `printed` pin differs from the run fails.
#[test]
fn rejects_a_run_pin_with_the_wrong_printed_messages() {
    let run = Run {
        outcome: Outcome::Returned("0".to_owned()),
        report: None,
        destroyed: Vec::new(),
        printed: vec!["hello".to_owned()],
        output: String::new(),
        errors: Vec::new(),
        short_of_memory: None,
        steps_left: None,
        changed_files: Vec::new(),
    };
    let pin = |printed: serde_json::Value| -> ExpectedRun {
        serde_json::from_value(serde_json::json!({ "returns": "0", "printed": printed })).unwrap()
    };
    assert!(check_pinned_run("ok", &pin(serde_json::json!(["hello"])), &run).is_ok());
    let wrong = check_pinned_run("bad", &pin(serde_json::json!(["bye"])), &run);
    assert!(
        wrong.is_err_and(|why| why.contains("printed")),
        "a wrong `printed` must fail"
    );
}

// A fixture whose `output` or `errors` pin differs from the run fails:
// standard output and standard error are pinned apart from `print`.
#[test]
fn rejects_a_run_pin_with_the_wrong_standard_output_or_error() {
    let run = Run {
        outcome: Outcome::Returned("0".to_owned()),
        report: None,
        destroyed: Vec::new(),
        printed: Vec::new(),
        output: "hi\n".to_owned(),
        errors: vec!["bad input".to_owned()],
        short_of_memory: None,
        steps_left: None,
        changed_files: Vec::new(),
    };
    let pin = |output: &str, errors: &[&str]| -> ExpectedRun {
        serde_json::from_value(
            serde_json::json!({ "returns": "0", "output": output, "errors": errors }),
        )
        .unwrap()
    };
    assert!(check_pinned_run("ok", &pin("hi\n", &["bad input"]), &run).is_ok());
    let output = check_pinned_run("bad", &pin("hi", &["bad input"]), &run);
    assert!(
        output.is_err_and(|why| why.contains("standard output")),
        "a wrong `output` must fail"
    );
    let errors = check_pinned_run("bad", &pin("hi\n", &[]), &run);
    assert!(
        errors.is_err_and(|why| why.contains("standard error")),
        "a wrong `errors` must fail"
    );
}

// A fixture whose `changed_files` pin differs from the files the run made
// or changed fails (04 §11.01.06 "Run inputs").
#[test]
fn rejects_a_run_pin_with_the_wrong_changed_files() {
    let run = Run {
        outcome: Outcome::Returned("0".to_owned()),
        report: None,
        destroyed: Vec::new(),
        printed: Vec::new(),
        output: String::new(),
        errors: Vec::new(),
        short_of_memory: None,
        steps_left: None,
        changed_files: vec![("out.txt".to_owned(), "done".to_owned())],
    };
    let pin = |files: serde_json::Value| -> ExpectedRun {
        serde_json::from_value(serde_json::json!({ "returns": "0", "changed_files": files }))
            .unwrap()
    };
    assert!(check_pinned_run("ok", &pin(serde_json::json!({ "out.txt": "done" })), &run).is_ok());
    let wrong = check_pinned_run("bad", &pin(serde_json::json!({ "out.txt": "half" })), &run);
    assert!(
        wrong.is_err_and(|why| why.contains("changed files")),
        "a wrong `changed_files` must fail"
    );
    let none = check_pinned_run("bad", &pin(serde_json::json!({})), &run);
    assert!(none.is_err(), "a file the pin leaves out must fail");
}

// A raw pointer is a place the interpreter made (02 §06.06): an address
// from C can't reach it, because a foreign call doesn't run here.
#[test]
fn rejects_running_a_foreign_call_that_gives_a_pointer() {
    let run = run_main(
        "",
        "extern \"C\" { @effects() import let cGive(): Option<Pointer<i32>>; }
        let main(): i32 {
            unsafe {
                if (cGive() is .Some(p)) { return Pointer.read(p); }
            }
            return 0;
        }",
    );
    assert!(
        matches!(&run.outcome, Outcome::Unsupported(_)),
        "the foreign call doesn't run {:?}",
        run.outcome
    );
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    #[test]
    fn accepts_conformance_fixtures_that_pin_a_run() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let manifest_path = root.join("manifest.json");
        let raw = std::fs::read_to_string(&manifest_path).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let bless = std::env::var("STRUCK_BLESS").ok().as_deref() == Some("1");
        let fixtures: Vec<&serde_json::Value> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| fixture.get("run").is_some())
            .filter(|fixture| crate::manifest::selected(fixture["id"].as_str().unwrap()))
            .collect();
        let outcomes = crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap().to_owned(),
            |fixture| {
                let expected = &fixture["run"];
                let id = fixture["id"].as_str().unwrap();
                let expected: ExpectedRun = serde_json::from_value(expected.clone())
                    .unwrap_or_else(|error| panic!("{id}: bad `run`: {error}"));
                if !bless {
                    let pinned = [
                        expected.returns.is_some(),
                        expected.aborts.is_some(),
                        expected.exits.is_some(),
                    ];
                    assert!(
                        pinned.iter().filter(|&&pinned| pinned).count() == 1,
                        "{id}: `run` pins exactly one of `returns`, `aborts` and `exits`"
                    );
                }
                let source = fixture["source"].as_str().unwrap();
                let dir = source
                    .strip_prefix("tests/fixtures/conformance/")
                    .and_then(|path| path.strip_suffix("/src/main.sr"))
                    .unwrap_or_else(|| panic!("{id}: a run fixture needs src/main.sr"));
                let given =
                    fixture_inputs(&root.join(dir)).unwrap_or_else(|why| panic!("{id}: {why}"));
                if !bless && given.is_some() != expected.inputs {
                    panic!(
                            "{id}: the pin's `inputs: true` and the fixture's `inputs.json` go together; \
                             re-bless after adding or removing the file"
                        );
                }
                let has_inputs = given.is_some();
                let given = given.unwrap_or_default();
                let project = TempProject::new("conformance-run");
                project.copy_fixture(&root.join(dir));
                let limits = Limits {
                    budget: expected.budget,
                    ..Limits::default()
                };
                let run = run_project_given(&project, limits, &given);
                // A second run of a fresh copy must match the
                // first byte for byte: its outcome, report and destruction log.
                let again = TempProject::new("conformance-run");
                again.copy_fixture(&root.join(dir));
                assert_eq!(
                    format!("{run:?}"),
                    format!("{:?}", run_project_given(&again, limits, &given)),
                    "{id}: repeated runs must be byte-identical"
                );
                // Iterations of a `parallel for` run in no order (03 §10.02): last
                // to first, the result and what was destroyed and printed are the
                // same, though the log's order may differ.
                let text = std::fs::read_to_string(root.join(source)).unwrap_or_default();
                if text.contains("parallel for") {
                    let reversed = run_project_given(
                        &again,
                        Limits {
                            reverse_parallel: true,
                            ..limits
                        },
                        &given,
                    );
                    let sorted = |log: &[String]| {
                        let mut log = log.to_vec();
                        log.sort();
                        log
                    };
                    assert_eq!(
                        format!("{:?}", run.outcome),
                        format!("{:?}", reversed.outcome),
                        "{id}: a `parallel for` run last to first gives another result"
                    );
                    assert_eq!(sorted(&run.destroyed), sorted(&reversed.destroyed), "{id}");
                    assert_eq!(sorted(&run.printed), sorted(&reversed.printed), "{id}");
                }
                if !bless {
                    if let Err(why) = check_pinned_run(id, &expected, &run) {
                        panic!("{why}");
                    }
                    return None;
                }
                Some((
                    id.to_owned(),
                    crate::manifest::FixtureActual {
                        run: Some(run_pinned_by_bless(id, &run, expected.budget, has_inputs)),
                        ..Default::default()
                    },
                ))
            },
        );
        let ran = outcomes.len();
        let actual: std::collections::BTreeMap<_, _> = outcomes.into_iter().flatten().collect();
        if bless {
            let blessed = crate::manifest::bless(&raw, &actual);
            bless_run_pins(&blessed, &raw, &manifest_path);
        }
        let filtered = std::env::var("STRUCK_CONFORMANCE_ONLY").is_ok_and(|only| !only.is_empty());
        assert!(
            filtered || ran >= 3,
            "at least three fixtures pin a run, got {ran}"
        );
    }

    // Every valid fixture whose `main` runs pins its run (04 §11.01.06
    // "What it runs"): what a program does is pinned, not only that a
    // native build agrees with the interpreter. A fixture that calls C
    // through `extern` doesn't run in the interpreter.
    #[test]
    fn accepts_a_run_pin_on_every_fixture_that_runs() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
                .unwrap();
        let unpinned: Vec<&str> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| fixture["mode"] == "valid" && fixture.get("run").is_none())
            .filter(|fixture| {
                let source = fixture["source"].as_str().unwrap();
                let text = std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(source),
                )
                .unwrap_or_default();
                let types = std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join(source.replace("/src/main.sr", "/types/main.srd")),
                )
                .unwrap_or_default();
                let runs = text.contains("let main()");
                let calls_c = text.contains("extern") || types.contains("extern");
                runs && !calls_c
            })
            .map(|fixture| fixture["id"].as_str().unwrap())
            .collect();
        assert!(
            unpinned.is_empty(),
            "these fixtures run but pin no `run`: {unpinned:?}"
        );
    }
}
