use crate::diagnostic::Severity;
use crate::ffi::test_helpers::{by_code, diagnostics};

#[test]
fn accepts_a_full_valid_module() {
    let all = diagnostics(
        "@repr(C)\n\
         type Point = { x: i32; y: i32; }",
        "extern \"C\" {\n\
             import let make(x: i32): i32;\n\
             export let double(n: i32): i32;\n\
         }\n\
         let double(n: i32): i32 {\n\
             return n + n;\n\
         }",
    );
    assert!(all.is_empty(), "{all:?}");
}

#[test]
fn rejects_an_unsupported_abi_and_skips_its_items() {
    let all = diagnostics(
        "",
        "extern \"notc\" {\n    import let f(a: i32): i32;\n    }",
    );
    assert_eq!(by_code(&all, "A0002").len(), 1, "{all:?}");
    assert!(by_code(&all, "A0001").is_empty());
}

#[test]
fn rejects_a_link_name_that_is_not_a_c_identifier() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    @link_name(\"9bad\") import let f(a: i32): i32;\n    }",
    );
    assert_eq!(by_code(&all, "A0001").len(), 1, "{all:?}");
    assert!(by_code(&all, "A0002").is_empty());
}

#[test]
fn rejects_a_foreign_function_returning_str() {
    let all = diagnostics("", "extern \"C\" {\n    import let s(): View<str>;\n    }");
    assert_eq!(by_code(&all, "A0001").len(), 1, "{all:?}");
    assert!(by_code(&all, "T0001").is_empty());
}

#[test]
fn rejects_a_by_value_record_parameter() {
    let all = diagnostics(
        "type Vec2 = { x: i32; y: i32; }",
        "extern \"C\" {\n    import let bad(move v: Vec2): i32;\n    }",
    );
    assert_eq!(by_code(&all, "A0001").len(), 1, "{all:?}");
}

#[test]
fn rejects_a_record_reference_without_repr_c() {
    let all = diagnostics(
        "type Vec2 = { x: i32; y: i32; }",
        "extern \"C\" {\n    import let bad(v: Vec2): i32;\n    }",
    );
    assert_eq!(by_code(&all, "B0001").len(), 1, "{all:?}");
    assert!(by_code(&all, "A0001").is_empty());
}

#[test]
fn accepts_a_reference_to_a_repr_c_record() {
    let all = diagnostics(
        "@repr(C)\n\
         type Point = { x: i32; y: i32; }",
        "extern \"C\" {\n    import let good(p: Point): i32;\n    }",
    );
    assert!(by_code(&all, "A0001").is_empty());
    assert!(by_code(&all, "B0001").is_empty());
    assert!(by_code(&all, "A0002").is_empty());
}

#[test]
fn rejects_a_foreign_parameter_without_a_type() {
    let all = diagnostics("", "extern \"C\" {\n    import let f(a): i32;\n    }");
    assert_eq!(by_code(&all, "T0001").len(), 1, "{all:?}");
}

#[test]
fn rejects_export_items_without_a_source_declaration() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    export let missing(a: i32): i32;\n    }\n\
         extern \"C\" {\n    export let ghost: i32;\n    }",
    );
    assert_eq!(by_code(&all, "R0005").len(), 2, "{all:?}");
}

#[test]
fn rejects_an_export_that_mismatches_the_source_signature() {
    let all = diagnostics(
        "",
        "let f(a: i32): i32 { return a; }\n\
         extern \"C\" {\n    export let f(a: i32): f32;\n    }",
    );
    assert_eq!(by_code(&all, "T0002").len(), 1, "{all:?}");
    assert!(by_code(&all, "R0005").is_empty());
}

#[test]
fn rejects_exporting_an_immutable_binding_as_mut() {
    let all = diagnostics(
        "",
        "let g: i32 = 4;\n\
         extern \"C\" {\n    export let mut g: i32;\n    }",
    );
    assert_eq!(by_code(&all, "T0013").len(), 1, "{all:?}");
    assert!(by_code(&all, "T0002").is_empty());
}

#[test]
fn rejects_a_foreign_call_outside_unsafe() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let add(a: i32, b: i32): i32;\n    }\n\
         let caller(): i32 {\n    return add(1, 2);\n    }",
    );
    assert_eq!(by_code(&all, "U0001").len(), 1, "{all:?}");
}

#[test]
fn accepts_a_foreign_call_inside_unsafe() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let add(a: i32, b: i32): i32;\n    }\n\
         let caller(): i32 {\n    unsafe {\n        return add(1, 2);\n    }\n    }",
    );
    assert!(by_code(&all, "U0001").is_empty(), "{all:?}");
}

#[test]
fn rejects_a_foreign_data_read_outside_unsafe() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let counter: i32;\n    }\n\
         let readCounter(): i32 {\n    return counter;\n    }",
    );
    assert_eq!(by_code(&all, "U0001").len(), 1, "{all:?}");
}

#[test]
fn accepts_unsafe_inside_a_destructor() {
    // Empty `unsafe { }` inside a destructor body is allowed.
    let all = diagnostics(
        "type Box2 = { value: i32; }",
        "impl Box2 = {\n    let drop(mut this): unit {\n        unsafe {\n        }\n    }\n    }",
    );
    let all_str: Vec<_> = all
        .iter()
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    eprintln!("allow_unsafe diagnostics: {:?}", all_str);
    let reported = by_code(&all, "O0008");
    assert!(
        reported.is_empty(),
        "empty unsafe block should be allowed in drop; got {:?}",
        reported
    );
}

#[test]
fn rejects_foreign_data_access_outside_unsafe_in_destructor() {
    // Foreign data read at unsafe_depth 0 inside a destructor is rejected.
    // The diagnostics() helper runs check_types() which internally calls
    // validate_ffi(), which walks all module bodies for destructor unsafe/foreign checks.
    let all = diagnostics(
        "type Box3 = { value: i32; }\
         impl Box3 = { let drop(mut this): unit; }",
        "extern \"C\" {\n    import let leaked_data: i32;\n    }\n\
         impl Box3 = {\n    let drop(mut this): unit {\n        let val = leaked_data;\n    }\n    }",
    );
    let all_str: Vec<_> = all
        .iter()
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    eprintln!("rejects_foreign diagnostics: {:?}", all_str);
    let reported = all.iter().filter(|d| d.code == "O0008").collect::<Vec<_>>();
    // `check_destructor_block` reports foreign data access outside
    // `unsafe` in a destructor as O0008.
    if reported.is_empty() {
        // Fallback: check if it might be a type-checking error instead
        let maybe_errors = all
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .collect::<Vec<_>>();
        eprintln!(
            "Non-O0008 errors: {:?}",
            maybe_errors.iter().map(|d| &d.message).collect::<Vec<_>>()
        );
    }
    assert!(
        !reported.is_empty(),
        "foreign data at top level inside drop must be rejected; all={:?}, reported={:?}",
        all_str,
        reported.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
    assert!(
        reported
            .iter()
            .any(|d| d.message.contains("foreign data access")),
        "expected 'foreign data access' in: {:?}",
        all.iter().map(|d| &d.message).collect::<Vec<_>>()
    );
}

#[test]
fn accepts_foreign_data_access_inside_unsafe_in_a_destructor() {
    // Foreign data read inside `unsafe { ... }` within drop is allowed.
    let all = diagnostics(
        "type Box4 = { value: i32; }",
        "extern \"C\" {\n    import let leaked_data: i32;\n    }\n\
         impl Box4 = {\n    let drop(mut this): unit {\n        unsafe {\n            let _ = leaked_data;\n        }\n    }\n    }",
    );
    let reported = by_code(&all, "O0008");
    assert!(
        reported.is_empty(),
        "foreign data inside unsafe block in drop should be allowed; got {:?}",
        reported
    );
}

#[test]
fn rejects_each_error_once_across_multiple_extern_blocks() {
    // Two extern blocks must not duplicate the unsafe-boundary walk.
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let add(a: i32, b: i32): i32;\n    }\n\
         extern \"C\" {\n    import let counter: i32;\n    }\n\
         let caller(): i32 {\n    return add(1, 2);\n    }",
    );
    assert_eq!(by_code(&all, "U0001").len(), 1, "{all:?}");
}

// A generic record has no C layout yet,
// so it can't cross the boundary, even behind a reference.
#[test]
fn rejects_a_generic_record_crossing_the_boundary() {
    let all = diagnostics(
        "@repr(C)\n\
         type Holder<T> = { item: T; }",
        "extern \"C\" {\n    import let bad(h: Holder<i32>): i32;\n    }",
    );
    let errors = by_code(&all, "A0001");
    assert_eq!(errors.len(), 1, "{all:?}");
    assert!(errors[0].message.contains("Holder<i32>"), "{all:?}");
}

// A table or a row view crosses only as a read parameter, never
// as a result, and a handle crosses both ways (04 §12.06).
#[test]
fn rejects_tables_and_row_views_as_foreign_results() {
    for ty in ["Table<P>", "Row<P>", "RowMut<P>"] {
        let all = diagnostics(
            "table P { x: i32; }",
            &format!("extern \"C\" {{\n    import let f(): {ty};\n    }}"),
        );
        assert_eq!(by_code(&all, "A0001").len(), 1, "{ty}: {all:?}");
    }
    for ty in ["Table<P>", "Row<P>", "RowMut<P>", "Handle<P>"] {
        let all = diagnostics(
            "@handles table P { x: i32; }",
            &format!("extern \"C\" {{\n    import let f(p: {ty}): i32;\n    }}"),
        );
        assert!(by_code(&all, "A0001").is_empty(), "{ty}: {all:?}");
    }
}

/// A test-only target with a second C ABI: the ABI
/// check reads the target's entry, not a constant.
const TWO_ABIS: crate::layout::Target = crate::layout::Target {
    triple: "test-two-abis",
    pointer_size: 8,
    max_alignment: 16,
    int128_alignment: 16,
    c_abis: &["C", "system"],
    c_extends_narrow: true,
};

#[test]
fn accepts_the_abis_of_the_target_in_the_table() {
    use crate::ffi::test_helpers::ffi_diagnostics_for;
    let source = "extern \"system\" {\n    import let f(a: i32): i32;\n    }";
    let host = ffi_diagnostics_for(source, crate::layout::default_target());
    assert_eq!(by_code(&host, "A0002").len(), 1, "{host:?}");
    assert!(host[0].message.contains("\"C\""), "{host:?}");
    let other = ffi_diagnostics_for(source, &TWO_ABIS);
    assert!(by_code(&other, "A0002").is_empty(), "{other:?}");
}

// `unit` and `never` are primitives to FFI as they are to the type checker:
// the one `primitive_type` table names them.
#[test]
fn rejects_a_unit_parameter_of_a_foreign_function() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let bad(v: unit): i32;\n    }",
    );
    assert_eq!(by_code(&all, "A0001").len(), 1, "{all:?}");
}

#[test]
fn accepts_a_foreign_function_that_returns_unit_or_never() {
    let all = diagnostics(
        "",
        "extern \"C\" {\n    import let done(): unit;\n    import let abort(): never;\n    }",
    );
    assert!(by_code(&all, "A0001").is_empty(), "{all:?}");
}

#[test]
fn accepts_a_table_with_a_note_for_each_column_left_out() {
    let all = diagnostics(
        "type Vec2 = { x: f64; y: f64; }\n\
         table Body { name: String; @flatten position: Vec2; tags: Vec<u8>; mass: f64; }",
        "extern \"C\" {\n\
             @effects()\n\
             import let weigh(bodies: Table<Body>): f64;\n\
         }",
    );
    let notes = by_code(&all, "A0003");
    assert_eq!(notes.len(), 2, "a note per column left out {all:?}");
    assert!(
        notes.iter().all(|note| note.severity == Severity::Note),
        "notes, not errors {notes:?}"
    );
    assert!(
        notes[0].message.contains("`name`") && notes[0].message.contains("BodyColumns"),
        "names the column and the record {notes:?}"
    );
    assert_eq!(all.len(), 2, "nothing else {all:?}");
}

// 02 §06.04.03: what an `AtomicPtr` gives is a raw pointer, read only
// inside `unsafe` (02 §06.06).
#[test]
fn rejects_reading_through_an_atomic_pointer_outside_unsafe() {
    let all = diagnostics(
        "",
        "let main(): i32 {\n    let mut x = 1;\n    let shared = AtomicPtr.new(PointerMut.of(mut x));\n    return PointerMut.read(shared.load());\n    }",
    );
    assert_eq!(by_code(&all, "U0001").len(), 1, "{all:?}");
    assert!(by_code(&all, "R0005").is_empty(), "{all:?}");
}

// A raw pointer's `read` named as a value outside `unsafe` could be called
// anywhere, so naming it is U0001 too, once (02 §06.06, 03 §09.01).
#[test]
fn rejects_a_pointer_read_named_as_a_value_outside_unsafe() {
    let all = diagnostics(
        "",
        "let get<F: Fn(Pointer<i32>) -> i32>(move f: F, p: Pointer<i32>): i32 { return f(p); }\n\
         let to<F: Fn(Pointer<i32>) -> Pointer<u32>>(move f: F, p: Pointer<i32>): i32 { return 0; }\n\
         let main(): i32 { let x: i32 = 5; let p = Pointer.of(x); return get(Pointer.read, p) + to(Pointer.cast::<u32>, p); }",
    );
    assert_eq!(by_code(&all, "U0001").len(), 2, "{all:?}");
    let inside = diagnostics(
        "",
        "let get<F: Fn(Pointer<i32>) -> i32>(move f: F, p: Pointer<i32>): i32 { return f(p); }\n\
         let main(): i32 { let x: i32 = 5; let p = Pointer.of(x); unsafe { return get(Pointer.read, p); } }",
    );
    assert!(by_code(&inside, "U0001").is_empty(), "{inside:?}");
}

// A message names a parameter as the declaration writes it, never with a
// `&` no program can write (02 §06.01.06).
#[test]
fn rejects_a_by_value_record_parameter_naming_it_as_written() {
    let all = diagnostics(
        "type Vec2 = { x: i32; y: i32; }",
        "extern \"C\" {\n    import let bad(v: Vec2): i32;\n    import let worse(mut w: Vec2): i32;\n}",
    );
    let messages: Vec<&str> = by_code(&all, "B0001")
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "parameter `v: Vec2` requires a deterministic C layout",
            "parameter `mut w: Vec2` requires a deterministic C layout",
        ],
        "{all:?}"
    );
}

#[test]
fn rejects_parameters_with_no_c_mapping_naming_them_as_written() {
    let all = diagnostics(
        "type U = | A | B;",
        "extern \"C\" {\n    import let pick(u: U): i32;\n    import let pair(mut t: (i32, i32)): i32;\n    import let half(h: f16): i32;\n}",
    );
    let messages: Vec<&str> = by_code(&all, "A0001")
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            "parameter `u: U` must be a `@repr(C)` record",
            "parameter `mut t: (i32, i32)` cannot cross the C ABI",
            "parameter `h: f16` crosses the C ABI only as a field of a `@repr(C)` record",
        ],
        "{all:?}"
    );
}

// A `@repr(C)` record that holds itself has no size, so it has no C
// layout (04 §12.05): the check ends instead of following it forever.
#[test]
fn rejects_a_record_that_holds_itself_at_the_c_boundary() {
    let all = crate::driver::on_large_stack(|| {
        diagnostics(
            "@repr(C)\n\
             type Point = { x: Point; y: i32; }",
            "extern \"C\" {\n\
                 import let length(p: Point): i32;\n\
             }",
        )
    });
    assert!(
        !all.is_empty(),
        "a record that holds itself can't cross: {all:?}"
    );
}
