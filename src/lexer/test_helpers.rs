use super::*;

pub(crate) fn scan(text: &str) -> LexOutput {
    let source = SourceFile::new("test.sr", text).unwrap();
    lex(&source)
}

pub(crate) fn codes(output: &LexOutput) -> Vec<&str> {
    output
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}
