//! `textDocument/inlayHint` over SAI `hints.list` (04 §11.03.17), and the
//! settings that turn each kind on or off (05 §14.01.06).

use super::position::{position_of, Encoding};
use crate::sai::{Hint, HintKind};
use lsp_types::{InlayHint, InlayHintKind, InlayHintLabel, InlayHintTooltip};
use serde_json::Value;

/// Which kinds of hint the editor shows: `struck.inlayHints.types` and
/// `struck.inlayHints.chains`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HintSettings {
    pub types: bool,
    pub chains: bool,
}

impl Default for HintSettings {
    fn default() -> Self {
        HintSettings {
            types: true,
            chains: false,
        }
    }
}

impl HintSettings {
    /// Reads `{ "inlayHints": { "types": …, "chains": … } }`, the `struck`
    /// section of the client's settings. A setting left out keeps its value.
    pub(crate) fn update(&mut self, struck: &Value) {
        let hints = &struck["inlayHints"];
        if let Some(types) = hints["types"].as_bool() {
            self.types = types;
        }
        if let Some(chains) = hints["chains"].as_bool() {
            self.chains = chains;
        }
    }

    pub(crate) fn shows(self, kind: HintKind) -> bool {
        match kind {
            HintKind::Type => self.types,
            HintKind::Chain => self.chains,
        }
    }
}

/// The hints of `text`, whose first byte is byte `first` of the file SAI
/// listed, each placed after the end of its range. A hint outside `text`
/// is left out.
pub(crate) fn encode(
    text: &str,
    first: usize,
    hints: &[Hint],
    settings: HintSettings,
    encoding: Encoding,
) -> Vec<InlayHint> {
    hints
        .iter()
        .filter(|hint| settings.shows(hint.kind))
        .filter_map(|hint| {
            let end = (hint.range.end_byte as usize).checked_sub(first)?;
            if end > text.len() {
                return None;
            }
            let chain = hint.kind == HintKind::Chain;
            Some(InlayHint {
                position: position_of(text, end, encoding),
                label: InlayHintLabel::String(hint.label.clone()),
                kind: (!chain).then_some(InlayHintKind::TYPE),
                text_edits: None,
                tooltip: (hint.tooltip != hint.label)
                    .then(|| InlayHintTooltip::String(hint.tooltip.clone())),
                padding_left: Some(chain),
                padding_right: None,
                data: None,
            })
        })
        .collect()
}
