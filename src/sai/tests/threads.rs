//! `Send` and `Sync` in the semantic model (03 §10.01, schema 1.12.0).
use super::*;

#[test]
fn accepts_inspecting_the_thread_safety_of_a_type() {
    let project = temp_project(
        "type Point = { x: f32; }\
         type Game = { cache: Box<i32, Arena>; }\
         type Pool = { arena: Arena; }\
         type Wrap<T: Send> = { value: T; }",
        "let x: i32 = 0;",
    );
    let sai = sai(&project);
    let inspect = |name: &str| {
        call(
            &sai,
            "type.inspect",
            json!({ "type": { "module": "main", "name": name } }),
        )
    };
    let point = inspect("Point");
    assert_eq!(
        point["thread_safety"],
        json!({ "send": true, "sync": true }),
        "{point}"
    );
    let game = inspect("Game");
    assert_eq!(game["thread_safety"]["send"], false, "{game}");
    assert_eq!(game["thread_safety"]["sync"], false, "{game}");
    let reasons = game["thread_safety"]["reasons"]
        .as_array()
        .expect("reasons");
    assert!(
        reasons.len() == 2
            && reasons[0]
                .as_str()
                .is_some_and(|text| text.contains("its field `cache`")),
        "{game}"
    );
    let pool = inspect("Pool");
    assert_eq!(pool["thread_safety"]["send"], true, "{pool}");
    assert_eq!(pool["thread_safety"]["sync"], false, "{pool}");
    // A parameter has only the bounds it declares.
    let wrap = inspect("Wrap");
    assert_eq!(wrap["thread_safety"]["send"], true, "{wrap}");
    assert_eq!(wrap["thread_safety"]["sync"], false, "{wrap}");
}

#[test]
fn accepts_inspecting_the_thread_safety_of_a_closure() {
    let project = temp_project(
        "type Pool = { arena: Arena; count: i32; }\
         impl Pool = { let size(this): i32; }",
        "impl Pool = { let size(this): i32 { return this.count; } }\
         let main(move pool: Pool): i32 {\
            let n = 1;\
            let copies = () => { return n; };\
            let borrows = () => { return pool.size(); };\
            return copies() + borrows();\
         }",
    );
    let sai = sai(&project);
    let inspected = call(
        &sai,
        "symbol.inspect",
        json!({
            "symbol": { "module": "main", "name": "main", "kind": "function" }
        }),
    );
    let closures = inspected["closures"].as_array().expect("closures");
    assert_eq!(closures.len(), 2, "{inspected}");
    assert_eq!(
        closures[0]["thread_safety"],
        json!({ "send": true, "sync": true }),
        "{inspected}"
    );
    let borrows = &closures[1]["thread_safety"];
    assert_eq!(borrows["send"], false, "{inspected}");
    assert!(
        borrows["reasons"][0]
            .as_str()
            .is_some_and(|text| text.contains("it captures `pool`")),
        "the reason names the capture: {inspected}"
    );
}

// A function's thread starts and lock acquisitions (1.13.0, 03 §10.01).
#[test]
fn accepts_inspecting_the_spawn_and_lock_sites_of_a_function() {
    let project = temp_project(
        "",
        "@effects(alloc, block, io, panic) let main(): i64 {\
            let zero: i64 = 0;\
            let m = Mutex.new(zero);\
            let h = Thread.spawn(move () => { let n: i64 = 1; return n; });\
            Thread.scope((s) => {\
              s.spawn(() => { let mut g = m.lock(); *g = *g + 1; });\
            });\
            let t = m.tryLock();\
            return JoinHandle.join(move h);\
         }\
         let quiet(): i32 { return 1; }",
    );
    let sai = sai(&project);
    let inspect = |name: &str| {
        call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        )
    };
    let main = inspect("main");
    let operations = |field: &str| -> Vec<String> {
        main[field]
            .as_array()
            .unwrap_or_else(|| panic!("{field}: {main}"))
            .iter()
            .map(|site| site["operation"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        operations("spawns"),
        ["Thread.spawn", "Scope.spawn"],
        "{main}"
    );
    assert_eq!(
        operations("locks"),
        ["Mutex.lock", "Mutex.tryLock"],
        "{main}"
    );
    assert!(
        main["spawns"][0]["range"]["start_byte"].is_number(),
        "{main}"
    );
    let quiet = inspect("quiet");
    assert!(
        quiet.get("spawns").is_none() && quiet.get("locks").is_none(),
        "absent when there are none: {quiet}"
    );
}

// Each accepted `parallel for` and the rule each place met (1.14.0,
// 03 §10.02).
#[test]
fn accepts_inspecting_the_parallel_loops_of_a_function() {
    let project = temp_project(
        "",
        "@effects(alloc, block) let scale(mut out: Vec<i64>, src: Vec<i64>, n: usize, k: i64) {\
            parallel for (let i in 0..n) { out[i] = src[i] * k; }\
            parallel for (let x in Slice.sequenceMut(out)) { x = x + 1; }\
         }\
         let quiet(): i32 { return 1; }",
    );
    let sai = sai(&project);
    let inspect = |name: &str| {
        call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        )
    };
    let scale = inspect("scale");
    let loops = scale["parallel_loops"].as_array().expect("parallel_loops");
    assert_eq!(loops.len(), 2, "{scale}");
    assert_eq!(
        loops[0]["places"],
        json!([
            { "place": "out", "rule": "written_at_index" },
            { "place": "src", "rule": "read_by_every_iteration" },
            { "place": "k", "rule": "read_by_every_iteration" },
        ]),
        "{scale}"
    );
    assert_eq!(
        loops[1]["places"],
        json!([{ "place": "x", "rule": "element_of_iteration" }]),
        "{scale}"
    );
    assert!(loops[0]["range"].is_object(), "{scale}");
    let quiet = inspect("quiet");
    assert!(quiet.get("parallel_loops").is_none(), "{quiet}");
}

// `code.explain` gives the rule of each `parallel for` code, and
// `code.check` gives its repair, running the loop in order (03 §10.02).
#[test]
fn accepts_explaining_and_repairing_the_parallel_for_codes() {
    let project = temp_project(
        "",
        "@effects(alloc, block) let main(): i64 {\
           let mut out: Vec<i64> = Vec.new();\
           let mut total: i64 = 0;\
           Vec.push(mut out, 0);\
           Vec.push(mut out, 0);\
           parallel for (let i in 0..1) { out[i] = out[i + 1]; }\
           parallel for (let i in 0..2) { total = total + 1; }\
           return total;\
         }",
    );
    let sai = sai(&project);
    for (code, rule) in [
        ("O0020", "ownership.parallel_conflict"),
        ("O0021", "ownership.parallel_shared_write"),
    ] {
        let explained = call(&sai, "code.explain", json!({ "diagnostic_code": code }));
        assert_eq!(explained["rule"], rule, "{explained}");
    }
    let checked = call(
        &sai,
        "code.check",
        json!({ "project_root": project.0.to_string_lossy() }),
    );
    let diagnostics = checked["diagnostics"].as_array().unwrap();
    for code in ["O0020", "O0021"] {
        let found = diagnostics
            .iter()
            .find(|diagnostic| diagnostic["code"] == code)
            .unwrap_or_else(|| panic!("no {code} in {checked}"));
        let repairs = found["repairs"].as_array().unwrap();
        assert!(
            repairs
                .iter()
                .any(|repair| repair.to_string().contains("in order")),
            "{found}"
        );
    }
}
