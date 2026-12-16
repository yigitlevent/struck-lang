use crate::test_support::TempProject;

/// The project root maps normalized paths to their module path components.
#[test]
fn accepts_normalized_paths_as_case_sensitive_module_paths() {
    let project = TempProject::new("project");
    project.write("types/user.srd", "type User = { name: String; }");
    project.write("src/user.sr", "import types/user; fn main() {}");
    let project = crate::project::load_project(&project.0).unwrap();
    assert!(project
        .modules
        .iter()
        .any(|m| m.module_path == vec!["user"]));
}

/// Rejects paths that start with `/` or contain `\`.
#[test]
fn rejects_absolute_traversal_and_invalid_module_segments() {
    // Create a setup where path validation matters
    assert!(crate::project::normalize_source_path("").is_err());
    assert!(crate::project::normalize_source_path("/foo").is_err());
    assert!(crate::project::normalize_source_path(r"foo\bar").is_err());
    assert!(crate::project::normalize_source_path("..").is_err());
    assert!(crate::project::normalize_source_path("./").is_err());
}

/// A module segment can't be a word the lexer reserves, and can be any other
/// identifier.
#[test]
fn rejects_module_segments_that_are_lexer_keywords() {
    use crate::project::normalize_source_path;
    for reserved in [
        "this", "Self", "pub", "move", "copy", "ref", "unsafe", "true",
    ] {
        let path = format!("src/{reserved}.sr");
        assert!(
            normalize_source_path(&path).is_err(),
            "{path} should be rejected"
        );
    }
    // `priv` is no longer a keyword.
    assert!(normalize_source_path("src/priv.sr").is_ok());
}

/// Content problems are diagnostics, so loading succeeds on any readable files.
#[test]
fn accepts_projects_whose_sources_have_errors() {
    let project = TempProject::new("project");
    project.write("types/a.srd", "type User = { name: i32; }");
    project.write("types/b.srd", "type User = { name: i32; }");
    project.write("types/broken.srd", "type L = { v: i32 ");
    let loaded = crate::project::load_project(&project.0).unwrap();
    assert_eq!(loaded.modules.len(), 3);
}

/// `src/<p>.sr` and `types/<p>.srd` share the module path `<p>`.
#[test]
fn accepts_module_kind_and_path_from_the_source_location() {
    use crate::project::{ModuleKind, ModuleSource};
    let code = ModuleSource::new("src/geo/shape.sr", String::new()).unwrap();
    assert_eq!(
        (code.kind, code.module_path.clone()),
        (ModuleKind::Code, vec!["geo".to_owned(), "shape".to_owned()])
    );
    let schema = ModuleSource::new("types/geo/shape.srd", String::new()).unwrap();
    assert_eq!(
        (schema.kind, schema.module_path),
        (ModuleKind::Schema, code.module_path)
    );
    for invalid in [
        "main.sr",
        "src/main.srd",
        "types/main.sr",
        "lib/main.sr",
        "src/1bad.sr",
    ] {
        assert!(
            ModuleSource::new(invalid, String::new()).is_err(),
            "{invalid}"
        );
    }
}

/// Rejects using reserved keywords as module identifiers.
#[test]
fn rejects_builtin_as_a_project_module() {
    assert!(crate::project::module_path_for_source("import.sr").is_err());
    assert!(crate::project::module_path_for_source("type.sr").is_err());
}

/// Sources are loaded deterministically.
#[test]
fn accepts_source_files_in_deterministic_order_without_build_metadata() {
    let project = TempProject::new("project");
    project.write("src/dir/a.sr", "fn main() {}");
    project.write("src/dir/b.sr", "fn main() {}");
    let project = crate::project::load_project(&project.0).unwrap();
    // Deterministic ordering: a.sr before b.sr
    assert_eq!(project.modules[0].source_path, "src/dir/a.sr");
    assert_eq!(project.modules[1].source_path, "src/dir/b.sr");
}

// `load_project` reads `struck.json`.

/// The codes of a checked project's diagnostics.
fn codes_of(project: &TempProject) -> Vec<String> {
    let loaded = crate::project::load_project(&project.0).expect("the project loads");
    crate::driver::check_project(loaded)
        .analysis
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect()
}

const MANIFEST: &str = r#"{ "name": "demo", "version": "0.1.0" }"#;

#[test]
fn accepts_a_project_without_a_manifest_as_before() {
    let project = TempProject::with_source("no-manifest", "let helper() { }");
    let loaded = crate::project::load_project(&project.0).expect("loads");
    assert!(loaded.manifest.is_none(), "no manifest file {loaded:?}");
    assert!(
        codes_of(&project).is_empty(),
        "no `main` needed without a manifest"
    );
}

#[test]
fn accepts_a_manifest_read_and_validated_with_the_project() {
    let project = TempProject::with_source("manifest", "let main() { }");
    project.write("struck.json", MANIFEST);
    let loaded = crate::project::load_project(&project.0).expect("loads");
    assert_eq!(
        loaded.manifest.as_ref().map(|file| file.text()),
        Some(MANIFEST),
        "the manifest is loaded"
    );
    let checked = crate::driver::check_project(loaded);
    assert!(
        checked.analysis.diagnostics.is_empty(),
        "{:?}",
        checked.analysis.diagnostics
    );
    assert_eq!(
        checked
            .resolved
            .manifest
            .as_ref()
            .map(|manifest| manifest.name.as_str()),
        Some("demo"),
        "the parsed manifest is kept"
    );
}

#[test]
fn rejects_an_invalid_manifest_with_its_diagnostics() {
    let project = TempProject::with_source("bad-manifest", "let main() { }");
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "colour": 1 }"#,
    );
    let loaded = crate::project::load_project(&project.0).expect("loads");
    let checked = crate::driver::check_project(loaded);
    let found: Vec<_> = checked
        .analysis
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.primary.path.as_str()))
        .collect();
    assert_eq!(found, vec![("M0002", "struck.json")], "{found:?}");
}

#[test]
fn rejects_a_binary_without_main() {
    let project = TempProject::with_source("binary", "let helper() { }");
    project.write("struck.json", MANIFEST);
    assert_eq!(codes_of(&project), vec!["M0006"], "a binary needs `main`");
    project.write("src/main.sr", "let main(): i32 { return 0; }");
    assert!(codes_of(&project).is_empty(), "`main` in src/main.sr");
    project.write("src/main.sr", "let helper() { }");
    project.write("src/other.sr", "let main() { }");
    assert_eq!(
        codes_of(&project),
        vec!["M0006"],
        "`main` must be in src/main.sr"
    );
}

#[test]
fn accepts_a_library_without_main() {
    let project = TempProject::with_source("library", "let helper() { }");
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "kind": "library" }"#,
    );
    assert!(codes_of(&project).is_empty(), "a library needs no `main`");
}

#[test]
fn accepts_a_manifest_change_seen_by_sai() {
    let project = TempProject::with_source("sai-manifest", "let main() { }");
    project.write("struck.json", MANIFEST);
    let sai = crate::sai::Sai::new(&project.0);
    let check = || {
        sai.dispatch("code.check", serde_json::json!({}))
            .expect("code.check answers")
    };
    let first = check();
    assert_eq!(first["diagnostics"], serde_json::json!([]), "{first}");
    assert!(
        first["checked_files"]
            .as_array()
            .is_some_and(|files| files.iter().any(|file| file == "struck.json")),
        "the manifest is a checked file {first}"
    );
    project.write("struck.json", r#"{ "name": "demo" }"#);
    let second = check();
    assert_eq!(
        second["diagnostics"][0]["code"], "M0003",
        "not the cached result {second}"
    );
    assert_ne!(
        first["meta"]["snapshot"], second["meta"]["snapshot"],
        "a new snapshot"
    );
}

/// The diagnostics of a project, with their messages.
fn diagnostics_of(project: &TempProject) -> Vec<crate::diagnostic::Diagnostic> {
    let loaded = crate::project::load_project(&project.0).expect("the project loads");
    crate::driver::check_project(loaded).analysis.diagnostics
}

const LAYERED_MAIN: &str = "let main() {\n\
       let b = Box.new(1);\n\
       let mut v: Vec<i32> = Vec.new();\n\
       Vec.push(mut v, 2);\n\
       print(\"hi\");\n\
       let o: Option<i32> = Option.None;\n\
     }";

#[test]
fn rejects_each_use_of_a_standard_library_layer_the_manifest_does_not_enable() {
    let project = TempProject::with_source("layers-core", LAYERED_MAIN);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["core"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let found: Vec<(&str, &str)> = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    let named = |name: &str, layer: &str| {
        found.iter().any(|(code, message)| {
            *code == "M0007"
                && message.contains(&format!("`{name}`"))
                && message.contains(&format!("`{layer}`"))
        })
    };
    assert!(named("Box", "alloc"), "{found:?}");
    assert!(named("Vec", "collections"), "{found:?}");
    assert!(named("print", "io"), "{found:?}");
    assert!(
        !found
            .iter()
            .any(|(_, message)| message.contains("`Option`")),
        "`Option` is core {found:?}"
    );
    assert_eq!(
        found.iter().filter(|(code, _)| *code == "M0007").count(),
        5,
        "one per use: Box, Vec twice in the type and calls ({found:?})"
    );
    let vec_use = diagnostics
        .iter()
        .find(|diagnostic| diagnostic.message.contains("`Vec`"))
        .unwrap();
    assert_eq!(vec_use.primary.path, "src/main.sr", "{vec_use:?}");
    assert_eq!(vec_use.rule, "manifest.layer_disabled");
}

#[test]
fn accepts_the_layers_the_manifest_enables_or_no_manifest() {
    let project = TempProject::with_source("layers-all", LAYERED_MAIN);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections", "io"] }"#,
    );
    assert_eq!(codes_of(&project), Vec::<String>::new());
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": "default" }"#,
    );
    assert_eq!(codes_of(&project), Vec::<String>::new());
    let unmanaged = TempProject::with_source("layers-none", LAYERED_MAIN);
    assert_eq!(codes_of(&unmanaged), Vec::<String>::new());
}

/// The inherent methods `prelude.srd` declares, as `(type, name)`.
fn prelude_operations() -> Vec<(String, String)> {
    crate::project::prelude_methods(crate::project::PRELUDE_PATH)
        .into_iter()
        .map(|(ty, method)| (ty, method.name))
        .collect()
}

// An entry names an operation the prelude declares, or is
// marked as built into the checker and the prelude doesn't declare it.
#[test]
fn accepts_every_known_operation_declared_in_the_prelude() {
    let declared = prelude_operations();
    let wrong: Vec<String> = crate::project::KNOWN
        .iter()
        .filter(|known| {
            let found = declared
                .iter()
                .any(|(ty, name)| ty == known.ty && name == known.name);
            found != known.declared
        })
        .map(|known| format!("{}.{}", known.ty, known.name))
        .collect();
    assert!(
        wrong.is_empty(),
        "each entry is declared exactly when it says so {wrong:?}"
    );
}

// The primitives are exactly the operations the prelude declares on its
// raw types and its pointers (04 §11.02, 02 §06.06).
#[test]
fn accepts_the_operations_of_the_raw_types_as_the_primitives() {
    let mut declared: Vec<(String, String)> = prelude_operations()
        .into_iter()
        .filter(|(ty, name)| {
            ty.starts_with("Raw")
                || ty.starts_with("Pointer")
                // `min`, `max` and `clamp` are Struck (02 §07.06.11).
                || (ty == "Math" && !["min", "max", "clamp"].contains(&name.as_str()))
                // `Mem.replace` moves a value in place (02 §06.01.03).
                || ty == "Mem"
        })
        .collect();
    declared.sort();
    let mut listed: Vec<(String, String)> = crate::project::PRIMITIVES
        .iter()
        .map(|(ty, name, _)| ((*ty).to_owned(), (*name).to_owned()))
        .collect();
    listed.sort();
    assert_eq!(declared, listed);
    assert!(
        crate::project::primitive("RawBuffer", "resize").is_some()
            && crate::project::primitive("Vec", "push").is_none(),
        "a primitive is found by its type and name"
    );
}

#[test]
fn rejects_a_duplicate_known_operation() {
    let mut names: Vec<String> = crate::project::KNOWN
        .iter()
        .map(|known| format!("{}.{}", known.ty, known.name))
        .collect();
    let count = names.len();
    names.sort();
    names.dedup();
    assert!(names.len() == count, "an operation has one entry {names:?}");
}

// The direction that catches a new operation left out of the table: every
// chain operation the prelude declares has an entry with its role.
#[test]
fn accepts_every_prelude_step_and_consumer_as_known() {
    use crate::project::Chain;
    let steps = ["map", "filter", "zip", "zipMut", "enumerate"];
    let consumers = ["fold", "sum", "count", "any", "all", "find", "collect"];
    let mut seen = 0;
    for (ty, name) in prelude_operations() {
        if !["Slice", "Vec", "Sequence"].contains(&ty.as_str()) {
            continue;
        }
        let expected = if steps.contains(&name.as_str()) {
            Chain::Step
        } else if consumers.contains(&name.as_str()) {
            Chain::Consumer
        } else {
            continue;
        };
        seen += 1;
        let role = crate::project::chain_role(&ty, &name);
        assert!(role == expected, "`{ty}.{name}` is {role:?}");
    }
    assert!(
        seen >= 30,
        "the prelude declares the chain operations {seen}"
    );
}

// The table states what the lists it replaced stated.
#[test]
fn accepts_the_same_allocating_operations_as_before() {
    let before = [
        "Box.new",
        "Box.newIn",
        "Box.tryNew",
        "Box.tryNewIn",
        "RawBuffer.resize",
        "RawShared.new",
        "Rc.new",
        "Arc.new",
        "RawShared.tryAllocate",
        "RawThread.new",
        "Rc.tryNew",
        "Arc.tryNew",
        "Slice.map",
        "Slice.filter",
        "Slice.zip",
        "Slice.zipMut",
        "Slice.enumerate",
        "Vec.map",
        "Vec.zip",
        "Vec.enumerate",
        "Vec.collect",
        "Vec.withCapacity",
        "Vec.from",
        "Vec.push",
        "Vec.tryPush",
        "Vec.insert",
        "Vec.tryInsert",
        "Vec.reserve",
        "Vec.tryReserve",
        "Vec.extend",
        "Vec.tryExtend",
        "String.from",
        "String.push",
        "String.tryPush",
        "String.fromUtf8Lossy",
        "Table.push",
        "Table.pushHandle",
        "Table.tryPush",
        "Table.tryPushHandle",
        "Table.insert",
        "Table.tryInsert",
        "Table.reserve",
        "Table.tryReserve",
        "Table.extend",
        "Table.tryExtend",
        "Table.extendRows",
        "Table.tryExtendRows",
        "Table.add",
        "Table.tryAdd",
        "Table.addHandle",
        "Table.tryAddHandle",
        "Deque.withCapacity",
        "Deque.pushBack",
        "Deque.pushFront",
        "PriorityQueue.withCapacity",
        "PriorityQueue.push",
        "BitSet.insert",
        "BitSet.union",
    ];
    assert_same_set(&before, |known| known.allocates);
}

#[test]
fn accepts_the_same_element_dropping_operations_as_before() {
    let before = [
        "Vec.filter",
        "Vec.find",
        "Vec.any",
        "Vec.all",
        "Vec.count",
        "Vec.zip",
        "Vec.clear",
        "Vec.retain",
        "Deque.clear",
        "PriorityQueue.clear",
        "RawShared.destroy",
        "Sequence.filter",
        "Sequence.find",
        "Sequence.any",
        "Sequence.all",
        "Sequence.count",
        "Sequence.zip",
        "Vec.tryFold",
        "Vec.tryForEach",
        "Sequence.tryFold",
        "Sequence.tryForEach",
        "Sequence.takeWhile",
        "Sequence.first",
        "Sequence.last",
        "Sequence.contains",
        "Sequence.min",
        "Sequence.max",
    ];
    assert_same_set(&before, |known| known.drops_elements);
}

#[test]
fn accepts_the_same_sequence_sources_as_before() {
    let before = [
        "Slice.sequence",
        "Slice.sequenceMut",
        "Slice.chunks",
        "Slice.chunksMut",
        "Slice.windows",
        "Slice.groupBy",
        "Sequence.unfold",
        "String.bytes",
        "String.chars",
        "String.split",
        "String.lines",
        "Table.rows",
        "Table.rowsMut",
        "Vec.drain",
    ];
    assert_same_set(&before, |known| {
        known.chain == crate::project::Chain::Source
    });
}

fn assert_same_set(before: &[&str], holds: impl Fn(&crate::project::Known) -> bool) {
    let mut before: Vec<String> = before.iter().map(|name| (*name).to_owned()).collect();
    let mut now: Vec<String> = crate::project::KNOWN
        .iter()
        .filter(|known| holds(known))
        .map(|known| format!("{}.{}", known.ty, known.name))
        .collect();
    before.sort();
    now.sort();
    assert!(
        before == now,
        "the table has {now:?}, the lists had {before:?}"
    );
}

#[test]
fn rejects_thread_spawn_without_the_concurrent_layer() {
    let project = TempProject::with_source(
        "layers-concurrent",
        "let main(): i64 {\n\
           let h = Thread.spawn(move () => { let n: i64 = 1; return n; });\n\
           let zero: i64 = 0;\n\
           let m = Mutex.new(zero);\n\
           return JoinHandle.join(move h);\n\
         }",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    for name in ["Thread", "Mutex", "JoinHandle"] {
        assert!(
            layered
                .iter()
                .any(|message| message.contains(&format!("`{name}`"))
                    && message.contains("`concurrent`")),
            "{name}: {layered:?}"
        );
    }
}

// 02 §08.02.01: the address types are the `net` layer's, so a project
// that leaves it out sees none of them.
#[test]
fn rejects_addresses_without_the_net_layer() {
    let project = TempProject::with_source(
        "layers-net",
        "let main(): i32 {\n\
           let at = SocketAddress { address: IpAddress.V4 { bytes: [127, 0, 0, 1] }; port: 80 };\n\
           let failed: NetError = NetError.NotFound;\n\
           return 0;\n\
         }",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections", "io"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    for name in ["SocketAddress", "IpAddress", "NetError"] {
        assert!(
            layered
                .iter()
                .any(|message| message.contains(&format!("`{name}`")) && message.contains("`net`")),
            "{name}: {layered:?}"
        );
    }
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["net"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// 02 §08.02.01: the JSON types are the `json` layer's, so a project that
// leaves it out sees none of them.
#[test]
fn rejects_json_without_the_json_layer() {
    let project = TempProject::with_source(
        "layers-json",
        "let main(): i32 {\n\
           let doc = Json.parse(\"[1]\");\n\
           let field = JsonField { key: String.from(\"k\"); value: Json.Null; };\n\
           let kind: JsonErrorKind = JsonErrorKind.TooDeep;\n\
           return 0;\n\
         }",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections", "io"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    for name in ["Json", "JsonField", "JsonErrorKind"] {
        assert!(
            layered
                .iter()
                .any(|message| message.contains(&format!("`{name}`")) && message.contains("`json`")),
            "{name}: {layered:?}"
        );
    }
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["collections", "json"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_parallel_for_without_the_concurrent_layer() {
    let source = "let fill(mut out: Vec<i64>, n: usize) {\n\
                    parallel for (let i in 0..n) { out[i] = 1; }\n\
                  }\n\
                  let main(): i32 { return 0; }";
    let project = TempProject::with_source("layers-parallel", source);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .collect();
    assert_eq!(layered.len(), 1, "{diagnostics:?}");
    assert!(
        layered[0].message.contains("`parallel for`")
            && layered[0].message.contains("`concurrent`"),
        "{layered:?}"
    );
    let start = layered[0].primary.start_byte as usize;
    assert_eq!(
        &source[start..layered[0].primary.end_byte as usize],
        "parallel"
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections", "concurrent"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "M0007"),
        "{diagnostics:?}"
    );
}

// A string literal with parts builds a `String` (02 §08.02): without the
// `collections` layer it is one M0007 at the literal, not one per piece.
#[test]
fn rejects_an_interpolated_literal_without_the_collections_layer_once() {
    let source =
        "let main(): i32 {\n    let n = 1;\n    let s = \"{n} and {n}!\";\n    return 0;\n}";
    let project = TempProject::with_source("layers-interpolated", source);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["io"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .collect();
    assert!(layered.len() == 1, "one report {diagnostics:?}");
    let range = &layered[0].primary;
    assert!(
        &source[range.start_byte as usize..range.end_byte as usize] == "\"{n} and {n}!\"",
        "at the literal {range:?}"
    );
}

// `IoError` is a name of the `io` layer (02 §08.02): a project without
// `io` in `stl` gets M0007 where it names it.
#[test]
fn rejects_io_error_without_the_io_layer() {
    let source = "let fail(): IoError { return IoError.NotFound; }\n\
                  let main(): i32 { return 0; }";
    let project = TempProject::with_source("layers-io-error", source);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<_> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .collect();
    assert!(
        !layered.is_empty()
            && layered
                .iter()
                .all(|diagnostic| diagnostic.message.contains("`io`")),
        "{diagnostics:?}"
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections", "io"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

/// The prelude's diagnostics when it holds only the `loaded` layers.
fn prelude_diagnostics(
    project: &TempProject,
    loaded: [bool; crate::project::LAYER_COUNT],
) -> Vec<crate::diagnostic::Diagnostic> {
    let mut loaded_project = crate::project::load_project(&project.0).expect("the project loads");
    let (schema, code) = crate::project::layered_prelude(loaded);
    loaded_project.prelude = crate::project::PreludeOverride {
        schema: Some(schema),
        code: Some(code),
    };
    crate::driver::check_project(loaded_project)
        .analysis
        .diagnostics
}

// 02 §08.02 "Layer needs": each layer with the layers it needs checks
// clean, and leaving out any of them breaks it.
#[test]
fn accepts_each_layer_with_the_layers_it_needs() {
    use crate::project::{loaded_layers, PRELUDE_LAYERS};
    let project = TempProject::with_source("layer-needs", "let main(): i32 { return 0; }");
    for layer in PRELUDE_LAYERS {
        let loaded = loaded_layers(&[layer]);
        let diagnostics = prelude_diagnostics(&project, loaded);
        assert!(diagnostics.is_empty(), "{layer}: {diagnostics:?}");
        for (index, other) in PRELUDE_LAYERS.iter().enumerate() {
            if !loaded[index] || *other == layer {
                continue;
            }
            let mut fewer = loaded;
            fewer[index] = false;
            assert!(
                !prelude_diagnostics(&project, fewer).is_empty(),
                "{layer} needs {other}, which the table lists but the text doesn't use"
            );
        }
    }
}

// 02 §08.02: a layer `stl` leaves out, and no loaded layer needs, is
// blank in the prelude's text, which keeps every position.
#[test]
fn accepts_a_prelude_without_the_layers_stl_leaves_out() {
    let project = TempProject::with_source("layers-left-out", "let main(): i32 { return 0; }");
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections"] }"#,
    );
    let loaded = crate::project::load_project(&project.0).expect("the project loads");
    let modules = crate::project::prelude_modules(&loaded);
    let full = [
        crate::project::prelude_text(crate::project::PRELUDE_PATH).unwrap(),
        crate::project::prelude_text(crate::project::PRELUDE_CODE_PATH).unwrap(),
    ];
    assert_eq!(modules.len(), 2);
    for (module, full) in modules.iter().zip(full) {
        let text = module.source.text();
        assert_eq!(text.len(), full.len(), "{}", module.source_path);
        assert!(!text.contains("Mutex"), "no `concurrent` text");
        assert!(!text.contains("IoError"), "no `io` text");
        let start = full.find("Vec").unwrap();
        assert_eq!(text.find("Vec"), Some(start), "`Vec` keeps its position");
        assert_eq!(text.lines().count(), full.lines().count());
    }
    assert!(diagnostics_of(&project).is_empty());
}

// 02 §08.02: a project without a manifest, or that lists every layer,
// loads the whole prelude.
#[test]
fn accepts_every_layer_without_a_manifest() {
    let project = TempProject::with_source("layers-all", "let main(): i32 { return 0; }");
    let loaded = crate::project::load_project(&project.0).expect("the project loads");
    let modules = crate::project::prelude_modules(&loaded);
    assert_eq!(
        modules[0].source.text(),
        crate::project::prelude_text(crate::project::PRELUDE_PATH).unwrap()
    );
    assert_eq!(
        modules[1].source.text(),
        crate::project::prelude_text(crate::project::PRELUDE_CODE_PATH).unwrap()
    );
}

// 02 §08.02: a name of a layer that isn't loaded is M0007 at the name,
// not an unknown name.
#[test]
fn rejects_a_name_of_a_layer_not_loaded_as_m0007_alone() {
    let source =
        "let main(): i32 {\n    let zero: i64 = 0;\n    let m = Mutex.new(zero);\n    return 0;\n}";
    let project = TempProject::with_source("layers-unloaded-name", source);
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["alloc", "collections"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let codes: Vec<&str> = diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(codes, ["M0007"], "{diagnostics:?}");
    let range = &diagnostics[0].primary;
    assert_eq!(
        &source[range.start_byte as usize..range.end_byte as usize],
        "Mutex"
    );
}

// 05 §14.01.08: an asset names a file under `assets/`.
#[test]
fn rejects_an_asset_file_that_does_not_exist() {
    let project = TempProject::with_source("assets", "let main() { }");
    let manifest =
        r#"{ "name": "demo", "version": "0.1.0", "assets": { "font": "fonts/inter.ttf" } }"#;
    project.write("struck.json", manifest);
    let loaded = crate::project::load_project(&project.0).expect("loads");
    let checked = crate::driver::check_project(loaded);
    let found: Vec<_> = checked
        .analysis
        .diagnostics
        .iter()
        .map(|diagnostic| {
            let range = &diagnostic.primary;
            (
                diagnostic.code.as_str(),
                &manifest[range.start_byte as usize..range.end_byte as usize],
            )
        })
        .collect();
    assert_eq!(found, vec![("M0008", "\"fonts/inter.ttf\"")], "{found:?}");
    project.write("assets/fonts/inter.ttf", "glyphs");
    assert!(codes_of(&project).is_empty(), "the file is there");
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "assets": { "fonts": "fonts" } }"#,
    );
    assert_eq!(codes_of(&project), vec!["M0008"], "a folder is no file");
}

// Every type and trait the prelude declares is reserved for it (R0017,
// 02 §08.02.02).
#[test]
fn accepts_every_prelude_declaration_as_a_reserved_name() {
    let source = crate::project::prelude_text(crate::project::PRELUDE_PATH).expect("the prelude");
    let missing: Vec<&str> = source
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("@dyn ").unwrap_or(line);
            ["type ", "trait ", "table "]
                .iter()
                .find_map(|keyword| line.strip_prefix(keyword))
        })
        .map(|rest| {
            let rest = rest.strip_prefix("schema ").unwrap_or(rest);
            let end = rest
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .filter(|name| {
            !crate::project::PRELUDE_NAMES.contains(name)
                && !crate::project::PRIVATE_TYPES.contains(name)
        })
        .collect();
    assert!(missing.is_empty(), "not in PRELUDE_NAMES: {missing:?}");
}

/// 02 §07.06.12: `Crc32` and `Hash64` are `core`, so a project with
/// `core` alone hashes; `Sha256` holds arrays and is `collections`.
#[test]
fn rejects_sha256_without_the_collections_layer() {
    let project = TempProject::with_source(
        "layers-hashing",
        "let sums(bytes: Slice<u8>): bool {
  let mut xx = Hash64.seeded(7);
  xx.update(bytes);
  return Crc32.of(bytes) == 0 && Hash64.of(bytes) != xx.finish();
}

let digest(): unit {
  let sha = Sha256.new();
}

let main(): i32 {
  return 0;
}",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["core"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let found: Vec<(&str, &str)> = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert!(
        found.len() == 1
            && found[0].0 == "M0007"
            && found[0].1.contains("`Sha256`")
            && found[0].1.contains("`collections`"),
        "only `Sha256` needs a layer {found:?}"
    );
}

/// 02 §07.03.06: `Deque`, `PriorityQueue` and `BitSet` are `collections`;
/// `Reverse` is `core`.
#[test]
fn rejects_the_queues_and_bit_set_without_the_collections_layer() {
    let project = TempProject::with_source(
        "layers-queues",
        "let make(): unit {
  let d: Deque<i32> = Deque.new();
  let q: PriorityQueue<i32> = PriorityQueue.new();
  let s = BitSet.new();
}

let main(): i32 {
  let r = Reverse { value: 1 };
  return r.value;
}",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["core"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let layered: Vec<&str> = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "M0007")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    for name in ["Deque", "PriorityQueue", "BitSet"] {
        assert!(
            layered
                .iter()
                .any(|message| message.contains(&format!("`{name}`"))
                    && message.contains("`collections`")),
            "{name}: {layered:?}"
        );
    }
    assert!(
        !layered.iter().any(|message| message.contains("`Reverse`")),
        "`Reverse` is `core` {layered:?}"
    );
}

/// 02 §08.02.01: a method declared in a later layer on a type of an
/// earlier one is M0007 when its layer is left out, called by its type or
/// on a value.
#[test]
fn rejects_a_method_of_a_layer_left_out_as_m0007() {
    let project = TempProject::with_source(
        "layers-methods",
        "let seeded(): u64 {
  let mut random = Random.fromEntropy();
  return random.next();
}

let main(): i32 {
  return 0;
}",
    );
    project.write(
        "struck.json",
        r#"{ "name": "demo", "version": "0.1.0", "stl": ["core", "alloc", "collections"] }"#,
    );
    let diagnostics = diagnostics_of(&project);
    let found: Vec<(&str, &str)> = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert!(
        found.len() == 1
            && found[0].0 == "M0007"
            && found[0].1.contains("`Random.fromEntropy`")
            && found[0].1.contains("`io`"),
        "{found:?}"
    );
}

mod sweep {
    /// Every Rust test of the project loader, the manifests and the
    /// targets has a Struck counterpart in `compiler/tests/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_project_loader_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |path: std::path::PathBuf| std::fs::read_to_string(&path).unwrap();
        let rust: Vec<String> = [
            "src/project/tests.rs",
            "src/project/manifest/tests.rs",
            "src/manifest/tests.rs",
            "src/project/packages/tests.rs",
            "src/project/packages/commands/tests.rs",
            "src/project/packages/hash.rs",
            "src/project/packages/version.rs",
        ]
        .iter()
        .map(|path| read(root.join(path)))
        .collect();
        let mut files = Vec::new();
        for folder in ["compiler/tests/project", "compiler/tests"] {
            for entry in std::fs::read_dir(root.join(folder)).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name.ends_with(".tests.sr")
                    && (folder.ends_with("project")
                        || name == "project.tests.sr"
                        || name == "manifest.tests.sr")
                {
                    files.push(path);
                }
            }
        }
        let packages = root.join("compiler/tests/project/packages");
        if packages.is_dir() {
            for entry in std::fs::read_dir(packages).unwrap() {
                files.push(entry.unwrap().path());
            }
        }
        let struck: Vec<String> = files.into_iter().map(read).collect();
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = crate::driver::stage_compare::missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::project_text;
    use crate::driver::stage_compare::{compare_projects, project_inputs, struck_compiler};

    /// The Struck project loader of `compiler/` (04 §11.01.01), built
    /// natively, gives the modules, manifest, packages and lock entries of
    /// this one on every conformance fixture, package and example and on
    /// `compiler/`.
    #[test]
    fn accepts_the_struck_project_loader_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "project", &roots, project_text);
        assert!(
            failures.is_empty(),
            "the Struck project loader differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
