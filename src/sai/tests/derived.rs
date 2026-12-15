use super::*;

const DERIVED_TYPES: &str = "type Offer = { market: u32; tonnes: f64; }\
     type Ledger = { owner: Vec<u8>; first: Offer; }\
     type Tagged = { name: String; } impl Tagged = { when Eq; }\
     type Pair<T> = { left: T; right: T; }\
     @dyn trait Area = { let area(this): f32; }\
     type Opaque = { shape: Box<dyn Area>; }";

const DERIVED_SOURCE: &str = "let copyOf(l: Ledger): Ledger { return l.clone(); }\
     let same(a: Offer, b: Offer): bool { return a == b; }\
     let first(a: Offer, b: Offer): bool { return a < b; }\
     let label(o: Offer): String { return \"{o}\"; }\
     let count(n: u32): String { return \"{n}\"; }\
     let offerCopy(a: Offer): Offer { return a.clone(); }\
     impl Tagged = { when Eq { let eq(this, other) { return this.name == other.name; } } }\
     let main(): i32 { return 0; }";

fn derived_traits(sai: &Sai, name: &str) -> Value {
    let inspected = call(
        sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": name } }),
    );
    inspected
        .get("derived_traits")
        .cloned()
        .unwrap_or(Value::Null)
}

// 01 §05.04.07: `type.inspect` lists a type's derived traits and names the
// part that blocks a missing one; a written impl is not derived.
#[test]
fn accepts_inspecting_derived_traits_and_their_blockers() {
    let project = TempProject::with_files("sai-derived", DERIVED_TYPES, DERIVED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.24.0");
    let all = json!([
        { "trait": "Clone", "derived": true },
        { "trait": "Eq", "derived": true },
        { "trait": "Hash", "derived": true },
        { "trait": "Ord", "derived": true },
        { "trait": "Show", "derived": true }
    ]);
    let offer = derived_traits(&sai, "Offer");
    assert_eq!(
        offer,
        json!([
            { "trait": "Clone", "derived": true },
            { "trait": "Eq", "derived": true },
            {
                "trait": "Hash",
                "derived": false,
                "blocked_by": "its field `tonnes` (`f64`) has none"
            },
            { "trait": "Ord", "derived": true },
            { "trait": "Show", "derived": true }
        ]),
        "a float has no `Hash` {offer}"
    );
    let pair = derived_traits(&sai, "Pair");
    assert_eq!(
        pair, all,
        "a generic type, where its arguments have them {pair}"
    );
    let ledger = derived_traits(&sai, "Ledger");
    assert_eq!(
        ledger,
        json!([
            { "trait": "Clone", "derived": true },
            { "trait": "Eq", "derived": true },
            {
                "trait": "Hash",
                "derived": false,
                "blocked_by": "its field `owner` (`core:Vec<u8, core:Global>`) has none"
            },
            {
                "trait": "Ord",
                "derived": false,
                "blocked_by": "its field `owner` (`core:Vec<u8, core:Global>`) has none"
            },
            {
                "trait": "Show",
                "derived": false,
                "blocked_by": "its field `owner` (`core:Vec<u8, core:Global>`) has none"
            }
        ]),
        "{ledger}"
    );
    let tagged = derived_traits(&sai, "Tagged");
    assert!(
        tagged
            .as_array()
            .is_some_and(|traits| traits.iter().all(|derived| derived["trait"] != "Eq")),
        "a written `Eq` is not derived {tagged}"
    );
    let opaque = derived_traits(&sai, "Opaque");
    assert!(
        opaque
            .as_array()
            .is_some_and(|traits| traits.iter().all(|derived| derived["derived"] == false)),
        "a `Box<dyn Area>` blocks every derived trait {opaque}"
    );
}

// Before 1.24.0, `type.inspect` gives no `derived_traits`.
#[test]
fn accepts_no_derived_traits_before_their_version() {
    let project = TempProject::with_files("sai-derived-old", DERIVED_TYPES, DERIVED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.23.0");
    let offer = derived_traits(&sai, "Offer");
    assert_eq!(offer, Value::Null, "{offer}");
}

// 01 §05.04.07: a derived method has the effects of the parts' methods it
// calls, and `show` has `alloc`: `label` has what a number's `show` in
// text has.
#[test]
fn accepts_the_effects_of_derived_methods() {
    let project = TempProject::with_files("sai-derived-effects", DERIVED_TYPES, DERIVED_SOURCE);
    let sai = sai(&project);
    for (name, effects) in [
        ("copyOf", json!(["alloc"])),
        ("same", json!([])),
        ("first", json!([])),
        ("offerCopy", json!([])),
        ("count", json!(["alloc"])),
        ("label", json!(["alloc"])),
    ] {
        let inspected = call(
            &sai,
            "symbol.inspect",
            json!({ "symbol": { "module": "main", "name": name, "kind": "function" } }),
        );
        let names = inspected["effects"]
            .get("names")
            .cloned()
            .unwrap_or(json!([]));
        assert_eq!(names, effects, "`{name}` {inspected}");
    }
}
