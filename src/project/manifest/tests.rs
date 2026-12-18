use super::*;

const FULL: &str = r#"{
  "name": "demo",
  "version": "1.2.3-beta.1+build.5",
  "kind": "library",
  "target": "x86_64-unknown-linux-gnu",
  "author": { "name": "A. Person", "email": "a@example.com" },
  "git_repo": "https://example.com/demo.git",
  "stl": ["alloc", "collections"],
  "struck": "0.5",
  "dependencies": {
    "geometry": { "url": "https://github.com/someone/geometry", "version": "1.0.0" },
    "shapes": { "url": "https://github.com/someone/kit", "folder": "/shapes/", "commit": "0123456789abcdef0123456789abcdef01234567" },
    "local": { "path": "../local" }
  },
  "dev_dependencies": {},
  "scripts": { "test": "struck check", "greet": "echo \"hi\\n\" é" }
}"#;

/// The codes and ranges (as text) of a manifest's diagnostics.
fn errors(text: &str) -> Vec<(String, String)> {
    let diagnostics = parse_manifest(text).expect_err("the manifest is rejected");
    diagnostics
        .iter()
        .map(|diagnostic| {
            assert!(
                diagnostic.primary.path == MANIFEST_FILE && !diagnostic.rule.is_empty(),
                "a manifest diagnostic {diagnostic:?}"
            );
            let range = &diagnostic.primary;
            let shown = text
                .get(range.start_byte as usize..range.end_byte as usize)
                .unwrap_or("<outside>");
            (diagnostic.code.clone(), shown.to_owned())
        })
        .collect()
}

#[test]
fn accepts_a_full_manifest() {
    let manifest = parse_manifest(FULL).expect("a valid manifest");
    assert_eq!(manifest.name, "demo", "{manifest:?}");
    assert_eq!(manifest.version, "1.2.3-beta.1+build.5", "{manifest:?}");
    assert_eq!(manifest.kind, ProjectKind::Library, "{manifest:?}");
    assert_eq!(manifest.target, "x86_64-unknown-linux-gnu", "{manifest:?}");
    assert_eq!(
        manifest.author,
        Some(Author {
            name: Some("A. Person".to_owned()),
            email: Some("a@example.com".to_owned())
        }),
        "{manifest:?}"
    );
    assert_eq!(
        manifest.stl,
        vec![StlLayer::Alloc, StlLayer::Collections],
        "{manifest:?}"
    );
    let dependencies: Vec<(&str, &Source)> = manifest
        .dependencies
        .iter()
        .map(|dependency| (dependency.name.as_str(), &dependency.source))
        .collect();
    assert_eq!(
        dependencies,
        vec![
            (
                "geometry",
                &Source::Git {
                    url: "https://github.com/someone/geometry".to_owned(),
                    folder: None,
                    pin: Pin::Version("1.0.0".to_owned()),
                }
            ),
            (
                "shapes",
                &Source::Git {
                    url: "https://github.com/someone/kit".to_owned(),
                    folder: Some("shapes".to_owned()),
                    pin: Pin::Commit("0123456789abcdef0123456789abcdef01234567".to_owned()),
                }
            ),
            ("local", &Source::Path("../local".to_owned())),
        ],
        "in order, the folder trimmed of slashes {manifest:?}"
    );
    assert_eq!(
        manifest.struck.as_ref().map(|(line, _)| line.as_str()),
        Some("0.5"),
        "{manifest:?}"
    );
    assert_eq!(
        manifest.scripts,
        vec![
            ("test".to_owned(), "struck check".to_owned()),
            ("greet".to_owned(), "echo \"hi\\n\" é".to_owned())
        ],
        "scripts keep their order and escapes {manifest:?}"
    );
}

#[test]
fn accepts_a_minimal_manifest_with_defaults() {
    let manifest = parse_manifest(r#"{ "name": "demo", "version": "0.1.0" }"#).expect("valid");
    assert_eq!(
        manifest.kind,
        ProjectKind::Binary,
        "binary by default {manifest:?}"
    );
    assert_eq!(
        manifest.target,
        crate::layout::default_target().triple,
        "{manifest:?}"
    );
    assert_eq!(
        manifest.stl,
        StlLayer::ALL.to_vec(),
        "every layer by default {manifest:?}"
    );
    assert!(
        manifest.author.is_none() && manifest.git_repo.is_none() && manifest.scripts.is_empty(),
        "{manifest:?}"
    );
    let default =
        parse_manifest(r#"{ "name": "d", "version": "0.1.0", "stl": "default" }"#).expect("valid");
    assert_eq!(
        default.stl,
        StlLayer::ALL.to_vec(),
        "\"default\" is every layer {default:?}"
    );
}

#[test]
fn rejects_invalid_json() {
    for text in [
        "",
        "{",
        r#"{ "name": "demo", }"#,
        r#"{ "name": 01 }"#,
        "{} extra",
        r#"{ "a": "\q" }"#,
    ] {
        let found = errors(text);
        assert!(
            found.len() == 1 && found[0].0 == "M0001",
            "one M0001 for {text:?}: {found:?}"
        );
    }
}

#[test]
fn rejects_a_key_given_twice() {
    let found = errors(r#"{ "name": "a", "version": "0.1.0", "name": "b" }"#);
    assert_eq!(
        found,
        vec![("M0001".to_owned(), "\"name\"".to_owned())],
        "{found:?}"
    );
}

#[test]
fn rejects_an_unknown_field() {
    let found = errors(r#"{ "name": "a", "version": "0.1.0", "edition": "2024" }"#);
    assert_eq!(
        found,
        vec![("M0002".to_owned(), "\"edition\"".to_owned())],
        "{found:?}"
    );
    let found = errors(r#"{ "name": "a", "version": "0.1.0", "author": { "phone": "1" } }"#);
    assert_eq!(
        found,
        vec![("M0002".to_owned(), "\"phone\"".to_owned())],
        "in author {found:?}"
    );
}

#[test]
fn rejects_missing_required_fields() {
    let found = errors("{}");
    assert_eq!(
        found,
        vec![
            ("M0003".to_owned(), "{".to_owned()),
            ("M0003".to_owned(), "{".to_owned())
        ],
        "name and version {found:?}"
    );
}

// 05 §14.01.08: a release names its line, `0.6` for `0.6.0` and `1` for
// `1.2.3`.
#[test]
fn accepts_a_release_as_the_struck_line() {
    for (text, line) in [("0.6.0", "0.6"), ("1.2.3", "1"), ("0.6", "0.6")] {
        let manifest = parse_manifest(&format!(
            r#"{{ "name": "a", "version": "0.1.0", "struck": "{text}" }}"#
        ))
        .expect("valid");
        assert_eq!(
            manifest.struck.as_ref().map(|(found, _)| found.as_str()),
            Some(line),
            "{text}: {manifest:?}"
        );
    }
}

#[test]
fn rejects_bad_values() {
    let cases = [
        (
            r#"{ "name": "a", "version": "0.1.0", "kind": "plugin" }"#,
            "\"plugin\"",
        ),
        (r#"{ "name": "", "version": "0.1.0" }"#, "\"\""),
        (r#"{ "name": "9lives", "version": "0.1.0" }"#, "\"9lives\""),
        (r#"{ "name": "a", "version": "1.0" }"#, "\"1.0\""),
        (r#"{ "name": "a", "version": "01.0.0" }"#, "\"01.0.0\""),
        (r#"{ "name": 3, "version": "0.1.0" }"#, "3"),
        (
            r#"{ "name": "a", "version": "0.1.0", "scripts": { "t": 1 } }"#,
            "1",
        ),
        (
            r#"{ "name": "a", "version": "0.1.0", "struck": "0.5.1-beta.1" }"#,
            "\"0.5.1-beta.1\"",
        ),
        ("[]", "[]"),
    ];
    for (text, at) in cases {
        let found = errors(text);
        assert_eq!(
            found,
            vec![("M0004".to_owned(), at.to_owned())],
            "{text}: {found:?}"
        );
    }
}

// 05 §14.01.08: a requirement is an object with `url` and a version or a
// commit, or `path` alone.
#[test]
fn rejects_each_malformed_requirement() {
    const URL: &str = r#""url": "https://github.com/a/b""#;
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    let cases = [
        (r#""1.0""#.to_owned(), r#""1.0""#.to_owned()),
        ("{}".to_owned(), "{}".to_owned()),
        (format!("{{ {URL} }}"), format!("{{ {URL} }}")),
        (
            r#"{ "version": "1.0.0" }"#.to_owned(),
            r#"{ "version": "1.0.0" }"#.to_owned(),
        ),
        (
            format!(r#"{{ {URL}, "version": "1.0.0", "commit": "{COMMIT}" }}"#),
            format!(r#"{{ {URL}, "version": "1.0.0", "commit": "{COMMIT}" }}"#),
        ),
        (
            format!(r#"{{ {URL}, "version": "1.0" }}"#),
            r#""1.0""#.to_owned(),
        ),
        (
            format!(r#"{{ {URL}, "commit": "abc123" }}"#),
            r#""abc123""#.to_owned(),
        ),
        (
            r#"{ "url": "ftp://x/y", "version": "1.0.0" }"#.to_owned(),
            r#""ftp://x/y""#.to_owned(),
        ),
        (
            format!(r#"{{ {URL}, "version": "1.0.0", "folder": "../x" }}"#),
            r#""../x""#.to_owned(),
        ),
        (
            format!(r#"{{ {URL}, "version": "1.0.0", "branch": "main" }}"#),
            r#""branch""#.to_owned(),
        ),
        (
            r#"{ "path": "../x", "version": "1.0.0" }"#.to_owned(),
            r#"{ "path": "../x", "version": "1.0.0" }"#.to_owned(),
        ),
        (r#"{ "path": "" }"#.to_owned(), r#""""#.to_owned()),
        (r#"{ "path": 3 }"#.to_owned(), "3".to_owned()),
    ];
    for (requirement, at) in cases {
        let text = format!(
            r#"{{ "name": "a", "version": "0.1.0", "dependencies": {{ "g": {requirement} }} }}"#
        );
        let found = errors(&text);
        assert_eq!(found, vec![("M0010".to_owned(), at)], "{text}: {found:?}");
    }
}

#[test]
fn accepts_each_repository_url_form() {
    for url in [
        "https://github.com/a/b",
        "ssh://git@example.com/a/b.git",
        "git@github.com:a/b.git",
        "file:///tmp/repo",
    ] {
        let text = format!(
            r#"{{ "name": "a", "version": "0.1.0", "dependencies": {{ "g": {{ "url": "{url}", "version": "0.1.0" }} }} }}"#
        );
        assert!(parse_manifest(&text).is_ok(), "{url}");
    }
}

#[test]
fn rejects_wasm_and_unknown_stl_layers() {
    let found = errors(r#"{ "name": "a", "version": "0.1.0", "stl": ["io", "wasm", "gpu"] }"#);
    assert_eq!(
        found,
        vec![
            ("M0005".to_owned(), "\"wasm\"".to_owned()),
            ("M0005".to_owned(), "\"gpu\"".to_owned())
        ],
        "{found:?}"
    );
    let found = parse_manifest(r#"{ "name": "a", "version": "0.1.0", "stl": ["core"] }"#)
        .expect("core is always on, and may be listed");
    assert!(found.stl.is_empty(), "{found:?}");
}

#[test]
fn rejects_a_target_not_in_the_target_table() {
    let text = r#"{ "name": "a", "version": "0.1.0", "target": "riscv64-unknown-none" }"#;
    let found = errors(text);
    assert_eq!(
        found,
        vec![("A0002".to_owned(), "\"riscv64-unknown-none\"".to_owned())],
        "{found:?}"
    );
    let message = &parse_manifest(text).expect_err("rejected")[0].message;
    assert!(
        message.ends_with(
            "the supported targets are x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu"
        ),
        "it lists the supported targets {message}"
    );
}

#[test]
fn rejects_deep_nesting_without_overflowing() {
    let text = format!(
        r#"{{ "name": "a", "version": "0.1.0", "x": {}{} }}"#,
        "[".repeat(100_000),
        "]".repeat(100_000)
    );
    let found = errors(&text);
    assert!(found.len() == 1 && found[0].0 == "M0001", "{found:?}");
}

#[test]
fn accepts_every_manifest_code_in_the_catalog() {
    for code in [
        "M0001", "M0002", "M0003", "M0004", "M0005", "M0009", "M0010", "M0011", "M0012", "M0013",
        "M0014", "M0015", "M0016", "M0017", "M0018", "M0019", "M0020", "M0021",
    ] {
        assert!(
            crate::diagnostic::explain_diagnostic_code(code).is_some(),
            "{code} is catalogued"
        );
    }
}

/// The editor's schema of `struck.json` (05 §14.01.08).
const SCHEMA: &str = include_str!("../../../editors/vscode/schemas/struck.schema.json");

#[test]
fn accepts_the_manifest_schema_fields_matching_the_parser() {
    let schema: serde_json::Value = serde_json::from_str(SCHEMA).expect("the schema is JSON");
    let keys = |object: &serde_json::Value| {
        let mut keys = object
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        keys.sort();
        keys
    };
    let strings = |list: &serde_json::Value| {
        let mut strings = list
            .as_array()
            .expect("a list")
            .iter()
            .map(|item| item.as_str().expect("a string").to_owned())
            .collect::<Vec<_>>();
        strings.sort();
        strings
    };
    let sorted = |names: &[&str]| {
        let mut names = names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    let properties = &schema["properties"];
    assert!(
        keys(properties) == sorted(&FIELDS),
        "the fields {properties}"
    );
    assert!(
        schema["additionalProperties"] == false,
        "another field is M0002 {schema}"
    );
    assert!(
        strings(&schema["required"]) == sorted(&["name", "version"]),
        "M0003 {schema}"
    );
    let author = &properties["author"];
    assert!(
        keys(&author["properties"]) == sorted(&AUTHOR_FIELDS)
            && author["additionalProperties"] == false,
        "`author`'s fields {author}"
    );
    assert!(
        strings(&properties["kind"]["enum"]) == sorted(&["binary", "library"]),
        "the kinds {properties}"
    );
    // The schema's targets are the Struck compiler's table, which has the
    // macOS entry this one lacks (04 §11.01.01): each of this table's
    // triples is there.
    let listed = strings(&properties["target"]["enum"]);
    assert!(
        crate::target::supported_triples()
            .iter()
            .all(|triple| listed.iter().any(|name| name == triple)),
        "the target table {properties}"
    );
    // `stl` is `"default"` or a list of layers; `core` may be listed.
    let stl = properties["stl"]["oneOf"].as_array().expect("two forms");
    let mut layers = StlLayer::ALL.map(StlLayer::name).to_vec();
    layers.push("core");
    assert!(
        stl.iter().any(|form| form["const"] == "default")
            && stl
                .iter()
                .filter(|form| form["items"]["enum"].is_array())
                .any(|form| strings(&form["items"]["enum"]) == sorted(&layers)),
        "the layers {stl:?}"
    );
}

// 05 §14.01.08: `assets` maps a name to a path under `assets/`.
#[test]
fn accepts_a_manifest_with_assets() {
    let manifest = parse_manifest(
        r#"{ "name": "d", "version": "0.1.0", "assets": { "font": "fonts/inter.ttf", "page": "index.html" } }"#,
    )
    .expect("valid");
    let assets: Vec<(&str, &str)> = manifest
        .assets
        .iter()
        .map(|asset| (asset.name.as_str(), asset.path.as_str()))
        .collect();
    assert_eq!(
        assets,
        vec![("font", "fonts/inter.ttf"), ("page", "index.html")],
        "in the manifest's order {manifest:?}"
    );
    let none = parse_manifest(r#"{ "name": "d", "version": "0.1.0" }"#).expect("valid");
    assert!(none.assets.is_empty(), "none by default {none:?}");
}

#[test]
fn rejects_an_asset_path_outside_the_assets_folder() {
    for path in [
        "../secret.txt",
        "fonts/../../secret.txt",
        "/etc/passwd",
        "..\\\\secret.txt",
    ] {
        let text =
            format!(r#"{{ "name": "d", "version": "0.1.0", "assets": {{ "a": "{path}" }} }}"#);
        let found = errors(&text);
        assert_eq!(
            found,
            vec![("M0008".to_owned(), format!("\"{path}\""))],
            "{path}: {found:?}"
        );
    }
}
