use super::*;

#[test]
fn accepts_utf8_byte_ranges_and_rejects_bad_boundaries() {
    let source = SourceFile::new("main.sr", "aé\nx").unwrap();
    let span = Span::new(1, 3).unwrap();
    assert_eq!(source.slice(span), Some("é"));
    assert_eq!(
        source.line_column(3),
        Some(LineColumn { line: 1, column: 3 })
    );
    assert_eq!(
        source.line_column(4),
        Some(LineColumn { line: 2, column: 1 })
    );
    assert_eq!(source.line_column(2), None);
    assert_eq!(source.slice(Span::new(0, 6).unwrap()), None);
}

#[test]
fn accepts_line_columns_of_empty_lines_and_end_of_file() {
    let source = SourceFile::new("main.sr", "a\r\n\nb").unwrap();
    assert_eq!(
        source.line_column(3),
        Some(LineColumn { line: 2, column: 1 })
    );
    assert_eq!(
        source.line_column(4),
        Some(LineColumn { line: 3, column: 1 })
    );
    assert_eq!(
        source.line_column(5),
        Some(LineColumn { line: 3, column: 2 })
    );
}

#[test]
fn accepts_files_in_a_source_map_and_rejects_duplicate_paths() {
    let first = SourceFile::new("a.sr", "first").unwrap();
    let second = SourceFile::new("nested/b.sr", "é").unwrap();
    let mut source_map = SourceMap::from_sources([first, second]).unwrap();
    let range = SourceRange {
        path: "nested/b.sr".to_owned(),
        start_byte: 0,
        end_byte: 2,
    };
    assert_eq!(source_map.slice(&range), Some("é"));
    assert_eq!(
        source_map.line_column(&range),
        Some(LineColumn { line: 1, column: 1 })
    );
    assert_eq!(source_map.files().count(), 2);
    assert_eq!(
        source_map.insert(SourceFile::new("a.sr", "duplicate").unwrap()),
        Err(DuplicateSourcePath("a.sr".to_owned()))
    );
}
