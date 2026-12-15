//! Conformance suite: compile-time safety and ABI guarantees exercised
//! through the SAI `code.check` machine API.
//!
//! Each fixture under `tests/fixtures/conformance/<concern>/{valid,invalid}/` is
//! pinned by `tests/fixtures/conformance/manifest.json`, which records the exact
//! diagnostics (code, rule, message, primary byte range, related count), the
//! normalized `(operation, state)` ownership facts, the `extern` ABI items,
//! and — for the layout fixtures — the expected `layout.inspect` facts. A
//! valid fixture may also pin a `run` (what `main` returns or its abort
//! report, and the destruction order); the reference interpreter's lib test
//! `accepts_conformance_fixtures_that_pin_a_run` asserts it. A fixture may
//! also pin `effects`: the exact `symbol.inspect` effects of each function
//! and method, which a fixture under a concern in `EFFECT_PIN_CONCERNS` must pin for every
//! one its `src/main.sr` declares.
//!
//! Determinism: one fixture in eight (every fixture when blessing) is
//! checked twice, in two separate workspaces, and the two `code.check`
//! payloads must be byte-identical; so must the two `symbol.inspect`
//! payloads of each pinned effects key. The two interpreter runs of a run
//! fixture must match too.
//!
//! Bless mode: `STRUCK_BLESS=1 cargo test --test all conformance::` rewrites the
//! pinned diagnostics, safety facts, extern items and effects from the real
//! output, and `STRUCK_BLESS=1 cargo test --lib
//! accepts_conformance_fixtures_that_pin_a_run` the runs; each prints which
//! fixtures changed, for review by hand. `STRUCK_CONFORMANCE_ONLY=<prefix>,…`
//! checks and blesses only the fixtures whose id starts with a prefix. The suite uses the in-process SAI
//! adapter only: no network access, no machine-code generation.

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicU64, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use struck_lang::manifest::{bless, changed_fixtures, selected, FixtureActual};
use struck_lang::sai::{Sai, SaiCallError};

const TARGET: &str = "x86_64-unknown-linux-gnu";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(rename = "schema_version")]
    #[allow(dead_code)]
    schema_version: u32,
    #[serde(default)]
    #[allow(dead_code)]
    note: String,
    projects: Vec<Project>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Project {
    id: String,
    concern: String,
    mode: String,
    source: String,
    diagnostics: Vec<ExpectedDiagnostic>,
    safety_fact_pairs: Vec<String>,
    extern_items: Vec<ExpectedExternItem>,
    #[serde(default)]
    layout_checks: Vec<LayoutCheck>,
    /// What running `main` gives: asserted by the reference interpreter's
    /// `accepts_conformance_fixtures_that_pin_a_run` lib test, since the
    /// interpreter is not public API.
    #[serde(default)]
    run: Option<serde_json::Value>,
    /// Declared-effect pins: manifest keys `<module>.<name>`
    /// (an impl method's name carries its owner) pointing at the exact
    /// `symbol.inspect` effects object. A fixture under a concern in `EFFECT_PIN_CONCERNS`
    /// must pin every declared top-level function and impl method.
    #[serde(default)]
    effects: Option<serde_json::Value>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedDiagnostic {
    code: String,
    rule: String,
    message: String,
    range: [u32; 2],
    related: Vec<[u32; 2]>,
    related_messages: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedExternItem {
    name: String,
    kind: String,
    direction: String,
    symbol: String,
    mutable: bool,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutCheck {
    module: String,
    name: String,
    #[serde(default)]
    representation: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    alignment: Option<u64>,
    #[serde(default)]
    padding: Option<u64>,
    #[serde(default)]
    fields: Option<Vec<LayoutField>>,
    /// A union's `{ tag_size, payload_size, payload_offset, niche }`
    /// (SAI 1.6.0); absent for other types.
    #[serde(default)]
    union: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<LayoutError>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutField {
    name: String,
    offset: u64,
    padding: u64,
    size: u64,
    alignment: u64,
    #[serde(rename = "type")]
    type_name: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutError {
    sai_code: String,
    code: String,
}

static MANIFEST: OnceLock<Manifest> = OnceLock::new();

fn manifest() -> &'static Manifest {
    MANIFEST.get_or_init(load_manifest)
}

fn load_manifest() -> Manifest {
    let path = manifest_path();
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    let manifest: Manifest =
        serde_json::from_str(&raw).unwrap_or_else(|error| panic!("invalid manifest: {error}"));
    assert!(
        !manifest.projects.is_empty(),
        "the conformance manifest must list at least one project"
    );
    let unique = manifest
        .projects
        .iter()
        .map(|project| project.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        unique.len(),
        manifest.projects.len(),
        "fixture ids must be unique"
    );
    manifest
}

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance")
}

/// A clean per-check project mirroring exactly one fixture as a dual-file
/// SAI project (`src/main.sr` + optionally `types/main.srd`), so each
/// fixture is checked in isolation with byte-stable source ranges. Its one
/// SAI server keeps the check, so `code.check` and every `symbol.inspect`
/// of the workspace share it.
struct Workspace(PathBuf, OnceLock<Sai>);

impl Workspace {
    fn with_fixture(project: &Project) -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = WORKSPACE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "struck-conformance-{}-{time}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();

        let fixture_dir_name = project
            .source
            .strip_prefix("tests/fixtures/conformance/")
            .unwrap()
            .strip_suffix("/src/main.sr")
            .unwrap_or("");

        // Directory path for split fixtures: `tests/fixtures/conformance/{fixture}/`
        let dir_path = fixture_root().join(fixture_dir_name);
        if dir_path.join("types").join("main.srd").is_file() {
            // Split fixture with types
            let types_body = std::fs::read_to_string(dir_path.join("types").join("main.srd"))
                .unwrap_or_else(|e| panic!("cannot read types/main.srd: {e}"));
            let code_path = dir_path.join("src").join("main.sr");
            if code_path.is_file() {
                let code_body = std::fs::read_to_string(&code_path)
                    .unwrap_or_else(|e| panic!("cannot read src/main.sr: {e}"));
                if !code_body.is_empty() {
                    std::fs::create_dir_all(path.join("src")).unwrap();
                    std::fs::write(path.join("src/main.sr"), &code_body)
                        .unwrap_or_else(|e| panic!("cannot write src/main.sr: {e}"));
                }
            }
            let types_body_exists = !types_body.is_empty();
            if types_body_exists {
                std::fs::create_dir_all(path.join("types")).unwrap();
                std::fs::write(path.join("types/main.srd"), &types_body)
                    .unwrap_or_else(|e| panic!("cannot write types/main.srd: {e}"));
            }
        } else {
            // Fixture without types: read src/main.sr directly
            let code_path = dir_path.join("src").join("main.sr");
            let raw = std::fs::read_to_string(&code_path)
                .unwrap_or_else(|e| panic!("cannot read src/main.sr: {e}"));
            if !raw.is_empty() {
                std::fs::create_dir_all(path.join("src")).unwrap();
                std::fs::write(path.join("src/main.sr"), &raw)
                    .unwrap_or_else(|e| panic!("cannot write src/main.sr: {e}"));
            }
        }

        copy_tests_tree(&dir_path.join("tests"), &path.join("tests"));
        // A fixture that reads assets (05 §14.01.08) has a manifest and an
        // `assets/` folder.
        if let Ok(manifest) = std::fs::read(dir_path.join("struck.json")) {
            std::fs::write(path.join("struck.json"), manifest).unwrap();
        }
        copy_tests_tree(&dir_path.join("assets"), &path.join("assets"));
        // A fixture with dependencies (05 §14.01.09) holds them in
        // `packages/`, named by path, with its lock.
        if let Ok(lock) = std::fs::read(dir_path.join("struck-lock.json")) {
            std::fs::write(path.join("struck-lock.json"), lock).unwrap();
        }
        copy_tests_tree(&dir_path.join("packages"), &path.join("packages"));
        Self(path, OnceLock::new())
    }

    fn sai(&self) -> &Sai {
        self.1.get_or_init(|| Sai::new(&self.0))
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

/// Copies a fixture's `tests/` tree (05 §13.08), `assets/` or `packages/`
/// folder, if it has one.
fn copy_tests_tree(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    std::fs::create_dir_all(to).unwrap();
    for entry in entries {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tests_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The paths of a fixture's test files, relative to the fixture.
fn tests_tree_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            tests_tree_files(root, &path, out);
        } else if path.to_string_lossy().ends_with(".tests.sr") {
            let relative = path.strip_prefix(root).unwrap();
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

static WORKSPACE_ID: AtomicU64 = AtomicU64::new(0);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixtures are checked in this many parts, each its own test, so each
/// stays under the suite's limit for one test alone. Part `k` takes the
/// fixtures whose place in the manifest is `k` modulo this, so each fixture
/// is in exactly one part.
const PARTS: usize = 3;

#[test]
fn accepts_the_first_part_of_the_fixtures_with_their_pins() {
    // Bless rewrites the whole manifest from the real output, so the
    // first part alone blesses, then checks every fixture against the
    // freshly written pins; the other parts check nothing then.
    if bless_mode() {
        bless_manifest_pins();
        let manifest = load_manifest();
        assert_all_fixtures(manifest.projects.iter().filter(|p| selected(&p.id)));
        return;
    }
    assert_fixture_part(0);
}

#[test]
fn accepts_the_second_part_of_the_fixtures_with_their_pins() {
    if !bless_mode() {
        assert_fixture_part(1);
    }
}

#[test]
fn accepts_the_third_part_of_the_fixtures_with_their_pins() {
    if !bless_mode() {
        assert_fixture_part(2);
    }
}

/// Checks the fixtures of `part` (see [`PARTS`]).
fn assert_fixture_part(part: usize) {
    assert_all_fixtures(
        manifest()
            .projects
            .iter()
            .enumerate()
            .filter(|(at, p)| at % PARTS == part && selected(&p.id))
            .map(|(_, p)| p),
    );
}

/// One fixture in this many is checked a second time, in its own
/// workspace, to show the output repeats byte for byte; a blessing checks
/// every fixture twice.
const REPEAT_EVERY: usize = 8;

/// Checks every fixture on the shared parallel runner.
fn assert_all_fixtures<'a>(projects: impl Iterator<Item = &'a Project>) {
    let projects: Vec<(usize, &Project)> = projects.enumerate().collect();
    common::for_each_fixture(
        &projects,
        |(_, project)| project.id.clone(),
        |&(index, project)| assert_one_fixture(project, index % REPEAT_EVERY == 0),
    );
}

fn assert_one_fixture(project: &Project, repeat: bool) {
    let fixture_dir = project
        .source
        .strip_prefix("tests/fixtures/conformance/")
        .unwrap();
    // The source path is like "borrow/invalid/borrow-of-moved-value.sr"
    // The fixture directory is "borrow/invalid/borrow-of-moved-value" (without .sr)
    let fixture_dir_path = fixture_dir.strip_suffix(".sr").unwrap_or(fixture_dir);
    let fixture_path = fixture_root().join(fixture_dir_path);
    // Both flat .sr and split dirs (types/ + src/) are valid
    let has_split = fixture_path.join("src/main.sr").is_file();
    let has_flat = fixture_root().join(fixture_dir).is_file();
    assert!(
        has_split || has_flat,
        "{}: {} is missing (needs src/main.sr or a flat .sr file)",
        project.id,
        fixture_path.display()
    );
    assert_fixture(project, repeat);
}

fn assert_fixture(project: &Project, repeat: bool) {
    let label = format!("fixture `{}`", project.id);

    let workspace = Workspace::with_fixture(project);
    let first = check(&workspace);

    // Determinism: a second full check must reproduce the payload byte for byte.
    let workspace_again = repeat.then(|| Workspace::with_fixture(project));
    if let Some(again) = &workspace_again {
        let second = check(again);
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap(),
            "{label}: repeated code.check payloads must be byte-identical"
        );
    }

    assert_diagnostic_shape(project);
    assert_result(&label, project, &first);
    assert_effects_pins(project, &workspace, workspace_again.as_ref());
    for check in &project.layout_checks {
        assert_layout(&label, project, check);
    }
}

/// The fixture's `src/main.sr` text, the source the `let <name>(`
/// scan reads to find the declared functions and impl methods.
fn fixture_source_text(project: &Project) -> String {
    let fixture_dir = project
        .source
        .strip_prefix("tests/fixtures/conformance/")
        .unwrap();
    let dir = fixture_dir
        .strip_suffix("/src/main.sr")
        .unwrap_or(fixture_dir.strip_suffix(".sr").unwrap_or(fixture_dir));
    let path = fixture_root().join(dir).join("src").join("main.sr");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
}

/// The exact `symbol.inspect` effects of one pinned key, the value a pin
/// compares against and a blessing writes.
fn inspected_effects(workspace: &Workspace, key: &str) -> serde_json::Value {
    inspected(workspace, key)["effects"].clone()
}

/// The whole `symbol.inspect` payload of one pinned key.
fn inspected(workspace: &Workspace, key: &str) -> serde_json::Value {
    let Some((module, name, kind)) = struck_lang::manifest::effects_pin_target(key) else {
        panic!("effects key `{key}` must be `<module>.<name>`");
    };
    workspace
        .sai()
        .dispatch(
            "symbol.inspect",
            serde_json::json!({ "symbol": { "module": module, "name": name, "kind": kind } }),
        )
        .unwrap_or_else(|error| panic!("symbol.inspect failed for effects pin `{key}`: {error:?}"))
}

/// Each pinned effects entry is compared with the real
/// `symbol.inspect` effects exactly, so a false "pure" fails; and a fixture
/// under a concern in `EFFECT_PIN_CONCERNS` must pin every top-level function and impl
/// method its `src/main.sr` declares, named if it misses one. The
/// whole `symbol.inspect` payload of each pinned key must be byte-identical
/// in the second, separate workspace, when there is one, which pins its
/// determinism.
fn assert_effects_pins(
    project: &Project,
    workspace: &Workspace,
    workspace_again: Option<&Workspace>,
) {
    let label = format!("fixture `{}`", project.id);
    if let Some(pins) = &project.effects {
        let entries = pins
            .as_object()
            .unwrap_or_else(|| panic!("{label}: `effects` must pin an object"));
        for key in entries.keys() {
            let payload = inspected(workspace, key);
            if let Some(again) = workspace_again {
                assert_eq!(
                    serde_json::to_string(&payload).unwrap(),
                    serde_json::to_string(&inspected(again, key)).unwrap(),
                    "{label}: repeated symbol.inspect payloads for `{key}` must be byte-identical"
                );
            }
            let actual = &payload["effects"];
            let pinned = &entries[key];
            assert_eq!(
                actual, pinned,
                "{label}: effects pin for `{key}` must match symbol.inspect exactly"
            );
        }
    }
    if struck_lang::manifest::EFFECT_PIN_CONCERNS.contains(&project.concern.as_str()) {
        let missing = struck_lang::manifest::missing_effects_pins(
            project.effects.as_ref(),
            "main",
            &fixture_source_text(project),
        );
        assert!(
            missing.is_empty(),
            "{label}: must pin the declared effects of every function and method, missing {missing:?}"
        );
    }
}

fn check(workspace: &Workspace) -> serde_json::Value {
    // The largest page (04 §11.03), so a fixture's pins are never cut to the
    // default 200 items.
    workspace
        .sai()
        .dispatch(
            "code.check",
            serde_json::json!({
                "project_root": workspace.root().display().to_string(),
                "output_budget": { "max_items": 2000, "max_bytes": 4_194_304 },
            }),
        )
        .unwrap_or_else(|error| panic!("code.check failed: {error:?}"))
}

fn manifest_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance/manifest.json")
}

/// Bless mode: with `STRUCK_BLESS=1`, the run that
/// would compare the pins instead derives them from the real output,
/// rewrites the manifest, and prints which fixtures changed. Without the
/// variable nothing is written.
fn bless_mode() -> bool {
    std::env::var("STRUCK_BLESS").ok().as_deref() == Some("1")
}

/// Re-derives every fixture's `diagnostics`, `safety_fact_pairs` and
/// `extern_items` from a real `code.check` — each checked twice, so the
/// pins stay deterministic — and its `effects` from `symbol.inspect`
/// (`derived_effects_pins`), then writes the blessed manifest. `id`,
/// `concern`, `mode`, `source`, `layout_checks` and `run` are carried over
/// untouched.
fn bless_manifest_pins() {
    let path = manifest_path();
    let old_text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    let projects: Vec<&Project> = manifest()
        .projects
        .iter()
        .filter(|p| selected(&p.id))
        .collect();
    let actual: std::collections::BTreeMap<String, FixtureActual> = common::for_each_fixture(
        &projects,
        |project| project.id.clone(),
        |project| {
            let workspace = Workspace::with_fixture(project);
            let first = check(&workspace);
            let second = check(&Workspace::with_fixture(project));
            assert_eq!(
                serde_json::to_string(&first).unwrap(),
                serde_json::to_string(&second).unwrap(),
                "fixture `{}`: repeated code.check payloads must be byte-identical",
                project.id
            );
            (
                project.id.clone(),
                FixtureActual {
                    diagnostics: Some(pinned_diagnostics(&first)),
                    safety_fact_pairs: Some(pinned_safety_fact_pairs(&first)),
                    extern_items: Some(pinned_extern_items(&first)),
                    run: None,
                    effects: derived_effects_pins(project, &workspace),
                },
            )
        },
    )
    .into_iter()
    .collect();
    let new_text = bless(&old_text, &actual);
    let changed = changed_fixtures(&old_text, &new_text);
    std::fs::write(&path, &new_text)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", path.display()));
    if changed.is_empty() {
        println!("bless: every fixture was already pinned correctly");
    } else {
        println!("bless: re-pinned {}", changed.join(", "));
    }
}

/// The effects pins a blessing writes: a fixture under a concern in `EFFECT_PIN_CONCERNS`
/// pins every declared top-level function and impl method of its
/// `src/main.sr`; any other fixture keeps the keys it already pinned, with
/// refreshed values, and a fixture with no `effects` field keeps none.
fn derived_effects_pins(project: &Project, workspace: &Workspace) -> Option<serde_json::Value> {
    if struck_lang::manifest::EFFECT_PIN_CONCERNS.contains(&project.concern.as_str()) {
        let mut pins = serde_json::Map::new();
        for key in
            struck_lang::manifest::declared_effects_pins("main", &fixture_source_text(project))
        {
            let value = inspected_effects(workspace, &key);
            pins.insert(key, value);
        }
        return Some(serde_json::Value::Object(pins));
    }
    project.effects.as_ref().map(|pinned| {
        let mut refreshed = serde_json::Map::new();
        for key in pinned.as_object().expect("`effects` pins an object").keys() {
            let value = inspected_effects(workspace, key);
            refreshed.insert(key.clone(), value);
        }
        serde_json::Value::Object(refreshed)
    })
}

/// A `code.check` payload's diagnostics in the manifest's pinned form:
/// code, rule, message, primary byte range, and the related ranges with
/// their messages.
fn pinned_diagnostics(payload: &serde_json::Value) -> serde_json::Value {
    serde_json::json!(payload["diagnostics"]
        .as_array()
        .expect("code.check must return diagnostics")
        .iter()
        .map(|diagnostic| {
            serde_json::json!({
                "code": diagnostic["code"],
                "rule": diagnostic["rule"],
                "message": diagnostic["message"],
                "range": [
                    diagnostic["primary"]["start_byte"],
                    diagnostic["primary"]["end_byte"]
                ],
                "related": diagnostic["related"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|related| serde_json::json!([
                        related["range"]["start_byte"],
                        related["range"]["end_byte"]
                    ]))
                    .collect::<Vec<_>>(),
                "related_messages": diagnostic["related"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|related| related["message"].clone())
                    .collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>())
}

/// A `code.check` payload's ownership facts as the manifest's normalized
/// `operation:state` pairs, sorted the way the manifest pins them.
fn pinned_safety_fact_pairs(payload: &serde_json::Value) -> serde_json::Value {
    let mut pairs: Vec<String> = payload["safety_facts"]
        .as_array()
        .expect("code.check must return safety_facts")
        .iter()
        .map(|fact| {
            format!(
                "{}:{}",
                fact["operation"].as_str().unwrap_or_default(),
                fact["state"].as_str().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>();
    pairs.sort();
    serde_json::json!(pairs)
}

/// A `code.check` payload's `extern` items in the manifest's pinned form.
fn pinned_extern_items(payload: &serde_json::Value) -> serde_json::Value {
    serde_json::json!(payload["extern_items"]
        .as_array()
        .expect("code.check must return extern_items")
        .iter()
        .map(|item| {
            serde_json::json!({
                "name": item["name"],
                "kind": item["kind"],
                "direction": item["direction"],
                "symbol": item["symbol"],
                "mutable": item["mutable"],
            })
        })
        .collect::<Vec<_>>())
}

fn assert_diagnostic_shape(project: &Project) {
    assert!(
        project.run.is_none() || project.mode == "valid",
        "fixture `{}`: only a valid fixture can pin a run",
        project.id
    );
    if project.mode == "valid" {
        assert!(
            project.diagnostics.is_empty(),
            "valid fixture `{}` must pin zero diagnostics",
            project.id
        );
        for check in &project.layout_checks {
            assert!(
                check.error.is_none(),
                "valid fixture `{}`: a valid fixture must not pin layout errors",
                project.id
            );
        }
    } else {
        // Some violations (invalid `@align`, unions) surface only through
        // `layout.inspect`; an invalid fixture must pin at least one
        // violation, as either a diagnostic or a layout error.
        let has_layout_error = project
            .layout_checks
            .iter()
            .any(|check| check.error.is_some());
        assert!(
            !project.diagnostics.is_empty() || has_layout_error,
            "invalid fixture `{}` must pin at least one violation (diagnostic or layout error)",
            project.id
        );
        for check in &project.layout_checks {
            assert!(
                check.error.is_some(),
                "invalid fixture `{}`: a pinned layout check in an invalid fixture must expect an error",
                project.id
            );
        }
    }
    for check in &project.layout_checks {
        assert!(
            check.error.is_some() == (project.mode == "invalid"),
            "fixture `{}`: layout error expectations must agree with the mode",
            project.id
        );
    }
}

fn assert_result(label: &str, project: &Project, result: &serde_json::Value) {
    let expected_checked: Vec<String> = {
        let mut files = vec!["src/main.sr".to_string()];
        let fixture_dir = project
            .source
            .strip_prefix("tests/fixtures/conformance/")
            .unwrap();
        // Strip `/src/main.sr` to get the fixture directory name
        let dir = fixture_dir
            .strip_suffix("/src/main.sr")
            .unwrap_or(fixture_dir.strip_suffix(".sr").unwrap_or(fixture_dir));
        let fixture_path = fixture_root().join(dir);
        let types_path = fixture_path.join("types").join("main.srd");
        if types_path.is_file() {
            files.push("types/main.srd".to_string());
        }
        if fixture_path.join("struck.json").is_file() {
            files.push("struck.json".to_string());
        }
        tests_tree_files(&fixture_path, &fixture_path.join("tests"), &mut files);
        files.sort();
        files
    };
    let actual_checked: Vec<String> = result["checked_files"]
        .as_array()
        .expect("checked_files must be an array")
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect();
    let mut sorted_actual = actual_checked.clone();
    sorted_actual.sort();
    assert_eq!(
        sorted_actual, expected_checked,
        "{label}: the staged sources must match the project layout"
    );

    let actual_diagnostics = result
        .get("diagnostics")
        .and_then(serde_json::Value::as_array)
        .expect("code.check must return diagnostics");
    assert_eq!(
        actual_diagnostics.len(),
        project.diagnostics.len(),
        "{label}: expected {} diagnostics, got {}",
        project.diagnostics.len(),
        actual_diagnostics.len(),
    );
    for (expected, actual) in project.diagnostics.iter().zip(actual_diagnostics.iter()) {
        assert_eq!(actual["code"], expected.code, "{label}: diagnostic code");
        assert_eq!(actual["rule"], expected.rule, "{label}: diagnostic rule");
        assert_eq!(
            actual["message"],
            expected.message,
            "{label}: diagnostic message for {code}",
            code = expected.code
        );
        assert_eq!(
            actual["primary"]["start_byte"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok()),
            Some(expected.range[0]),
            "{label}: primary start for {code}",
            code = expected.code
        );
        assert_eq!(
            actual["primary"]["end_byte"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok()),
            Some(expected.range[1]),
            "{label}: primary end for {code}",
            code = expected.code
        );
        assert!(
            actual["primary"]["path"].as_str().is_some(),
            "{label}: primary path for {code}",
            code = expected.code
        );
        // Related ranges and their messages are pinned byte-for-byte.
        let actual_related = actual["related"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        assert_eq!(
            actual_related.len(),
            expected.related.len(),
            "{label}: related range count for {code}",
            code = expected.code
        );
        for (i, (expected_range, actual_range)) in expected
            .related
            .iter()
            .zip(actual_related.iter())
            .enumerate()
        {
            assert_eq!(
                actual_range["range"]["start_byte"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok()),
                Some(expected_range[0]),
                "{label}: related start for {code} #{i}",
                code = expected.code
            );
            assert_eq!(
                actual_range["range"]["end_byte"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok()),
                Some(expected_range[1]),
                "{label}: related end for {code} #{i}",
                code = expected.code
            );
            assert_eq!(
                actual_range["message"].as_str(),
                Some(expected.related_messages[i].as_str()),
                "{label}: related message for {code} #{i}",
                code = expected.code
            );
        }
    }
    // Ownership facts are compared as the normalized (operation, state) set.
    let facts = result
        .get("safety_facts")
        .and_then(serde_json::Value::as_array)
        .expect("code.check must return safety_facts");
    let mut actual_pairs: Vec<String> = facts
        .iter()
        .map(|fact| {
            format!(
                "{}:{}",
                fact["operation"].as_str().unwrap_or_default(),
                fact["state"].as_str().unwrap_or_default()
            )
        })
        .collect();
    actual_pairs.sort();
    let mut expected_pairs = project.safety_fact_pairs.clone();
    expected_pairs.sort();
    assert_eq!(
        actual_pairs, expected_pairs,
        "{label}: normalized (operation, state) fact pairs"
    );

    // Extern items: (name, kind, direction, symbol, mutable).
    let actual_items = result
        .get("extern_items")
        .and_then(serde_json::Value::as_array)
        .expect("code.check must return extern_items");
    assert_eq!(
        actual_items.len(),
        project.extern_items.len(),
        "{label}: extern item count"
    );
    let mut actual: Vec<(String, String, String, String, bool)> = actual_items
        .iter()
        .map(|item| {
            (
                item["name"].as_str().unwrap_or_default().to_owned(),
                item["kind"].as_str().unwrap_or_default().to_owned(),
                item["direction"].as_str().unwrap_or_default().to_owned(),
                item["symbol"].as_str().unwrap_or_default().to_owned(),
                item["mutable"].as_bool().unwrap_or(false),
            )
        })
        .collect();
    actual.sort();
    let mut expected: Vec<(String, String, String, String, bool)> = project
        .extern_items
        .iter()
        .map(|item| {
            (
                item.name.clone(),
                item.kind.clone(),
                item.direction.clone(),
                item.symbol.clone(),
                item.mutable,
            )
        })
        .collect();
    expected.sort();
    assert_eq!(
        actual, expected,
        "{label}: extern items (name, kind, direction, symbol, mutable)"
    );
}

fn assert_layout(label: &str, project: &Project, check: &LayoutCheck) {
    let workspace = Workspace::with_fixture(project);
    let params = serde_json::json!({
        "type": { "module": check.module, "name": check.name },
        "target": TARGET,
    });
    let result = Sai::new(workspace.root()).dispatch("layout.inspect", params);
    match &check.error {
        Some(expected_error) => {
            let operation = match result {
                Err(SaiCallError::Operation(operation)) => operation,
                Err(other) => {
                    panic!("{label}: layout.inspect failed with an unexpected error: {other:?}")
                }
                Ok(_) => panic!(
                    "{label}: layout.inspect must fail with {} for {}.{}",
                    expected_error.sai_code, check.module, check.name
                ),
            };
            assert_eq!(
                operation.sai_code, expected_error.sai_code,
                "{label}: SAI error code"
            );
            assert_eq!(
                operation.details["code"].as_str(),
                Some(expected_error.code.as_str()),
                "{label}: layout diagnostic code"
            );
        }
        None => {
            let facts = match result {
                Ok(facts) => facts,
                Err(error) => panic!("{label}: layout.inspect failed: {error:?}"),
            };
            assert_eq!(
                facts["representation"].as_str(),
                check.representation.as_deref(),
                "{label}: representation"
            );
            assert_eq!(facts["size"].as_u64(), check.size, "{label}: size");
            assert_eq!(
                facts["alignment"].as_u64(),
                check.alignment,
                "{label}: alignment"
            );
            assert_eq!(facts["padding"].as_u64(), check.padding, "{label}: padding");
            assert_eq!(
                facts.get("union"),
                check.union.as_ref(),
                "{label}: union tag and payload"
            );
            let fields = facts
                .get("fields")
                .and_then(serde_json::Value::as_array)
                .expect("layout facts must include fields");
            let expected_fields = check.fields.as_deref().unwrap_or_default();
            assert_eq!(fields.len(), expected_fields.len(), "{label}: field count");
            for (expected, actual) in expected_fields.iter().zip(fields.iter()) {
                assert_eq!(actual["name"], expected.name, "{label}: field name");
                assert_eq!(
                    actual["offset"].as_u64(),
                    Some(expected.offset),
                    "{label}: field offset {}",
                    expected.name
                );
                assert_eq!(
                    actual["padding"].as_u64(),
                    Some(expected.padding),
                    "{label}: field padding {}",
                    expected.name
                );
                assert_eq!(
                    actual["size"].as_u64(),
                    Some(expected.size),
                    "{label}: field size {}",
                    expected.name
                );
                assert_eq!(
                    actual["alignment"].as_u64(),
                    Some(expected.alignment),
                    "{label}: field alignment {}",
                    expected.name
                );
                // From SAI 1.5.0 a field's type is a `TypeExpr`; the
                // manifest pins its name.
                assert_eq!(
                    actual["type"]["name"], expected.type_name,
                    "{label}: field type {}",
                    expected.name
                );
            }
        }
    }
}

/// Every diagnostic code the suite pins must be explainable through the SAI
/// `code.explain` endpoint with its rule, summary, cause, and repairs.
#[test]
fn accepts_every_pinned_diagnostic_code_as_explained() {
    let codes: std::collections::BTreeSet<&str> = manifest()
        .projects
        .iter()
        .flat_map(|project| {
            project
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
        })
        .collect();
    assert!(
        !codes.is_empty(),
        "the manifest must pin at least one diagnostic code"
    );
    let workspace = Workspace::with_fixture(&manifest().projects[0]);
    let sai = Sai::new(workspace.root());
    for code in codes {
        let result = sai
            .dispatch(
                "code.explain",
                serde_json::json!({ "diagnostic_code": code }),
            )
            .unwrap_or_else(|error| panic!("code.explain failed for {code}: {error:?}"));
        assert_eq!(result["code"], *code, "explanations must echo their code");
        assert!(
            result["rule"].as_str().is_some_and(|rule| !rule.is_empty()),
            "{code}: explanation must include its rule"
        );
        assert!(
            result["summary"]
                .as_str()
                .is_some_and(|summary| !summary.is_empty()),
            "{code}: explanation must include a summary"
        );
        assert!(
            result["cause"]
                .as_str()
                .is_some_and(|cause| !cause.is_empty()),
            "{code}: explanation must include a cause"
        );
        assert!(
            result["repairs"].is_array(),
            "{code}: explanation must include repairs"
        );
    }
}
