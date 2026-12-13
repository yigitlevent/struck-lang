//! `Reader`, `Writer` and their buffered and in-memory forms
//! (02 §07.06.09), natively as the interpreter runs them.

use super::*;

#[test]
fn accepts_reading_bytes_through_a_reader_natively() {
    returns_project(
        include_str!(
            "../../../tests/fixtures/conformance/io/valid/reader-over-bytes/types/main.srd"
        ),
        include_str!("../../../tests/fixtures/conformance/io/valid/reader-over-bytes/src/main.sr"),
        "4062",
    );
}

#[test]
fn accepts_writing_into_a_vec_and_a_buffered_writer_natively() {
    returns_project(
        include_str!("../../../tests/fixtures/conformance/io/valid/writer-into-vec/types/main.srd"),
        include_str!("../../../tests/fixtures/conformance/io/valid/writer-into-vec/src/main.sr"),
        "44111",
    );
}

#[test]
fn accepts_the_errors_of_a_short_input_and_a_line_not_utf8_natively() {
    returns(
        include_str!(
            "../../../tests/fixtures/conformance/io/valid/read-exact-past-the-end/src/main.sr"
        ),
        "1",
    );
    returns(
        include_str!("../../../tests/fixtures/conformance/io/valid/line-not-utf8/src/main.sr"),
        "1",
    );
}

#[test]
fn rejects_an_unflushed_buffered_writer_natively() {
    aborts(
        include_str!("../../../tests/fixtures/conformance/io/valid/unflushed-buffered-writer/src/main.sr"),
        "panic at <core>/prelude.sr: a BufferedWriter was destroyed with bytes it didn't write; call `flush` first",
    );
}
