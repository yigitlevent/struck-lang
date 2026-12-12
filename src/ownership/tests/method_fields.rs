//! The fields of `this` a method's call lends (02 §06.01.08).

use super::*;
use crate::ownership::FieldUse;

const FLEET: &str = "type Ship = { fuel: i32; } \
     type Fleet = { ships: Vec<Ship>; burned: i32; name: i32; }";

/// The lists of `Fleet.method`, from a project whose `impl Fleet`
/// declares `signatures` and defines `bodies`.
fn uses_of(signatures: &str, bodies: &str, method: &str) -> FieldUse {
    let project = temp_project(
        &format!("{FLEET} impl Fleet = {{ {signatures} }}"),
        &format!("impl Fleet = {{ {bodies} }}"),
    );
    let analysis = project.output();
    analysis
        .method_fields
        .iter()
        .find(|(key, _)| key.name == SymbolKey::member_name("Fleet", method))
        .map(|(_, uses)| uses.clone())
        .unwrap_or_else(|| panic!("no lists for {method}: {:?}", analysis.method_fields.keys()))
}

fn names(uses: &FieldUse) -> (Vec<&str>, Vec<&str>) {
    (
        uses.reads.keys().map(String::as_str).collect(),
        uses.writes.keys().map(String::as_str).collect(),
    )
}

#[test]
fn accepts_listing_the_fields_a_body_reads_and_writes() {
    let uses = uses_of(
        "let note(mut this, fuel: i32): unit;",
        "let note(mut this, fuel: i32): unit { this.burned = this.name + fuel; }",
        "note",
    );
    assert!(uses.whole.is_none(), "{uses:?}");
    let (reads, writes) = names(&uses);
    assert!(reads.contains(&"name"), "reads {reads:?}");
    assert!(writes == ["burned"], "writes {writes:?}");
    assert!(!reads.contains(&"ships"), "reads {reads:?}");
}

#[test]
fn accepts_listing_a_field_reached_through_another_method() {
    let uses = uses_of(
        "let tally(mut this): unit; let run(mut this): unit;",
        "let tally(mut this): unit { this.burned = 0; } \
         let run(mut this): unit { this.tally(); }",
        "run",
    );
    let (_, writes) = names(&uses);
    assert!(writes == ["burned"], "writes {writes:?}");
    let through = uses.writes["burned"].through.as_deref();
    assert!(
        through.is_some_and(|name| name.contains("tally")),
        "through {through:?}"
    );
}

#[test]
fn accepts_listing_methods_that_call_each_other() {
    let signatures = "let ping(mut this, n: i32): unit; let pong(mut this, n: i32): unit;";
    let bodies =
        "let ping(mut this, n: i32): unit { if (n > 0) { this.burned = n; this.pong(n - 1); } } \
         let pong(mut this, n: i32): unit { if (n > 0) { let a = this.name; this.ping(n - 1); } }";
    for method in ["ping", "pong"] {
        let uses = uses_of(signatures, bodies, method);
        let (reads, writes) = names(&uses);
        assert!(uses.whole.is_none(), "{method}: {uses:?}");
        assert!(writes == ["burned"], "{method} writes {writes:?}");
        assert!(reads.contains(&"name"), "{method} reads {reads:?}");
    }
}

#[test]
fn accepts_lending_the_whole_record_when_the_body_uses_this_as_a_value() {
    for (signatures, bodies, method, reason) in [
        (
            "let log(mut this): unit;",
            "let log(mut this): unit { this.burned = count(this); }",
            "log",
            "value",
        ),
        (
            "let take(move this): i32;",
            "let take(move this): i32 { return this.burned; }",
            "take",
            "move this",
        ),
        (
            "let later(this): i32;",
            "let later(this): i32 { let f = () => { return this.burned; }; return f(); }",
            "later",
            "lambda",
        ),
        (
            "let first(this): View<Vec<Ship>>;",
            "let first(this): View<Vec<Ship>> { return this.ships; }",
            "first",
            "view",
        ),
    ] {
        let project = temp_project(
            &format!("{FLEET} impl Fleet = {{ {signatures} }}"),
            &format!("let count(fleet: Fleet): i32 {{ return fleet.burned + 1; }} impl Fleet = {{ {bodies} }}"),
        );
        let analysis = project.output();
        let uses = analysis
            .method_fields
            .iter()
            .find(|(key, _)| key.name == SymbolKey::member_name("Fleet", method))
            .map(|(_, uses)| uses.clone());
        let whole = uses.as_ref().and_then(|uses| uses.whole.clone());
        assert!(
            whole.as_deref().is_some_and(|why| why.contains(reason)),
            "{method}: expected whole ({reason}), got {uses:?} {:?}",
            analysis.diagnostics
        );
    }
}
