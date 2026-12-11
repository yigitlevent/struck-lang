//! `textDocument/semanticTokens/full` over SAI `tokens.classify`
//! (04 §11.03.16): the legend, and the tokens in LSP's relative form.

use super::position::Encoding;
use crate::sai::{ClassifiedToken, NameKind, NameModifier};
use lsp_types::{SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokensLegend};

/// The token types and modifiers, in the order the encoded numbers name.
pub(crate) fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: KINDS.iter().map(|(_, ty)| ty.clone()).collect(),
        token_modifiers: MODIFIERS
            .iter()
            .map(|(_, modifier)| modifier.clone())
            .collect(),
    }
}

const KINDS: [(NameKind, SemanticTokenType); 10] = [
    (NameKind::Namespace, SemanticTokenType::NAMESPACE),
    (NameKind::Type, SemanticTokenType::TYPE),
    (NameKind::Interface, SemanticTokenType::INTERFACE),
    (NameKind::TypeParameter, SemanticTokenType::TYPE_PARAMETER),
    (NameKind::EnumMember, SemanticTokenType::ENUM_MEMBER),
    (NameKind::Function, SemanticTokenType::FUNCTION),
    (NameKind::Method, SemanticTokenType::METHOD),
    (NameKind::Parameter, SemanticTokenType::PARAMETER),
    (NameKind::Variable, SemanticTokenType::VARIABLE),
    (NameKind::Property, SemanticTokenType::PROPERTY),
];

const MODIFIERS: [(NameModifier, SemanticTokenModifier); 3] = [
    (
        NameModifier::Declaration,
        SemanticTokenModifier::DECLARATION,
    ),
    (NameModifier::Readonly, SemanticTokenModifier::READONLY),
    (
        NameModifier::DefaultLibrary,
        SemanticTokenModifier::DEFAULT_LIBRARY,
    ),
];

/// The tokens of `text`, whose first byte is byte `first` of the file SAI
/// classified, each relative to the one before: one pass over the text.
/// A token outside `text` is left out.
pub(crate) fn encode(
    text: &str,
    first: usize,
    tokens: &[ClassifiedToken],
    encoding: Encoding,
) -> Vec<SemanticToken> {
    let mut encoded = Vec::with_capacity(tokens.len());
    // Where the walk is: a byte of `text`, its line and its column.
    let (mut at, mut line, mut column) = (0usize, 0u32, 0u32);
    // Where the last token started.
    let (mut last_line, mut last_column) = (0u32, 0u32);
    for token in tokens {
        let Some(start) = (token.range.start_byte as usize).checked_sub(first) else {
            continue;
        };
        let end = token.range.end_byte as usize - first;
        if start < at
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            continue;
        }
        for ch in text[at..start].chars() {
            if ch == '\n' {
                line += 1;
                column = 0;
            } else {
                column += width(ch, encoding);
            }
        }
        at = start;
        let length = text[start..end].chars().map(|ch| width(ch, encoding)).sum();
        let Some(kind) = KINDS.iter().position(|(kind, _)| *kind == token.kind) else {
            continue;
        };
        let modifiers = token.modifiers.iter().fold(0, |bits, modifier| {
            let bit = MODIFIERS
                .iter()
                .position(|(known, _)| known == modifier)
                .map_or(0, |index| 1 << index);
            bits | bit
        });
        encoded.push(SemanticToken {
            delta_line: line - last_line,
            delta_start: if line == last_line {
                column - last_column
            } else {
                column
            },
            length,
            token_type: kind as u32,
            token_modifiers_bitset: modifiers,
        });
        (last_line, last_column) = (line, column);
    }
    encoded
}

fn width(ch: char, encoding: Encoding) -> u32 {
    match encoding {
        Encoding::Utf8 => ch.len_utf8() as u32,
        Encoding::Utf16 => ch.len_utf16() as u32,
    }
}
