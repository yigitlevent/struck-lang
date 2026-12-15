//! The maps and sets of 02 §07.06.17, natively and
//! interpreted: each `maps` fixture returns the same value and destroys
//! the same values both ways.

use super::*;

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
