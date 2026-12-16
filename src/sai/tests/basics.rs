use super::*;

#[test]
fn accepts_code_check_pages_fact_arrays_within_the_output_budget() {
    let project = temp_project(MOVE_AND_EXTERN_TYPES, MOVE_AND_EXTERN_SOURCE);
    let sai = sai(&project);
    // A one-item budget serves only the highest-priority array
    // (`diagnostics`) and defers the rest behind a continuation.
    let first = call(
        &sai,
        "code.check",
        json!({
            "project_root": project.0.to_string_lossy(),
            "output_budget": { "max_items": 1 }
        }),
    );
    assert_eq!(first["diagnostics"].as_array().unwrap().len(), 1);
    assert!(first["safety_facts"].as_array().unwrap().is_empty());
    assert!(first["extern_items"].as_array().unwrap().is_empty());
    assert!(first["checked_files"].as_array().unwrap().is_empty());
    assert_eq!(first["meta"]["truncated"], true);
    assert!(first["meta"]["continuation"].as_str().is_some());

    // Following the continuation keeps returning the deferred facts.
    let token = first["meta"]["continuation"].as_str().unwrap();
    let second = call(
        &sai,
        "code.check",
        json!({
            "project_root": project.0.to_string_lossy(),
            "output_budget": { "max_items": 1 },
            "continuation": token
        }),
    );
    assert_eq!(second["meta"]["truncated"], true);
    assert!(second["diagnostics"].as_array().unwrap().is_empty());
}

#[test]
fn accepts_the_pages_of_one_code_check_from_one_encoding() {
    let project = temp_project(MOVE_AND_EXTERN_TYPES, MOVE_AND_EXTERN_SOURCE);
    let sai = sai(&project);
    let kept = |sai: &Sai| {
        sai.pages
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, value)| value.clone())
            .expect("a kept result")
    };
    let whole = call(&sai, "code.check", json!({}));
    let mut paged = Vec::new();
    let mut continuation = Value::Null;
    let mut encoding = None;
    loop {
        let page = call(
            &sai,
            "code.check",
            json!({ "output_budget": { "max_items": 1 }, "continuation": continuation }),
        );
        // A continuation reads the result the first page encoded.
        let now = kept(&sai);
        let first = encoding.get_or_insert_with(|| now.clone());
        assert!(
            std::sync::Arc::ptr_eq(first, &now),
            "a page encoded the result again"
        );
        paged.extend(page["safety_facts"].as_array().unwrap().iter().cloned());
        match page["meta"]["continuation"].as_str() {
            Some(token) => continuation = json!(token),
            None => break,
        }
    }
    assert_eq!(
        &paged,
        whole["safety_facts"].as_array().unwrap(),
        "the pages hold the facts of one call"
    );
    assert!(!paged.is_empty(), "the project has facts");
}

#[test]
fn accepts_code_check_stays_decodable_for_phase_one_clients() {
    let project = temp_project(DEFAULT_TYPES, DEFAULT_SOURCE);
    let sai = sai(&project);
    // An older client can negotiate 1.0.0 and still get a well-formed result;
    // the new fact fields are additive and ignored by older clients.
    let init = call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.0.0"] }),
    );
    assert_eq!(init["schema_version"], "1.0.0");

    let result = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    assert!(result.get("safety_facts").is_some());
    assert!(result.get("extern_items").is_some());
    // The typed decoder still round-trips the additive response back into
    // the `CodeCheckResult` contract.
    let typed: CodeCheckResult =
        serde_json::from_value(result.clone()).expect("code.check response round-trips");
    assert_eq!(
        typed.safety_facts.len(),
        result["safety_facts"].as_array().unwrap().len()
    );
    assert_eq!(
        typed.extern_items.len(),
        result["extern_items"].as_array().unwrap().len()
    );
    // A 1.2.0-shaped payload lacking the new fields still decodes (they
    // default), preserving backward compatibility for older clients.
    let mut legacy = result.clone();
    legacy.as_object_mut().unwrap().remove("safety_facts");
    legacy.as_object_mut().unwrap().remove("extern_items");
    let legacy: CodeCheckResult =
        serde_json::from_value(legacy).expect("legacy 1.2.0 response decodes");
    assert!(legacy.safety_facts.is_empty());
    assert!(legacy.extern_items.is_empty());
    // And an unknown field is rejected, not silently ignored.
    let mut poisoned = result;
    poisoned
        .as_object_mut()
        .unwrap()
        .insert("unexpected".to_owned(), Value::Null);
    assert!(serde_json::from_value::<CodeCheckResult>(poisoned).is_err());
}

#[test]
fn accepts_non_pub_field_access_in_mirrored_module() {
    // Verify that mirror module access to non-public (no `pub`) fields does NOT produce R0004.
    // The ownership checker allows non-public field access from the module that has
    // the matching mirrored .srd/.sr pair.
    let project = temp_project(
        "\
        type Bin = { value: i32; }",
        "let main(x: i32) {\
            let b: Bin = { value: x };\
            let _ = b.value;\
        }",
    );
    let sai = sai(&project);
    let params = json!({ "project_root": project.0.to_string_lossy() });
    let result = call(&sai, "code.check", params);
    // Mirror module should NOT get R0004 for non-public field access
    assert!(
        !result["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "R0004"),
        "mirror module should NOT get R0004 for non-public field access; \
         got diagnostics: {:?}",
        result["diagnostics"]
    );
}

// A `move` parameter given to `Thread.spawn` through another function runs
// on another thread (04 §11.03.05 "Signature and OwnershipInfo").
#[test]
fn accepts_inspecting_a_parameter_that_runs_on_another_thread() {
    let project = temp_project(
        "",
        "let start<F: Send + Fn() -> usize>(move f: F): JoinHandle<usize> { return Thread.spawn(move f); }\
         let launch<F: Send + Fn() -> usize>(move f: F, n: usize): JoinHandle<usize> { return start(move f); }\
         let main(): usize { let h = launch(() => { return 1; }, 2); return JoinHandle.join(move h); }",
    );
    let current = sai(&project);
    call(
        &current,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.44.0"] }),
    );
    let inspected = call(
        &current,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "launch", "kind": "function" } }),
    );
    let parameters = &inspected["ownership"]["parameters"];
    assert_eq!(parameters[0]["on_a_thread"], json!(true), "{inspected}");
    assert!(parameters[1].get("on_a_thread").is_none(), "{inspected}");

    let older = sai(&project);
    call(
        &older,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.43.0"] }),
    );
    let inspected = call(
        &older,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "launch", "kind": "function" } }),
    );
    assert!(
        inspected["ownership"]["parameters"][0]
            .get("on_a_thread")
            .is_none(),
        "{inspected}"
    );
}

// A method gives the fields of `this` its call lends (02 §06.01.08), from
// 1.45.0.
#[test]
fn accepts_inspecting_the_fields_a_method_call_lends() {
    let project = temp_project(
        "type Fleet = { ships: Vec<i32>; burned: i32; }\
         impl Fleet = { let note(mut this, fuel: i32): unit; let log(mut this): unit; }",
        "let count(fleet: Fleet): i32 { return fleet.burned; }\
         impl Fleet = {\
           let note(mut this, fuel: i32): unit { this.burned = this.burned + fuel; }\
           let log(mut this): unit { this.burned = count(this); }\
         }",
    );
    let inspect = |sai: &_, method: &str| {
        call(
            sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": method, "kind": "method" } }),
        )
    };
    let current = sai(&project);
    call(
        &current,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.45.0"] }),
    );
    let note = inspect(&current, "Fleet.note");
    let fields = &note["ownership"]["receiver_fields"];
    assert_eq!(fields["writes"], json!(["burned"]), "{note}");
    assert!(fields.get("whole").is_none(), "{note}");
    let log = inspect(&current, "Fleet.log");
    let whole = log["ownership"]["receiver_fields"]["whole"].as_str();
    assert!(whole.is_some_and(|why| why.contains("as a value")), "{log}");

    let older = sai(&project);
    call(
        &older,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.44.0"] }),
    );
    let note = inspect(&older, "Fleet.note");
    assert!(note["ownership"].get("receiver_fields").is_none(), "{note}");
}

// A computed set gives the call that brings each effect (03 §09.03.02),
// from 1.46.0.
#[test]
fn accepts_inspecting_the_cause_of_each_effect() {
    let source = "let report(n: i32) { let b = Box.new(n); print(\"count\"); }";
    let project = temp_project("", source);
    let inspect = |sai: &_| {
        call(
            sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": "report", "kind": "function" } }),
        )
    };
    let current = sai(&project);
    call(
        &current,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.46.0"] }),
    );
    let inspected = inspect(&current);
    let causes = inspected["effects"]["causes"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let shown: Vec<(String, String, u64)> = causes
        .iter()
        .map(|cause| {
            (
                cause["effect"].as_str().unwrap_or("").to_owned(),
                cause["what"].as_str().unwrap_or("").to_owned(),
                cause["range"]["start_byte"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let at = |text: &str| source.find(text).and_then(|at| u64::try_from(at).ok());
    assert_eq!(
        shown,
        [
            (
                "alloc".to_owned(),
                "calls `Box.new`".to_owned(),
                at("Box.new").unwrap_or(0)
            ),
            (
                "io".to_owned(),
                "calls `print`".to_owned(),
                at("print").unwrap_or(0)
            ),
        ],
        "{inspected}"
    );

    let older = sai(&project);
    call(
        &older,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.45.0"] }),
    );
    let inspected = inspect(&older);
    assert!(inspected["effects"].get("causes").is_none(), "{inspected}");
}

#[test]
fn accepts_inspecting_the_capture_facts_of_each_lambda_in_a_function() {
    let project = temp_project(
        "",
        "let main(): i32 {\
            let offset = 3;\
            let mut total: i64 = 0;\
            let add = (x: i32) => { total = total + 1; return x + offset; };\
            let one = () => { return 1; };\
            return add(1) + one();\
         }",
    );
    let sai = sai(&project);
    call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.43.0"] }),
    );
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "main", "kind": "function" }
        }),
    );
    let closures = inspected["closures"].as_array().expect("closures");
    assert_eq!(closures.len(), 2, "{inspected}");
    let add = &closures[0];
    let captures = add["captures"].as_array().expect("captures");
    let kinds: Vec<(&str, &str, u64)> = captures
        .iter()
        .map(|capture| {
            (
                capture["name"].as_str().unwrap(),
                capture["kind"].as_str().unwrap(),
                capture["estimated_size"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [("total", "borrow_mutable", 8), ("offset", "copy", 4)],
        "{inspected}"
    );
    assert_eq!(add["estimated_size"], 12, "{inspected}");
    // The exact environment: a pointer at 0,
    // the `i32` at 8, and 4 bytes of trailing padding.
    assert_eq!(add["environment"]["size"], 16, "{inspected}");
    assert_eq!(add["environment"]["alignment"], 8, "{inspected}");
    assert_eq!(add["environment"]["padding"], 4, "{inspected}");
    assert_eq!(
        add["environment"]["fields"][1]["name"], "offset",
        "{inspected}"
    );
    assert_eq!(add["environment"]["fields"][1]["offset"], 8, "{inspected}");
    // From 1.43.0 a field's type is a `TypeExpr`, as in `layout.inspect`.
    assert_eq!(
        add["environment"]["fields"][1]["type"],
        json!({ "kind": "primitive", "name": "i32" }),
        "{inspected}"
    );
    assert_eq!(closures[1]["environment"]["size"], 0, "{inspected}");
    let copy_sites = add["copy_sites"].as_array().expect("copy sites");
    assert_eq!(copy_sites.len(), 1, "{inspected}");
    assert_eq!(copy_sites[0], captures[1]["range"], "{inspected}");
    assert_eq!(closures[1]["captures"], json!([]), "{inspected}");
    assert_eq!(closures[1]["estimated_size"], 0, "{inspected}");
}

#[test]
fn accepts_inspecting_no_closures_for_a_function_without_lambdas() {
    let project = temp_project("", "let main(): i32 { return 1; }");
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "main", "kind": "function" }
        }),
    );
    assert!(inspected.get("closures").is_none(), "{inspected}");
}

const PUTS: &str = "extern \"C\" { @effects(io) import let puts(n: i32): i32; }";

// `code.fix` writes every proven repair to disk and
// reports what it fixed, what is left and the new snapshot.
#[test]
fn accepts_fixing_a_redundant_effects_on_disk() {
    let source = format!(
        "{PUTS}\
         @effects(unsafe) let log(n: i32) {{ unsafe {{ puts(n); }} }}\
         let shout(n: i32) {{ log(n); }}"
    );
    let project = TempProject::with_source("sai", &source);
    let sai = sai(&project);
    let fixed = call(&sai, "code.fix", json!({}));
    let on_disk = fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(
        !on_disk.contains("@effects(unsafe) let log") && on_disk.contains("let log"),
        "{on_disk}"
    );
    assert_eq!(fixed["edits"].as_array().unwrap().len(), 1, "{fixed}");
    let codes = fixed["fixed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(codes, ["W0006"], "{fixed}");
    assert_eq!(fixed["diagnostics"], json!([]), "{fixed}");
    let snapshot = fixed["snapshot"].as_str().unwrap().to_owned();
    assert!(!snapshot.is_empty(), "{fixed}");
    assert_eq!(fixed["meta"]["truncated"], false);

    // Nothing is left to fix, so a second call changes nothing.
    let again = call(&sai, "code.fix", json!({}));
    assert_eq!(again["edits"], json!([]), "{again}");
    assert_eq!(again["snapshot"], json!(snapshot), "{again}");

    // The snapshot follows the sources.
    project.write("src/other.sr", "let one(): i32 { return 1; }");
    let changed = call(&sai, "code.fix", json!({}));
    assert_ne!(changed["snapshot"], json!(snapshot), "{changed}");
}

// A section's signature and its body's types both restate the trait
// (01 §05.04.06): `code.fix` removes them, in the `.srd` and the `.sr`.
#[test]
fn accepts_fixing_a_section_that_restates_its_trait() {
    let project = TempProject::with_files(
        "sai",
        "type Point = { x: i64; }\
         trait Join = { let join(this, other: Self): i64; }\
         impl Point = { when Copy; when Join { let join(this, other: Point): i64; } }",
        "impl Point = { when Join { let join(this, other: Point): i64 { return this.x + other.x; } } }\
         let main(): i64 { let p = Point { x: 1 }; return p.join(p); }",
    );
    let sai = sai(&project);
    let fixed = call(&sai, "code.fix", json!({}));
    let mut codes = fixed["fixed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect::<Vec<_>>();
    codes.sort_unstable();
    assert_eq!(codes, ["W0007", "W0009", "W0009"], "{fixed}");
    assert_eq!(fixed["diagnostics"], json!([]), "{fixed}");
    let schema = fs::read_to_string(project.path().join("types/main.srd")).unwrap();
    assert!(schema.contains("when Join;"), "{schema}");
    let source = fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(source.contains("let join(this, other) {"), "{source}");
}

#[test]
fn accepts_code_fix_leaves_a_diagnostic_without_a_proven_repair() {
    let source = "let f(): i32 { return true; }";
    let project = TempProject::with_source("sai", source);
    let sai = sai(&project);
    let fixed = call(&sai, "code.fix", json!({}));
    assert_eq!(fixed["edits"], json!([]), "{fixed}");
    assert_eq!(fixed["fixed"], json!([]), "{fixed}");
    assert_eq!(fixed["diagnostics"].as_array().unwrap().len(), 1, "{fixed}");
    let on_disk = fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert_eq!(on_disk, source);
    assert!(matches!(
        sai.dispatch("code.fix", json!({ "sources": [] })),
        Err(SaiCallError::InvalidParams(_))
    ));
}

// Each lambda has its effects.
#[test]
fn accepts_inspecting_the_effects_of_each_lambda() {
    let project = temp_project(
        "",
        "let main(): i32 {\
            let boxed = () => { let b = Box.new(1); return 1; };\
            let pure = (x: i32) => { return x + 1; };\
            return boxed() + pure(1);\
         }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "main", "kind": "function" } }),
    );
    let closures = inspected["closures"].as_array().expect("closures");
    assert_eq!(
        closures[0]["effects"],
        json!({ "status": "known", "names": ["alloc"] }),
        "{inspected}"
    );
    assert_eq!(
        closures[1]["effects"],
        json!({ "status": "known", "names": [] }),
        "{inspected}"
    );
}

#[test]
fn accepts_reporting_only_the_diagnostics_that_changed_since_a_snapshot() {
    let project = temp_project(
        "",
        "let a(): i32 { return true; } let b(): i32 { return 1; }",
    );
    let sai = sai(&project);
    initialize_at(&sai, "1.5.0");
    let before = call(&sai, "code.check", json!({}));
    assert_eq!(
        before["diagnostics"].as_array().unwrap().len(),
        1,
        "{before}"
    );
    assert!(before.get("fixed").is_none(), "{before}");
    let snapshot = before["meta"]["snapshot"].clone();
    project.write(
        "src/main.sr",
        "let a(): i32 { return 1; } let b(): i32 { return \"x\"; }",
    );
    let after = call(&sai, "code.check", json!({ "since_snapshot": snapshot }));
    let message = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .map(|diagnostic| diagnostic["message"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let new = message(&after["diagnostics"]);
    let fixed = message(&after["fixed"]);
    assert!(new.len() == 1 && new[0].contains("str"), "{after}");
    assert!(fixed.len() == 1 && fixed[0].contains("bool"), "{after}");
    // A snapshot the server doesn't remember gives every diagnostic as new.
    let unknown = call(&sai, "code.check", json!({ "since_snapshot": "unknown" }));
    assert_eq!(unknown["diagnostics"], after["diagnostics"], "{unknown}");
    assert_eq!(unknown["fixed"], json!([]), "{unknown}");
}

// Each allocation site in a declaration is a fact: which
// allocator it uses and whether it gives the value back on failure.
#[test]
fn accepts_inspecting_each_allocation_site() {
    let project = temp_project(
        "type Bin = { value: i32; }",
        "let build(): i32 {\
            let arena = Arena.new();\
            let a = Box.new(Bin { value: 1; });\
            let b = Box.newIn(2, arena);\
            let c = Box.tryNew(3);\
            let d = Box.tryNewIn(4, arena);\
            return a.value + b;\
         }\
         let plain(): i32 { return 1; }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "build", "kind": "function" } }),
    );
    let sites = inspected["allocations"].as_array().expect("allocations");
    let found: Vec<(&str, bool)> = sites
        .iter()
        .map(|site| {
            (
                site["allocator"].as_str().unwrap(),
                site["fallible"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("global", false),
            ("arena", false),
            ("global", true),
            ("arena", true)
        ],
        "{inspected}"
    );
    let source = read(&project, "src/main.sr");
    let first = &sites[1]["range"];
    let text = &source[first["start_byte"].as_u64().unwrap() as usize
        ..first["end_byte"].as_u64().unwrap() as usize];
    assert_eq!(text, "Box.newIn", "{inspected}");
    let plain = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "plain", "kind": "function" } }),
    );
    assert!(plain.get("allocations").is_none(), "{plain}");
}

// Each transformation chain in a declaration is a fact:
// its steps, what ends it, and whether it fuses, with the reason if not.
#[test]
fn accepts_inspecting_each_pipeline_and_whether_it_fuses() {
    let project = temp_project(
        "",
        "let double(x: i32): i32 { return x * 2; }\
         let totals(move v: Vec<i32>, move w: Vec<i32>): i32 {\
            let fused = v |> Vec.map(move $, double) |> Vec.sum();\
            let kept: Vec<i32> = Vec.map(move w, double);\
            return fused + Vec.sum(move kept);\
         }\
         let plain(): i32 { return 1; }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "totals", "kind": "function" } }),
    );
    let pipelines = inspected["pipelines"].as_array().expect("pipelines");
    let found: Vec<(Vec<&str>, &str, bool)> = pipelines
        .iter()
        .map(|pipeline| {
            (
                pipeline["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|step| step.as_str().unwrap())
                    .collect(),
                pipeline["consumer"].as_str().unwrap(),
                pipeline["fused"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (vec!["Vec.map"], "Vec.sum", true),
            (vec!["Vec.map"], "Vec.sum", false)
        ],
        "{inspected}"
    );
    assert!(pipelines[0]["reason"].is_null(), "{inspected}");
    assert!(
        pipelines[1]["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("`kept`")),
        "{inspected}"
    );
    let source = read(&project, "src/main.sr");
    let range = &pipelines[0]["range"];
    let text = &source[range["start_byte"].as_u64().unwrap() as usize
        ..range["end_byte"].as_u64().unwrap() as usize];
    assert_eq!(
        text, "v |> Vec.map(move $, double) |> Vec.sum()",
        "{inspected}"
    );
    let plain = call(
        &sai,
        "symbol.inspect",
        json!({ "symbol": { "module": "main", "name": "plain", "kind": "function" } }),
    );
    assert!(plain.get("pipelines").is_none(), "{plain}");
}

// A table declaration's options and its flattened fields.
#[test]
fn accepts_inspecting_a_table_declaration_with_its_handles_and_flattened_fields() {
    let project = temp_project(
        "type Vec2 = { x: f32; y: f32; }\
         @handles table Player { @flatten position: Vec2; health: f32; }",
        "",
    );
    let sai = sai(&project);
    let player = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Player" } }),
    );
    assert_eq!(player["kind"], "record", "{player}");
    assert_eq!(player["table"], json!({ "handles": true }), "{player}");
    assert_eq!(player["fields"][1]["name"], "position", "{player}");
    assert_eq!(player["fields"][1]["flatten"], true, "{player}");
    assert!(player["fields"][0].get("flatten").is_none(), "{player}");
    let vec2 = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Vec2" } }),
    );
    assert!(
        vec2.get("table").is_none(),
        "a `type` record has no table: {vec2}"
    );
}

#[test]
fn accepts_laying_out_unions_with_tags_niches_and_codes() {
    let project = temp_project(
        "type Shape = | Dot | Circle { radius: f32; } | Rect { w: f64; h: f64; }\
         @repr(u16) type Status = | Ok = 200 | Created | NotFound = 404;\
         @handles table Player { health: f32; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let shape = layout_of(&sai, "Shape");
    assert_eq!(shape["size"], 24, "u8 tag, 16-byte payload at 8: {shape}");
    assert_eq!(
        shape["union"],
        json!({ "tag_size": 1, "payload_size": 16, "payload_offset": 8, "niche": false })
    );
    for (name, size) in [
        ("Option<View<i32>>", 8),
        ("Option<Box<i32>>", 8),
        ("Option<Pointer<i32>>", 8),
        ("Option<PointerMut<u8>>", 8),
        ("Option<Handle<Player>>", 8),
        ("Option<str>", 16),
    ] {
        let option = layout_of(&sai, name);
        assert_eq!(option["size"], size, "{name}: {option}");
        assert_eq!(option["union"]["niche"], true, "{name}: {option}");
        assert_eq!(option["union"]["tag_size"], 0, "{name}: {option}");
    }
    let plain = layout_of(&sai, "Option<i32>");
    assert_eq!(plain["size"], 8, "{plain}");
    assert_eq!(plain["union"]["niche"], false, "{plain}");
    let status = layout_of(&sai, "Status");
    assert_eq!(status["size"], 2, "{status}");
    assert_eq!(status["union"]["tag_size"], 2, "{status}");
    let result = layout_of(&sai, "Result<u8, i64>");
    assert_eq!(result["size"], 16, "{result}");
}

#[test]
fn accepts_reporting_table_columns_with_their_padding() {
    let project = temp_project(
        "type Vec2 = { x: f32; y: f32; }\
         type Tagged = { tag: u8; value: f64; }\
         table Particle { @flatten position: Vec2; mass: f32; info: Tagged; }\
         @handles table Player { health: f32; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let table = layout_of(&sai, "Table<Particle>");
    assert_eq!(table["size"], 24, "{table}");
    assert_eq!(table["table"]["storage"], "soa");
    assert_eq!(table["table"]["handles"], false);
    let columns: Vec<_> = table["table"]["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|column| {
            (
                column["name"].as_str().unwrap().to_owned(),
                column["size"].as_u64().unwrap(),
                column["padding"].as_u64().unwrap(),
                column["flattened"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        columns,
        [
            ("position.x".to_owned(), 4, 0, true),
            ("position.y".to_owned(), 4, 0, true),
            ("mass".to_owned(), 4, 0, false),
            ("info".to_owned(), 16, 7, false),
        ]
    );
    let handles = layout_of(&sai, "Table<Player>");
    assert_eq!(handles["size"], 64, "{handles}");
    assert_eq!(handles["table"]["handles"], true);
}

// A table of a union keeps one sub-table per variant (02 §07.01): a header
// each, and each variant's payload in its own columns.
#[test]
fn accepts_the_layout_of_a_table_of_a_union() {
    let project = temp_project(
        "type Vec2 = { x: f32; y: f32; }\
         type schema Square = { side: f64; }\
         table Shape | Circle { @flatten centre: Vec2; radius: f32; } | Square | Dot;",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let table = layout_of(&sai, "Table<Shape>");
    assert_eq!(table["size"], 72, "{table}");
    assert_eq!(table["table"]["storage"], "soa-per-variant", "{table}");
    let variants: Vec<(String, Vec<String>)> = table["table"]["variants"]
        .as_array()
        .expect("variants")
        .iter()
        .map(|variant| {
            (
                variant["name"].as_str().unwrap().to_owned(),
                variant["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|column| column["name"].as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect();
    let names = |columns: &[&str]| columns.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        variants,
        [
            (
                "Circle".to_owned(),
                names(&["centre.x", "centre.y", "radius"])
            ),
            ("Square".to_owned(), names(&["side"])),
            ("Dot".to_owned(), Vec::new()),
        ],
        "{table}"
    );
}

// `type.inspect` gives each variant's code,
// written or implied.
#[test]
fn accepts_inspecting_written_and_implied_variant_codes() {
    let project = temp_project(
        "@repr(u16) type Status = | Ok = 200 | Created | NotFound = 404 | 500;",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let status = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Status" } }),
    );
    let codes: Vec<(&str, &str)> = status["variants"]
        .as_array()
        .expect("variants")
        .iter()
        .map(|variant| {
            (
                variant["name"].as_str().unwrap(),
                variant["code"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        codes,
        [
            ("500", "500"),
            ("Created", "201"),
            ("NotFound", "404"),
            ("Ok", "200")
        ],
        "{status}"
    );
}

// `symbol.inspect` gives each pair of index projections the checker
// compared its disjointness proof (1.7.0): the proven pair is accepted,
// the unknown one is O0004 (07 §16.03). A 1.6.0 client doesn't get the
// field.
#[test]
fn accepts_inspecting_the_index_disjointness_proof_of_each_conflict() {
    let project = temp_project(
        "",
        "let use2<A, B>(move a: A, move b: B): unit { }\
         let shift(mut v: Vec<i32>, i: usize, j: usize) {\
           let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i + 1]; use2(a, b);\
           let c: ViewMut<i32> = v[i]; let d: View<i32> = v[j]; use2(c, d);\
         }",
    );
    let sai = sai(&project);
    let symbol = json!({ "symbol": { "module": "main", "name": "shift", "kind": "function" } });
    let inspected = call(&sai, "symbol.inspect", symbol.clone());
    let facts = inspected["index_disjointness"].as_array().expect("facts");
    assert_eq!(facts.len(), 2, "{inspected}");
    assert_eq!(facts[0]["proof"], "proven", "{inspected}");
    assert_eq!(facts[0]["pattern"], "constant_offset", "{inspected}");
    assert_eq!(facts[1]["proof"], "unknown", "{inspected}");
    assert!(facts[1].get("pattern").is_none(), "{inspected}");
    for fact in facts {
        assert!(fact["range"]["start_byte"].is_u64() && fact["other"]["start_byte"].is_u64());
        assert!(fact["evidence"].is_string());
    }
    let checked = call(&sai, "code.check", json!({}));
    let codes: Vec<&str> = checked["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["O0004"], "only the unknown pair is reported");

    call(
        &sai,
        "sai.initialize",
        json!({ "supported_schema_versions": ["1.6.0"] }),
    );
    let older = call(&sai, "symbol.inspect", symbol);
    assert!(older.get("index_disjointness").is_none(), "{older}");
}

// `type.inspect` names a table of a union's storage (02 §07.01): one
// sub-table per variant.
#[test]
fn accepts_the_type_of_a_table_of_a_union() {
    let project = temp_project(
        "table Shape | Circle { radius: f32; } | Dot;",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let shape = call(
        &sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": "Shape" } }),
    );
    assert_eq!(shape["kind"], "union", "{shape}");
    assert_eq!(
        shape["table"],
        json!({ "handles": false, "storage": "soa-per-variant" }),
        "{shape}"
    );
}

// Before 1.11.0, `layout.inspect` gives a table of a union no `table`.
#[test]
fn accepts_no_table_facts_for_a_table_of_a_union_before_1_11_0() {
    let project = temp_project(
        "table Shape | Circle { radius: f32; } | Dot;",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    initialize_at(&sai, "1.10.0");
    let table = layout_of(&sai, "Table<Shape>");
    assert!(table.get("table").is_none(), "{table}");
    assert_eq!(table["size"], 48, "{table}");
}

// 02 §06.01.07 "`SliceMut<T>`": `code.fix` writes `SliceMut<T>` for each
// `ViewMut<Slice<T>>`: a result, a type argument and a local.
#[test]
fn accepts_fixing_view_mut_of_a_slice() {
    let project = TempProject::with_files(
        "sai",
        "table Body { mass: f32; }",
        "let left(mut v: Vec<i32>): ViewMut<Slice<i32>> { return v[0..1]; }\n\
         let parts(mut v: Vec<i32>): Sequence<ViewMut<Slice<i32>>> { return Slice.chunksMut(mut v, 1); }\n\
         let main(): i32 {\n\
           let mut t: Table<Body> = Table.new();\n\
           let m: ViewMut<Slice<f32>> = t.mass;\n\
           return 0;\n\
         }\n",
    );
    let sai = sai(&project);
    let fixed = call(&sai, "code.fix", json!({}));
    assert_eq!(fixed["diagnostics"], json!([]), "{fixed}");
    let source = fs::read_to_string(project.path().join("src/main.sr")).unwrap();
    assert!(
        source.contains("): SliceMut<i32> {")
            && source.contains("Sequence<SliceMut<i32>>")
            && source.contains("let m: SliceMut<f32> = t.mass;")
            && !source.contains("ViewMut"),
        "{source}"
    );
}

// 04 §11.03.08 "assets" (schema 1.41.0): the assets a function reads,
// with each file's path and size.
#[test]
fn accepts_inspecting_the_assets_a_function_reads() {
    let project = temp_project(
        "",
        "let main(): i32 { let b = Asset.bytes(\"logo\"); return i32.fromLossy(Slice.len(b)); }",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "assets": { "logo": "img/logo.bin" } }"#,
    );
    project.write_bytes("assets/img/logo.bin", &[1, 2, 3]);
    let sai = Sai::newest(project.path());
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "main", "kind": "function" }
        }),
    );
    let assets = inspected["assets"]
        .as_array()
        .unwrap_or_else(|| panic!("no assets: {inspected}"));
    assert_eq!(assets.len(), 1, "{inspected}");
    assert!(
        assets[0]["name"] == "logo"
            && assets[0]["path"] == "assets/img/logo.bin"
            && assets[0]["size"] == 3
            && assets[0]["range"].is_object(),
        "{inspected}"
    );
    let plain = temp_project("", "let main(): i32 { return 1; }");
    let inspected = call(
        &Sai::newest(plain.path()),
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "main", "kind": "function" }
        }),
    );
    assert!(inspected.get("assets").is_none(), "{inspected}");
}
