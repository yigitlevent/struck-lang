//! Blessing the conformance manifest: rewriting a
//! fixture's pinned `diagnostics`, `safety_fact_pairs`, `extern_items`,
//! `effects` and `run` from the real output, so nobody derives them by hand.
//!
//! [`bless`] is a pure function on text: it takes the manifest as written
//! and the freshly derived pins, and returns the manifest to write, in a
//! stable form (2-space indent, trailing newline, fixtures in their
//! existing order). Everything it is not asked to rewrite — `id`,
//! `concern`, `mode`, `source`, `layout_checks` — is carried over
//! unchanged. It applies the same shape rules as `assert_diagnostic_shape`
//! in tests/all/conformance.rs, so blessing can never turn a valid fixture
//! into one with diagnostics, or leave an invalid fixture without any.
//!
//! Callers: the conformance suite (`cargo test --test all conformance::`) with
//! `STRUCK_BLESS=1` rewrites the checker pins; the interpreter's
//! `accepts_conformance_fixtures_that_pin_a_run` lib test fills in the
//! `run` pins of fixtures that have a `run` key.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::lexer::{Keyword, Symbol, Token, TokenKind};
use crate::source::SourceFile;

/// The concern folders whose fixtures must pin the declared effects of
/// every top-level function and impl method of their `src/main.sr`.
pub const EFFECT_PIN_CONCERNS: [&str; 7] = [
    "closure", "generic", "trait", "pattern", "effects", "try", "parallel",
];

/// The effects pins a fixture's `src/main.sr` needs, as manifest keys
/// `<module>.<name>`: every `let <name>(` or `let <name><` (a generic
/// parameter list) that declares a top-level function, and every one
/// directly inside an `impl` block, an impl method, whose name carries its
/// owner as `symbol.inspect` names it (`main.Bin.drop`). The source goes
/// through the lexer, so comments and strings declare nothing, and brace
/// depth tells a declaration from a function nested in a body, which is
/// not pinned. `let` bindings and `let mut` are not declarations.
pub fn declared_effects_pins(module: &str, source: &str) -> Vec<String> {
    let Ok(file) = SourceFile::new("src/main.sr", source) else {
        return Vec::new();
    };
    let tokens = crate::lexer::lex(&file).tokens;
    let mut pins: Vec<String> = Vec::new();
    let mut depth = 0usize;
    // The owner of an `impl` head not yet opened, then of the open block
    // with the depth of its body.
    let mut pending_owner: Option<String> = None;
    let mut impl_body: Option<(usize, String)> = None;
    // A `when` section of the open block (01 §05.04.06): its methods are
    // the block's too.
    let mut pending_section = false;
    let mut section_body: Option<usize> = None;
    for (at, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::Symbol(Symbol::LeftBrace) => {
                depth += 1;
                if let Some(owner) = pending_owner.take() {
                    impl_body = Some((depth, owner));
                } else if std::mem::take(&mut pending_section) {
                    section_body = Some(depth);
                }
            }
            TokenKind::Symbol(Symbol::RightBrace) => {
                if impl_body.as_ref().is_some_and(|(body, _)| *body == depth) {
                    impl_body = None;
                }
                if section_body == Some(depth) {
                    section_body = None;
                }
                depth = depth.saturating_sub(1);
            }
            TokenKind::Keyword(Keyword::When)
                if impl_body.as_ref().is_some_and(|(body, _)| *body == depth) =>
            {
                pending_section = true;
            }
            TokenKind::Symbol(Symbol::Semicolon) => pending_section = false,
            TokenKind::Keyword(Keyword::Impl) if depth == 0 => {
                pending_owner = impl_owner(&tokens[at + 1..], source);
            }
            TokenKind::Keyword(Keyword::Let) => {
                let (Some(name), Some(next)) = (tokens.get(at + 1), tokens.get(at + 2)) else {
                    continue;
                };
                if name.kind != TokenKind::Identifier
                    || !matches!(
                        next.kind,
                        TokenKind::Symbol(Symbol::LeftParen | Symbol::Less)
                    )
                {
                    continue;
                }
                let name = token_text(source, name);
                let pin = match &impl_body {
                    None if depth == 0 => format!("{module}.{name}"),
                    Some((body, owner)) if *body == depth || section_body == Some(depth) => {
                        format!("{module}.{owner}.{name}")
                    }
                    _ => continue,
                };
                if !pins.contains(&pin) {
                    pins.push(pin);
                }
            }
            _ => {}
        }
    }
    pins
}

fn token_text<'a>(source: &'a str, token: &Token) -> &'a str {
    &source[token.span.start as usize..token.span.end as usize]
}

/// The target type of an `impl` head (the tokens after `impl`), without
/// its generic arguments: `Bin` in `impl Bin`, `Pair` in `impl<T> Pair<T>`,
/// and the `for` target of a trait implementation, `Circle` in
/// `impl Shape for Circle`. The head ends at its `=`, `{` or `where`.
fn impl_owner(head: &[Token], source: &str) -> Option<String> {
    let mut angle = 0usize;
    let mut first = None;
    let mut after_for = false;
    for token in head {
        match token.kind {
            TokenKind::Symbol(Symbol::Less) => angle += 1,
            TokenKind::Symbol(Symbol::Greater) => angle = angle.saturating_sub(1),
            _ if angle > 0 => {}
            TokenKind::Symbol(Symbol::Assign | Symbol::LeftBrace)
            | TokenKind::Keyword(Keyword::Where) => break,
            TokenKind::Keyword(Keyword::For) => after_for = true,
            TokenKind::Identifier if after_for => {
                return Some(token_text(source, token).to_owned())
            }
            TokenKind::Identifier if first.is_none() => {
                first = Some(token_text(source, token).to_owned());
            }
            _ => {}
        }
    }
    first
}

/// The effects pins a fixture's source needs but its manifest does not
/// pin. If the fixture misses one, the names are in it — in scan order.
pub fn missing_effects_pins(effects: Option<&Value>, module: &str, source: &str) -> Vec<String> {
    let pinned: std::collections::BTreeSet<&str> = effects
        .and_then(Value::as_object)
        .map(|pins| pins.keys().map(String::as_str).collect())
        .unwrap_or_default();
    declared_effects_pins(module, source)
        .into_iter()
        .filter(|pin| !pinned.contains(pin.as_str()))
        .collect()
}

/// A manifest effects key `<module>.<name>` as the target of a
/// `symbol.inspect` request. A method's name carries a `.` after its
/// owner, so its kind is `method`; anything else is a `function`.
pub fn effects_pin_target(key: &str) -> Option<(String, String, &'static str)> {
    let (module, name) = key.split_once('.')?;
    let kind = if name.contains('.') {
        "method"
    } else {
        "function"
    };
    Some((module.to_owned(), name.to_owned(), kind))
}

/// One fixture's freshly derived pins. Only `Some` fields are written into
/// the fixture; `None` fields keep the pinned value already in the
/// manifest. Each value must already be in its pinned manifest form:
/// diagnostics as the `code`, `rule`, `message`, `range`, `related`,
/// `related_messages` objects; `extern_items` as the `name`, `kind`,
/// `direction`, `symbol`, `mutable` objects; `safety_fact_pairs` as the
/// `operation:state` strings; `run` as the `returns`/`aborts` and
/// `destroyed` object.
#[derive(Default)]
pub struct FixtureActual {
    pub diagnostics: Option<Value>,
    pub safety_fact_pairs: Option<Value>,
    pub extern_items: Option<Value>,
    pub run: Option<Value>,
    /// The fixture's `effects` map, as manifest keys `<module>.<name>`
    /// pointing at the exact `symbol.inspect` effects object.
    pub effects: Option<Value>,
}

/// Whether the fixture `id` is one this run checks: every fixture, or with
/// `STRUCK_CONFORMANCE_ONLY` set, those whose id starts with one of its
/// comma-separated prefixes (`pipelines-valid-try,views-`).
pub fn selected(id: &str) -> bool {
    match std::env::var("STRUCK_CONFORMANCE_ONLY") {
        Ok(only) if !only.trim().is_empty() => only
            .split(',')
            .map(str::trim)
            .any(|prefix| !prefix.is_empty() && id.starts_with(prefix)),
        _ => true,
    }
}

/// Rewrites the manifest's pins from `actual` and returns the text to
/// write. Panics when the result would violate the suite's shape rules, or
/// when an actual entry names a fixture the manifest does not list.
pub fn bless(manifest_text: &str, actual: &BTreeMap<String, FixtureActual>) -> String {
    let mut manifest: Value = serde_json::from_str(manifest_text)
        .unwrap_or_else(|error| panic!("invalid manifest: {error}"));
    let projects = manifest["projects"]
        .as_array_mut()
        .expect("the manifest must list projects")
        .iter_mut();
    let mut seen = 0usize;
    for project in projects {
        let id = project["id"].as_str().unwrap_or_default().to_owned();
        if let Some(entry) = actual.get(&id) {
            seen += 1;
            for (field, value) in [
                ("diagnostics", &entry.diagnostics),
                ("safety_fact_pairs", &entry.safety_fact_pairs),
                ("extern_items", &entry.extern_items),
                ("run", &entry.run),
                ("effects", &entry.effects),
            ] {
                if let Some(value) = value {
                    project[field] = value.clone();
                }
            }
        }
        assert_shape(&id, project);
    }
    assert_eq!(
        seen,
        actual.len(),
        "every actual entry must name a fixture in the manifest"
    );
    let mut blessed = serde_json::to_string_pretty(&manifest).expect("the manifest serializes");
    blessed.push('\n');
    blessed
}

/// Which fixtures a blessing changed, by id, in manifest order: a fixture
/// changed when any of its pins did. An up-to-date manifest yields none.
pub fn changed_fixtures(old_text: &str, new_text: &str) -> Vec<String> {
    let old = parse_projects(old_text);
    let new = parse_projects(new_text);
    old.iter()
        .zip(new.iter())
        .filter(|(before, after)| before != after)
        .map(|(before, _)| before["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn parse_projects(text: &str) -> Vec<Value> {
    let manifest: Value = serde_json::from_str(text).expect("the manifest text must stay parsable");
    manifest["projects"]
        .as_array()
        .expect("the manifest must list projects")
        .clone()
}

/// The same shape rules as `assert_diagnostic_shape` in the conformance
/// suite, applied to a manifest fixture as raw JSON.
fn assert_shape(id: &str, project: &Value) {
    let mode = project["mode"].as_str().unwrap_or_default();
    let pin_count = || {
        project["diagnostics"]
            .as_array()
            .map(|pins| pins.len())
            .unwrap_or(0)
    };
    let has_layout_error = || {
        project["layout_checks"]
            .as_array()
            .map(|checks| {
                checks
                    .iter()
                    .any(|check| check.get("error").is_some_and(Value::is_object))
            })
            .unwrap_or(false)
    };
    assert!(
        project.get("run").is_none() || mode == "valid",
        "blessing fixture `{id}`: only a valid fixture can pin a run"
    );
    if mode == "valid" {
        assert!(
            pin_count() == 0,
            "blessing fixture `{id}`: a valid fixture cannot gain diagnostics"
        );
        assert!(
            !has_layout_error(),
            "blessing fixture `{id}`: a valid fixture cannot pin layout errors"
        );
    } else {
        assert!(
            pin_count() > 0 || has_layout_error(),
            "blessing fixture `{id}`: an invalid fixture cannot lose its last violation"
        );
        assert!(
            project["layout_checks"]
                .as_array()
                .map(|checks| {
                    checks
                        .iter()
                        .all(|check| check.get("error").is_some_and(Value::is_object))
                })
                .unwrap_or(true),
            "blessing fixture `{id}`: every pinned layout check must expect an error"
        );
    }
    assert!(
        project["layout_checks"]
            .as_array()
            .map(|checks| {
                checks.iter().all(|check| {
                    check.get("error").is_some_and(Value::is_object) == (mode == "invalid")
                })
            })
            .unwrap_or(true),
        "blessing fixture `{id}`: layout error expectations must agree with the mode"
    );
}

#[cfg(test)]
mod tests;
