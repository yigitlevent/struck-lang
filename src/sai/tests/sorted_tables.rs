use super::*;

const SORTED_TYPES: &str =
    "@sorted(market, material) table Offer { market: u32; material: u16; tonnes: f64; }\
     table Plain { market: u32; }";

const SORTED_SOURCE: &str = "let main(): i32 { return 0; }";

fn table_of(sai: &Sai, name: &str) -> Value {
    let inspected = call(
        sai,
        "type.inspect",
        json!({ "type": { "module": "main", "name": name } }),
    );
    inspected.get("table").cloned().unwrap_or(Value::Null)
}

// 02 §07.02.06: `type.inspect` gives a sorted table's key columns in the
// order `@sorted` names them, and no key for an unsorted table.
#[test]
fn accepts_inspecting_a_sorted_tables_key() {
    let project = TempProject::with_files("sai-sorted", SORTED_TYPES, SORTED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.25.0");
    let offer = table_of(&sai, "Offer");
    assert_eq!(
        offer,
        json!({ "handles": false, "sorted": ["market", "material"] }),
        "{offer}"
    );
    let plain = table_of(&sai, "Plain");
    assert_eq!(plain, json!({ "handles": false }), "{plain}");
}

// Before 1.25.0, `type.inspect` gives no `sorted`.
#[test]
fn accepts_no_sort_key_before_its_version() {
    let project = TempProject::with_files("sai-sorted-old", SORTED_TYPES, SORTED_SOURCE);
    let sai = sai(&project);
    initialize_at(&sai, "1.24.0");
    let offer = table_of(&sai, "Offer");
    assert_eq!(offer, json!({ "handles": false }), "{offer}");
}
