use super::*;

/// The run of a fixture in `encoding/valid/`, in the interpreter and
/// natively, which must agree.
fn compare_fixture(name: &str) -> Option<(Did, Vec<String>, Vec<String>)> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/encoding/valid")
        .join(name)
        .join("src/main.sr");
    let source = std::fs::read_to_string(path).unwrap();
    compare_printing(&TempProject::with_source("native", &source), None)
}

// RFC 4648 §10's vectors encode and decode natively as in the interpreter
// (02 §07.06.08).
#[test]
fn accepts_the_rfc_4648_vectors_natively() {
    if let Some((_, _, printed)) = compare_fixture("rfc4648-vectors") {
        assert_eq!(
            printed.last().map(String::as_str),
            Some(
                "[666f6f626172] [Zm9vYmFy] [Zm9vYmFy] [MZXW6YTBOI======] [CSQPYRK1E8] \
                 foobar foobar foobar foobar foobar"
            ),
            "{printed:?}"
        );
    }
}

#[test]
fn accepts_each_decode_error_natively() {
    if let Some((_, _, printed)) = compare_fixture("decode-errors") {
        assert!(
            printed.contains(&"InvalidCharacter { at: 2 }".to_owned())
                && printed.contains(&"InvalidPadding".to_owned())
                && printed.contains(&"InvalidLength".to_owned()),
            "{printed:?}"
        );
    }
}

#[test]
fn accepts_every_byte_round_trip_natively() {
    if let Some((did, _, _)) = compare_fixture("every-byte-round-trip") {
        assert_eq!(
            did,
            Did::Returned("\"true true true true true 512 344 342 416 410\"".to_owned()),
            "{did:?}"
        );
    }
}

// Each width in both orders at its limits, a short read and a short
// `writeAt` (02 §07.06.08).
#[test]
fn accepts_each_unsigned_width_in_both_byte_orders_natively() {
    if let Some((_, _, printed)) = compare_fixture("byte-order-unsigned") {
        assert!(
            printed.contains(
                &"u32 04030201 01020304 Some { value: 16909060 } \
                  Some { value: 16909060 } None true false true"
                    .to_owned()
            ),
            "{printed:?}"
        );
    }
}

#[test]
fn accepts_each_signed_width_in_both_byte_orders_natively() {
    if let Some((_, _, printed)) = compare_fixture("byte-order-signed") {
        assert!(
            printed.contains(
                &"i32 00000080 80000000 Some { value: -2147483648 } \
                  Some { value: -2147483648 } None true false true"
                    .to_owned()
            ),
            "{printed:?}"
        );
    }
}

// A header written and read back in both orders (02 §07.06.08).
#[test]
fn accepts_a_header_written_and_read_back_natively() {
    if let Some((did, _, _)) = compare_fixture("byte-order-header") {
        assert_eq!(did, Did::Returned("24096".to_owned()), "{did:?}");
    }
}
