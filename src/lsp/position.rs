//! Byte offsets, which SAI speaks, to LSP positions and back. An LSP
//! position is a line and a column; the column counts UTF-16 code units
//! unless the client and server agreed on UTF-8 bytes.

use lsp_types::Position;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

impl Encoding {
    fn width(self, ch: char) -> usize {
        match self {
            Encoding::Utf8 => ch.len_utf8(),
            Encoding::Utf16 => ch.len_utf16(),
        }
    }
}

/// The position of byte `offset` in `text`. An offset past the end is the
/// end; one inside a character is that character's start.
pub fn position_of(text: &str, offset: usize, encoding: Encoding) -> Position {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column: usize = before[line_start..]
        .chars()
        .map(|ch| encoding.width(ch))
        .sum();
    Position::new(to_u32(line), to_u32(column))
}

/// The byte offset of `position` in `text`. A line past the end is the end
/// of the text; a column past the line's end is the end of the line; a
/// column inside a character is that character's start.
pub fn offset_of(text: &str, position: Position, encoding: Encoding) -> usize {
    let mut line_start = 0;
    for _ in 0..position.line {
        match text[line_start..].find('\n') {
            Some(newline) => line_start += newline + 1,
            None => return text.len(),
        }
    }
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |newline| line_start + newline);
    let wanted = position.character as usize;
    let mut column = 0;
    for (index, ch) in text[line_start..line_end].char_indices() {
        let width = encoding.width(ch);
        if column + width > wanted {
            return line_start + index;
        }
        column += width;
    }
    line_end
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
