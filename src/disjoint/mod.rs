//! The `index_disjointness` fact of `symbol.inspect` (07 §16.03): each pair
//! of index projections of one collection the borrow checker compared,
//! since they would otherwise conflict, and what it proved. A `proven`
//! pair is accepted; an `unknown` one is O0004.

#[cfg(test)]
mod tests;

use crate::driver::CheckedProject;
use crate::source::SourceRange;

pub use crate::ownership::{DisjointnessFact, Pattern, Proof};

/// The facts whose later borrow lies inside `within`, in the order the
/// checker compared them.
pub fn index_disjointness(checked: &CheckedProject, within: &SourceRange) -> Vec<DisjointnessFact> {
    checked
        .analysis
        .index_disjointness
        .iter()
        .filter(|fact| contains(within, &fact.range))
        .cloned()
        .collect()
}

fn contains(within: &SourceRange, range: &SourceRange) -> bool {
    within.path == range.path
        && within.start_byte <= range.start_byte
        && range.end_byte <= within.end_byte
}
