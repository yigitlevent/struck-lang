use super::span::Span;
use super::{LineColumn, SourceRange};
use std::fmt;

#[derive(Clone, Debug)]
pub struct SourceFile {
    path: String,
    text: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Result<Self, SourceTooLarge> {
        let text = text.into();
        let len = u32::try_from(text.len()).map_err(|_| SourceTooLarge)?;
        let mut line_starts = vec![0];

        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' && index < len as usize {
                line_starts.push((index + 1) as u32);
            }
        }

        Ok(Self {
            path: path.into(),
            text,
            line_starts,
        })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len_bytes(&self) -> u32 {
        self.text.len() as u32
    }

    pub fn range(&self, span: Span) -> SourceRange {
        SourceRange {
            path: self.path.clone(),
            start_byte: span.start,
            end_byte: span.end,
        }
    }

    pub fn slice(&self, span: Span) -> Option<&str> {
        if span.end > self.len_bytes() {
            return None;
        }
        self.text.get(span.start as usize..span.end as usize)
    }

    pub fn line_column(&self, byte_offset: u32) -> Option<LineColumn> {
        if byte_offset > self.len_bytes() || !self.text.is_char_boundary(byte_offset as usize) {
            return None;
        }

        let line_index = self
            .line_starts
            .partition_point(|start| *start <= byte_offset)
            - 1;
        let line_start = self.line_starts[line_index] as usize;
        let offset = byte_offset as usize;
        let column = self.text.get(line_start..offset)?.chars().count() + 1;

        Some(LineColumn {
            line: u32::try_from(line_index + 1).ok()?,
            column: u32::try_from(column).ok()?,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceTooLarge;

impl fmt::Display for SourceTooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("source file exceeds the 4 GiB source-range limit")
    }
}

impl std::error::Error for SourceTooLarge {}
