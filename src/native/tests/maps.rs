//! The maps and sets of 02 §07.06.17, natively and
//! interpreted: each `maps` fixture returns the same value and destroys
//! the same values both ways.

use super::*;

// A map or set of `Clone` keys and values clones into a new one with the
// same entries, which a change to the original leaves alone (02 §07.06.17).
#[test]
fn accepts_cloned_maps_and_sets_natively() {
    returns(
        "let main(): usize {\
           let mut a: UnorderedMap<String, i32> = UnorderedMap.new();\
           let _ = UnorderedMap.insert(mut a, String.from(\"x\"), 1);\
           let b = a.clone();\
           let _ = UnorderedMap.insert(mut a, String.from(\"y\"), 2);\
           let mut c: OrderedMap<i32, String> = OrderedMap.new();\
           let _ = OrderedMap.insert(mut c, 3, String.from(\"z\"));\
           let d = c.clone();\
           let _ = OrderedMap.insert(mut c, 4, String.from(\"w\"));\
           let mut e: OrderedSet<i32> = OrderedSet.new();\
           let _ = OrderedSet.insert(mut e, 5);\
           let f = e.clone();\
           let _ = OrderedSet.insert(mut e, 6);\
           let mut g: UnorderedSet<i32> = UnorderedSet.new();\
           let _ = UnorderedSet.insert(mut g, 7);\
           let h = g.clone();\
           let _ = UnorderedSet.insert(mut g, 8);\
           let mut out = UnorderedMap.len(b) * 1000 + OrderedMap.len(d) * 100 + OrderedSet.len(f) * 10 + UnorderedSet.len(h);\
           if (UnorderedMap.contains(b, String.from(\"x\")) && OrderedMap.contains(d, 3) && OrderedSet.contains(f, 5) && UnorderedSet.contains(h, 7)) { out = out + 10000; }\
           return out;\
         }",
        "11111",
    );
}

#[test]
fn accepts_inserting_finding_and_removing_natively() {
    returns_fixture("maps/valid/unordered-basics", "3000137970001000105");
}

#[test]
fn accepts_keys_that_all_hash_alike_natively() {
    returns_fixture("maps/valid/unordered-colliding-keys", "119030");
}

#[test]
fn accepts_destroying_each_value_once_natively() {
    returns_fixture("maps/valid/unordered-destroys-values", "2");
}

#[test]
fn accepts_text_keys_natively() {
    returns_fixture("maps/valid/unordered-string-keys", "33");
}

#[test]
fn accepts_derived_keys_natively() {
    returns_fixture("maps/valid/derived-hash", "212141");
}

#[test]
fn accepts_set_operations_natively() {
    returns_fixture("maps/valid/unordered-set-operations", "5151010");
}

#[test]
fn accepts_random_changes_that_agree_with_a_list_natively() {
    returns_fixture("maps/valid/unordered-against-a-list", "212000");
}

#[test]
fn accepts_an_ordered_map_walked_in_key_order_natively() {
    returns_fixture("maps/valid/ordered-basics", "3000137970001000129");
}

#[test]
fn accepts_an_ordered_map_against_a_list_natively() {
    returns_fixture("maps/valid/ordered-against-a-list", "348000");
}

#[test]
fn accepts_an_ordered_map_destroying_each_value_once_natively() {
    returns_fixture("maps/valid/ordered-destroys-values", "2");
}

#[test]
fn accepts_the_ordered_set_operations_natively() {
    returns_fixture("maps/valid/ordered-set-operations", "51501234107");
}

#[test]
fn accepts_string_keys_in_order_natively() {
    returns_fixture("maps/valid/ordered-string-keys", "3475811");
}
