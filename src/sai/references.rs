//! `symbol.references`: every place a symbol is named.
//!
//! Each whole-word occurrence of the name in the project's files is asked
//! what it names, as `symbol.at` would answer, and kept when it names the
//! same symbol. Find-references then agrees with hover and definition by
//! construction.

use super::at::{word_at, Finder, SymbolAt, SymbolAtParams};
use super::*;
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolReferencesParams {
    /// The file and byte offset of one use or declaration, as `symbol.at`.
    pub path: String,
    pub offset: u32,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolReferencesResult {
    /// What is at the offset, as `symbol.at` gives it.
    pub target: Option<SymbolAt>,
    /// Every place the project's files name it, by path and position.
    pub references: Vec<SymbolReference>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolReference {
    /// The name, as written there.
    pub range: SourceRange,
    /// Whether this is where it is declared (a `.srd` signature, a `.sr`
    /// body, a `let` or a parameter) rather than a use.
    pub declaration: bool,
}

pub(crate) fn symbol_references(
    session: &Session,
    params: SymbolReferencesParams,
) -> Result<SymbolReferencesResult, SaiCallError> {
    let at = SymbolAtParams {
        path: params.path,
        offset: params.offset,
        sources: params.sources,
        expected_snapshot: params.expected_snapshot,
    };
    let (checked, snapshot, target) = super::at::target_at(session, at)?;
    let meta = ResultMeta {
        truncated: false,
        continuation: None,
        snapshot: session.meta_snapshot(&snapshot),
    };
    let Some(target) = target else {
        return Ok(SymbolReferencesResult {
            target: None,
            references: Vec::new(),
            meta,
        });
    };
    let mut references = Vec::new();
    for module in &checked.resolved.modules {
        // The prelude is the compiler's, not the project's.
        if module.source_path.starts_with('<') {
            continue;
        }
        let finder = Finder {
            checked: &checked,
            path: &module.source_path,
            text: module.source.text(),
        };
        for (start, _) in finder.text.match_indices(target.name.as_str()) {
            let end = start + target.name.len();
            if word_at(finder.text, start) != Some((start, end)) {
                continue;
            }
            let Some(found) = finder.at(start) else {
                continue;
            };
            // Where the target is declared counts whatever is declared
            // there: an inherited method's is its trait's default, which
            // `symbol.at` names as the trait's method.
            let declaration = target
                .declarations
                .iter()
                .any(|declared| finder.first_in(declared, &target.name) == Some(start));
            if !declaration && !same(&found, &target) {
                continue;
            }
            references.push(SymbolReference {
                range: found.range,
                declaration,
            });
        }
    }
    references.sort_by(|left, right| {
        (&left.range.path, left.range.start_byte).cmp(&(&right.range.path, right.range.start_byte))
    });
    references.dedup();
    Ok(SymbolReferencesResult {
        target: Some(target),
        references,
        meta,
    })
}

/// Whether two answers name one symbol: the same project symbol, or the
/// same local or field by where it is declared.
fn same(left: &SymbolAt, right: &SymbolAt) -> bool {
    left.kind == right.kind
        && match (&left.symbol, &right.symbol) {
            (Some(left), Some(right)) => left == right,
            (None, None) => {
                !left.declarations.is_empty()
                    && left.declarations.first() == right.declarations.first()
            }
            _ => false,
        }
}
