use super::*;

#[test]
fn rejects_initializing_version_and_unknown_parameter_fields() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let result = call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["0.9.0", "1.3.0", "1.4.0"] }),
    );
    assert_eq!(result["schema_version"], "1.4.0");
    assert_eq!(SCHEMA_VERSION, "1.11.0");
    // A 1.3.0 client still negotiates 1.3.0.
    let older = call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.3.0"] }),
    );
    assert_eq!(older["schema_version"], "1.3.0");
    assert_eq!(result["compiler_version"], crate::VERSION);
    assert_eq!(result["methods"].as_array().unwrap().len(), 28);
    assert_eq!(result["limits"]["default_output_budget"]["max_items"], 200);
    assert_eq!(result["meta"]["truncated"], false);
    assert!(matches!(
        sai.dispatch(
            "sai.initialize",
            json!({ "supported_schema_versions": ["1.0.0"], "extra": true })
        ),
        Err(SaiCallError::InvalidParams(_))
    ));
    let Err(SaiCallError::Operation(error)) = sai.dispatch(
        "sai.initialize",
        json!({ "supported_schema_versions": ["0.9.0"] }),
    ) else {
        panic!("expected unsupported-version error");
    };
    assert_eq!(error.sai_code, "sai.unsupported_version");

    let typed = sai
        .call(SaiRequest::Initialize(InitializeParams {
            supported_schema_versions: vec![SCHEMA_VERSION.to_owned()],
            client: None,
            project_root: None,
            expected_snapshot: None,
        }))
        .unwrap();
    assert!(matches!(typed, SaiResponse::Initialize(_)));
}

// The session root is set once, at initialize time.
#[test]
fn accepts_initialize_sets_the_session_root_for_every_method() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let elsewhere = temp_project("", "let unrelated() { }");
    let sai = sai(&elsewhere);
    call(
        &sai,
        "sai.initialize",
        json!({
            "supported_schema_versions": ["1.3.0"],
            "project_root": project.0.to_string_lossy()
        }),
    );
    let point = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Point" } }),
    );
    assert_eq!(point["kind"], "record");
    let checked = call(&sai, "code.check", json!({}));
    assert_eq!(
        checked["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
}

#[test]
fn rejects_initialize_unusable_roots() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let relative = sai.dispatch(
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.3.0"], "project_root": "relative/root" }),
    );
    assert!(
        matches!(relative, Err(SaiCallError::InvalidParams(_))),
        "{relative:?}"
    );
    let missing = sai.dispatch(
        "sai.initialize",
        json!({
            "supported_schema_versions": ["1.3.0"],
            "project_root": project.0.join("missing").to_string_lossy()
        }),
    );
    assert!(
        format!("{missing:?}").contains("project.not_found"),
        "{missing:?}"
    );
    // A rejected root leaves the session root unchanged.
    let checked = call(&sai, "code.check", json!({}));
    assert_eq!(
        checked["checked_files"],
        json!(["src/main.sr", "types/main.srd"])
    );
}

#[test]
fn rejects_code_check_a_root_other_than_the_session_root() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let other = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let error = sai
        .dispatch(
            "code.check",
            json!({ "project_root": other.0.to_string_lossy() }),
        )
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("project.root_mismatch"),
        "{error:?}"
    );
}

// An unchanged project is not checked again.
fn parses_during(run: impl FnOnce()) -> usize {
    let before = crate::parser::PARSE_COUNT.with(std::cell::Cell::get);
    run();
    crate::parser::PARSE_COUNT.with(std::cell::Cell::get) - before
}

#[test]
fn accepts_two_identical_checks_parse_each_file_once() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let parsed = parses_during(|| {
        let first = call(&sai, "code.check", json!({}));
        let second = call(&sai, "code.check", json!({}));
        assert_eq!(first, second);
        call(
            &sai,
            "symbol.resolve",
            json!({ "module": "main", "name": "add" }),
        );
    });
    // types/main.srd, src/main.sr and the prelude's two modules.
    assert_eq!(parsed, 4);
}

#[test]
fn accepts_a_changed_file_is_checked_again() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    call(&sai, "code.check", json!({}));
    std::fs::write(
        project.0.join("src/main.sr"),
        "export let add(left: i32, right: i32): i32 { return left - right; }",
    )
    .unwrap();
    let parsed = parses_during(|| {
        call(&sai, "code.check", json!({}));
    });
    // Both project files and the prelude's two modules.
    assert_eq!(parsed, 4);
    let overlaid = parses_during(|| {
        call(
            &sai,
            "code.check",
            json!({ "sources": [{ "path": "src/main.sr", "source": "let f(): i32 { return 1; }" }] }),
        );
    });
    assert_eq!(overlaid, 4);
}

fn sai_error(sai: &Sai, method: &str, params: Value) -> SaiError {
    match sai.dispatch(method, params) {
        Err(SaiCallError::Operation(error)) => error,
        other => panic!("expected an SAI error from {method}, got {other:?}"),
    }
}

#[test]
fn accepts_negotiating_1_5_0_and_gives_every_result_its_snapshot() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let init = call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.4.0", "1.5.0"] }),
    );
    assert_eq!(init["schema_version"], "1.5.0");
    let snapshot = init["meta"]["snapshot"].as_str().unwrap().to_owned();
    for (method, params) in [
        ("symbol.resolve", json!({ "module": "main", "name": "add" })),
        (
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": "add", "kind": "function" } }),
        ),
        (
            "type.inspect",
            json!({ "type": { "module": "main", "name": "Point" } }),
        ),
        (
            "layout.inspect",
            json!({ "type": { "module": "main", "name": "Point" }, "target": crate::layout::default_target().triple }),
        ),
        ("code.check", json!({})),
        ("code.explain", json!({ "diagnostic_code": "T0002" })),
        ("code.fix", json!({})),
    ] {
        let result = call(&sai, method, params);
        assert_eq!(
            result["meta"]["snapshot"],
            json!(snapshot),
            "{method}: {result}"
        );
    }
    // An overlay is part of the state a result saw.
    let overlaid = call(
        &sai,
        "code.check",
        json!({ "sources": [{ "path": "src/extra.sr", "source": "let f() { }" }] }),
    );
    assert_ne!(overlaid["meta"]["snapshot"], json!(snapshot), "{overlaid}");
    // A 1.4.0 client gets no snapshot.
    let older = initialize_at(&sai, "1.4.0");
    assert!(older["meta"].get("snapshot").is_none(), "{older}");
    let checked = call(&sai, "code.check", json!({}));
    assert!(checked["meta"].get("snapshot").is_none(), "{checked}");
}

#[test]
fn rejects_a_request_whose_expected_snapshot_is_stale() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.5.0");
    let point = json!({ "module": "main", "name": "Point" });
    let snapshot = call(&sai, "code.check", json!({}))["meta"]["snapshot"].clone();
    let current = call(
        &sai,
        "type.inspect",
        json!({ "type": point, "expected_snapshot": snapshot }),
    );
    assert_eq!(current["meta"]["snapshot"], snapshot, "{current}");
    project.write(
        "src/main.sr",
        "export let add(left: i32, right: i32): i32 { return right + left; }",
    );
    let now = call(&sai, "code.check", json!({}))["meta"]["snapshot"].clone();
    assert_ne!(now, snapshot);
    let error = sai_error(
        &sai,
        "type.inspect",
        json!({ "type": point, "expected_snapshot": snapshot }),
    );
    assert_eq!(error.sai_code, "snapshot.mismatch");
    assert_eq!(
        error.details,
        json!({ "expected": snapshot, "current": now })
    );
    let error = sai_error(&sai, "code.fix", json!({ "expected_snapshot": snapshot }));
    assert_eq!(error.sai_code, "snapshot.mismatch");
}

#[test]
fn rejects_a_continuation_from_an_older_snapshot() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.5.0");
    let params = json!({
        "type": { "module": "main", "name": "Point" },
        "output_budget": { "max_items": 1 }
    });
    let first = call(&sai, "type.inspect", params.clone());
    let token = first["meta"]["continuation"].as_str().unwrap().to_owned();
    project.write(
        "src/main.sr",
        "export let add(left: i32, right: i32): i32 { return right + left; }",
    );
    let now = call(&sai, "code.check", json!({}))["meta"]["snapshot"].clone();
    let mut next = params;
    next["continuation"] = json!(token);
    let error = sai_error(&sai, "type.inspect", next);
    assert_eq!(error.sai_code, "continuation.stale");
    assert_eq!(
        error.details,
        json!({ "method": "type.inspect", "snapshot": now })
    );
}

// Item 7 review: a failed `sai.initialize` changes nothing, `code.explain`
// needs no project, and a token outlives a version change only as invalid.
#[test]
fn rejects_keeping_the_session_when_initialize_fails_and_explains_without_a_project() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.4.0");
    let error = sai_error(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.5.0"], "expected_snapshot": "stale" }),
    );
    assert_eq!(error.sai_code, "snapshot.mismatch");
    let checked = call(&sai, "code.check", json!({}));
    assert!(
        checked["meta"].get("snapshot").is_none(),
        "still 1.4.0: {checked}"
    );

    let gone = Sai::new(project.path().join("missing"));
    let explained = call(&gone, "code.explain", json!({ "diagnostic_code": "T0002" }));
    assert_eq!(explained["rule"], "type.mismatch", "{explained}");
}

#[test]
fn rejects_a_continuation_whose_project_changed_across_a_version_change() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.5.0");
    let params = json!({
        "type": { "module": "main", "name": "Point" },
        "output_budget": { "max_items": 1 }
    });
    let token = call(&sai, "type.inspect", params.clone())["meta"]["continuation"].clone();
    project.write(
        "src/main.sr",
        "export let add(left: i32, right: i32): i32 { return right + left; }",
    );
    initialize_at(&sai, "1.4.0");
    let mut next = params;
    next["continuation"] = token;
    // `continuation.stale` is 1.5.0's; an older client gets `invalid`.
    assert_eq!(
        sai_error(&sai, "type.inspect", next).sai_code,
        "continuation.invalid"
    );
}

/// Each operation of 04 §11.03.02 from `module.imports` on rejects a
/// field it doesn't know and a missing required parameter.
#[test]
fn rejects_unknown_fields_and_missing_parameters_of_the_project_operations() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    let symbol = json!({ "module": "main", "name": "main", "kind": "function" });
    let valid = [
        ("module.imports", json!({ "module": "main" })),
        ("symbol.graph", json!({ "module": "main" })),
        ("performance.inspect", json!({})),
        ("change.analyze", json!({})),
        ("test.run", json!({})),
        ("test.list", json!({})),
        ("project.describe", json!({})),
        ("context.render", json!({ "module": "main" })),
        (
            "signature.change",
            json!({ "symbol": symbol, "parameters": [], "dry_run": true }),
        ),
        (
            "symbol.inspect",
            json!({ "symbol": symbol, "examples": true }),
        ),
    ];
    for (method, params) in &valid {
        let mut extra = params.clone();
        extra["bogus"] = json!(true);
        let error = sai.dispatch(method, extra);
        assert!(
            matches!(error, Err(SaiCallError::InvalidParams(_))),
            "{method} rejects an unknown field {error:?}"
        );
    }
    for method in ["module.imports", "signature.change", "symbol.inspect"] {
        let error = sai.dispatch(method, json!({}));
        assert!(
            matches!(error, Err(SaiCallError::InvalidParams(_))),
            "{method} needs its required parameters {error:?}"
        );
    }
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    // Found by fuzzing SAI: every pass recurses over the syntax tree, so code
    // nested up to the parser's limit must check without overflowing the stack,
    // even on a test thread's 2 MB stack in a debug build.
    #[test]
    fn accepts_code_nested_up_to_the_limit_without_overflowing() {
        let near_limit = crate::test_support::deep_sources(250);
        let past_limit = crate::test_support::deep_sources(10_000);
        let sources: Vec<_> = near_limit.into_iter().chain(past_limit).collect();
        crate::test_support::for_each_fixture(
            &sources,
            |(shape, _)| shape.to_string(),
            |(_, source)| {
                let project = temp_project(
                    "type Bin = { v: i32; } type W = | W { inner: W; }",
                    &source.to_string(),
                );
                let checked = call(
                    &sai(&project),
                    "code.check",
                    json!({ "project_root": project.path().to_string_lossy() }),
                );
                assert!(checked["diagnostics"].is_array(), "{checked}");
            },
        );
    }
}
