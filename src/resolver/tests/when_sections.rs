//! `when Trait` sections (01 §05.04).
use super::*;
use crate::diagnostic::RepairCertainty;

const SIZE: &str = "type Point = { x: i64; } trait Size = { let size(this): i64; }";

#[test]
fn accepts_a_section_whose_signatures_come_from_the_trait() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            &format!("{SIZE} impl Point = {{ when Size; }}"),
        ),
        (
            "src/main.sr",
            "impl Point = { when Size { let size(this) { return this.x; } } }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A body under a section's derived signature names its own parameters
// and writes its own types; T0042 compares the types with the trait's
// (01 §05.04.06).
#[test]
fn accepts_a_section_body_that_renames_and_writes_what_the_trait_gives() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "trait Scale = { let scale(this, move by: Self): Self; } impl i64 = { when Scale; }",
        ),
        (
            "src/main.sr",
            "impl i64 = { when Scale { let scale(this, factor: i64): i64 { return this * factor; } } }",
        ),
    ]);
    // The written types are W0009; nothing is R0015.
    assert_eq!(
        codes_of(&diagnostics),
        ["W0009", "W0009"],
        "{diagnostics:?}"
    );
}

// A trait declared in another module's `.srd` is global within the
// package (06 §15.12), so a section takes its signatures from it.
#[test]
fn accepts_a_section_of_a_trait_another_module_declares() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", SIZE),
        (
            "types/geo.srd",
            "type Tile = { n: i64; } impl Tile = { when Size; }",
        ),
        (
            "src/geo.sr",
            "impl Tile = { when Size { let size(this) { return this.n; } } }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A section derives only the signatures of the bodies it writes: a
// required method neither file writes is T0040, as for any impl.
#[test]
fn rejects_a_section_without_a_required_body() {
    let diagnostics = crate::driver::test_helpers::check_codes(
        &format!("{SIZE} impl Point = {{ when Size; }}"),
        "impl Point = { when Size; } let main(): i32 { return 0; }",
    );
    assert_eq!(diagnostics, ["T0040"], "{diagnostics:?}");
}

#[test]
fn rejects_a_code_section_the_schema_does_not_declare_with_a_repair_that_adds_it() {
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", &format!("{SIZE} impl Point = {{ }}")),
        (
            "src/main.sr",
            "impl Point = { when Size { let size(this) { return this.x; } } }",
        ),
    ]);
    assert_eq!(codes_of(&diagnostics), ["R0027"], "{diagnostics:?}");
    let repair = &diagnostics[0].repairs[0];
    assert_eq!(repair.certainty, RepairCertainty::Proven);
    assert_eq!(repair.edits[0].range.path, "types/main.srd");
    assert_eq!(repair.edits[0].replacement, "  when Size;\n");
}

#[test]
fn accepts_a_schema_section_alone_when_the_trait_needs_no_body() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "type Point = { x: i64; } trait Marked = { let mark(this): i64 { return 0; } } \
             impl Point = { when Copy; when Marked; }",
        ),
        ("src/main.sr", ""),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_signature_the_trait_gives_with_a_repair_that_removes_it() {
    let schema = format!("{SIZE} impl Point = {{ when Size {{ let size(this): i64; }} }}");
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", &schema),
        (
            "src/main.sr",
            "impl Point = { when Size { let size(this) { return this.x; } } }",
        ),
    ]);
    assert_eq!(codes_of(&diagnostics), ["W0007"], "{diagnostics:?}");
    assert_eq!(
        diagnostics[0].primary.start_byte as usize,
        schema.rfind("let size").unwrap()
    );
    // The section's one member: the repair leaves `when Size;`.
    let edit = &diagnostics[0].repairs[0].edits[0];
    assert_eq!(edit.replacement, "when Size;");
    assert_eq!(
        edit.range.start_byte as usize,
        schema.rfind("when Size").unwrap()
    );
}

// A signature that says what the trait's does in other words: a read of a
// `Copy` type the trait moves, the type's name for `Self` (01 §05.04.06).
#[test]
fn rejects_a_signature_the_trait_gives_in_other_words() {
    let schema = "type Point = { x: i64; } \
                  trait Pair = { let first(this, move other: Self): i64; let second(this, other: Self): i64; } \
                  impl Point = { when Copy; when Pair { \
                  let first(this, other: Self): i64; @effects() let second(this, other: Point): i64; } }";
    let diagnostics = project_diagnostics(&[
        ("types/main.srd", schema),
        (
            "src/main.sr",
            "impl Point = { when Pair { \
             let first(this, other) { return this.x; } \
             let second(this, other) { return other.x; } } }",
        ),
    ]);
    let restated: Vec<_> = diagnostics.iter().filter(|d| d.code == "W0007").collect();
    assert_eq!(restated.len(), 2, "{diagnostics:?}");
    // Two members: each repair removes its signature, attributes and all.
    let second = restated[1].repairs[0].edits[0].clone();
    assert_eq!(second.replacement, "");
    assert_eq!(
        second.range.start_byte as usize,
        schema.find("@effects()").unwrap()
    );
}

#[test]
fn accepts_a_generic_trait_with_the_section_arguments() {
    let diagnostics = project_diagnostics(&[
        (
            "types/main.srd",
            "type Point = { x: i64; } trait Grow<By> = { let grow(this, by: By): i64; } \
             impl Point = { when Grow<i64>; }",
        ),
        (
            "src/main.sr",
            "impl Point = { when Grow<i64> { let grow(this, by) { return this.x + by; } } }",
        ),
    ]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
