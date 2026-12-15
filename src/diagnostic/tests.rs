#[cfg(test)]
use super::*;
use crate::source::{SourceFile, SourceMap};

#[test]
fn accepts_human_and_machine_diagnostics_rendered_deterministically() {
    let source = SourceFile::new("main.sr", "aé\n").unwrap();
    let sources = SourceMap::from_sources([source]).unwrap();
    let diagnostic = Diagnostic::error(
        "T0002",
        "expected `i32`, found `bool`",
        SourceRange {
            path: "main.sr".to_owned(),
            start_byte: 1,
            end_byte: 3,
        },
    );
    assert_eq!(
        render_human(&diagnostic, &sources).unwrap(),
        "main.sr:1:2: error[T0002]: expected `i32`, found `bool`"
    );
    assert_eq!(
        render_machine(&diagnostic).unwrap(),
        r#"{"code":"T0002","severity":"error","message":"expected `i32`, found `bool`","rule":"type.mismatch","primary":{"path":"main.sr","start_byte":1,"end_byte":3},"related":[],"repairs":[]}"#
    );
}

#[test]
fn accepts_a_catalog_of_unique_codes_and_rejects_unknown_codes() {
    let catalog = diagnostic_code_catalog();
    let codes = catalog
        .iter()
        .map(|entry| entry.code)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(catalog.len(), codes.len());
    assert!(catalog.windows(2).all(|pair| pair[0].code < pair[1].code));
    assert!(explain_diagnostic_code("T0002").is_some());
    assert!(explain_diagnostic_code("sai.unsupported_version").is_some());
    assert!(explain_diagnostic_code("project.not_found").is_some());
    assert!(explain_diagnostic_code("unknown.code").is_none());
}

// R0023's text names every type only the standard library may name
// (04 §11.02.16).
#[test]
fn accepts_r0023_text_naming_every_private_type() {
    let entry = explain_diagnostic_code("R0023").expect("R0023 is in the catalog");
    let text = format!("{} {}", entry.summary, entry.cause);
    for name in crate::project::PRIVATE_TYPES {
        assert!(text.contains(&format!("`{name}`")), "{name} in {text:?}");
    }
}

#[test]
fn rejects_missing_sources_and_invalid_ranges_in_the_human_renderer() {
    let diagnostic = Diagnostic::error(
        "T0002",
        "mismatch",
        SourceRange {
            path: "missing.sr".to_owned(),
            start_byte: 0,
            end_byte: 1,
        },
    );
    assert_eq!(
        render_human(&diagnostic, &SourceMap::default()),
        Err(DiagnosticRenderError::MissingSource(
            "missing.sr".to_owned()
        ))
    );

    let sources = SourceMap::from_sources([SourceFile::new("main.sr", "é").unwrap()]).unwrap();
    let diagnostic = Diagnostic::error(
        "T0002",
        "mismatch",
        SourceRange {
            path: "main.sr".to_owned(),
            start_byte: 0,
            end_byte: 3,
        },
    );
    assert_eq!(
        render_human(&diagnostic, &sources),
        Err(DiagnosticRenderError::InvalidRange(diagnostic.primary))
    );
}

/// Every code the compiler emits must be explainable through `code.explain`.
/// Walks the compiler sources (tests excluded) for diagnostic-code literals
/// and checks each one against the catalog.
#[test]
fn accepts_every_emitted_code_as_in_the_catalog() {
    let missing = uncatalogued_codes(&catalogued_codes());
    assert!(
        missing.is_empty(),
        "codes emitted but not catalogued: {missing:?}"
    );
}

#[test]
fn rejects_a_catalog_without_an_emitted_code() {
    let mut catalogued = catalogued_codes();
    assert!(catalogued.remove("T0030"));
    assert_eq!(uncatalogued_codes(&catalogued), ["T0030"]);
}

fn catalogued_codes() -> std::collections::BTreeSet<String> {
    crate::diagnostic::catalog::diagnostic_code_catalog()
        .into_iter()
        .map(|entry| entry.code.to_owned())
        .collect()
}

fn uncatalogued_codes(catalogued: &std::collections::BTreeSet<String>) -> Vec<String> {
    let mut emitted = std::collections::BTreeSet::new();
    let mut directories = vec![std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src"
    ))];
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" {
                    directories.push(path);
                }
            } else if name.ends_with(".rs") && !name.starts_with("test") && name != "catalog.rs" {
                let text = std::fs::read_to_string(&path).unwrap();
                emitted.extend(code_literals(&text));
            }
        }
    }
    emitted
        .into_iter()
        .filter(|code| !catalogued.contains(code))
        .collect()
}

/// Finds string literals shaped like a diagnostic code: `"X0000"` with X in
/// the prefix table.
fn code_literals(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut codes = Vec::new();
    for start in 0..bytes.len().saturating_sub(6) {
        let candidate = &bytes[start..start + 7];
        if candidate[0] == b'"'
            && candidate[6] == b'"'
            && b"LPRTOUAFBMW".contains(&candidate[1])
            && candidate[2..6].iter().all(u8::is_ascii_digit)
        {
            codes.push(String::from_utf8_lossy(&candidate[1..6]).into_owned());
        }
    }
    codes
}

#[test]
fn accepts_one_order_by_path_start_code_rule_and_message() {
    let at = |path: &str, start: u32, code: &str, rule: &str, message: &str| {
        let mut diagnostic = Diagnostic::error(
            code,
            message,
            SourceRange {
                path: path.to_owned(),
                start_byte: start,
                end_byte: start + 1,
            },
        );
        rule.clone_into(&mut diagnostic.rule);
        diagnostic
    };
    let sorted = vec![
        at("a.sr", 1, "T0002", "type.mismatch", "b"),
        at("a.sr", 4, "O0001", "ownership.move", "z"),
        at("a.sr", 4, "T0001", "type.a", "z"),
        at("a.sr", 4, "T0001", "type.b", "a"),
        at("a.sr", 4, "T0001", "type.b", "b"),
        at("b.sr", 0, "A0001", "abi.type_mapping", "a"),
    ];
    let mut shuffled = sorted.clone();
    shuffled.reverse();
    shuffled.swap(1, 4);
    sort_diagnostics(&mut shuffled);
    assert_eq!(shuffled, sorted);
}

/// The catalog of the compiler written in Struck,
/// `compiler/src/diagnostic/catalog.sr`, holds this one's entries in the
/// same order, so both give every code the same text.
#[test]
fn accepts_the_struck_catalog_equal_to_this_one() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/compiler/src/diagnostic/catalog.sr"
    );
    let text = std::fs::read_to_string(path).expect("the Struck catalog");
    let literals = struck_literals(&text);
    let ours: Vec<[&str; 4]> = catalog::CODE_CATALOG
        .iter()
        .map(|entry| [entry.code, entry.summary, entry.rule, entry.cause])
        .collect();
    let theirs: Vec<Vec<String>> = literals.chunks(4).map(<[String]>::to_vec).collect();
    assert_eq!(theirs.len(), ours.len(), "one entry per code");
    for (mine, struck) in ours.iter().zip(&theirs) {
        assert_eq!(&mine[..], &struck[..], "the entry of {}", mine[0]);
    }
}

/// The text of each string literal in the `described(…)` calls of `source`,
/// with its escapes decoded, whatever the layout.
fn struck_literals(source: &str) -> Vec<String> {
    let mut literals = Vec::new();
    for call in source.split("described(").skip(1) {
        let mut chars = call.chars();
        for _ in 0..4 {
            if !chars.by_ref().any(|c| c == '"') {
                // The function's own declaration holds no literal.
                break;
            }
            let mut text = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(other) => text.push(other),
                        None => {}
                    },
                    _ => text.push(c),
                }
            }
            literals.push(text);
        }
    }
    literals
}
