//! The comparison of the two move analyses (04 §11.02): the ownership pass
//! finds moves on its own control-flow graph, and drop elaboration finds
//! them again on the typed IR. For each named local both passes drop, the
//! two must agree on whether it is whole there. A local only the
//! ownership pass found moved would be destroyed twice; one only drop
//! elaboration found moved can be used after its value is gone.

use std::collections::{BTreeMap, BTreeSet};

use super::Program;
use crate::driver::CheckedProject;
use crate::resolver::NodeKey;
use crate::safety::DropState;

/// A local: its file, its function's byte range, and the node that
/// declares it. Two bindings of one name are two locals.
type Local = (String, u32, u32, NodeKey);

/// A named local the two passes found in different states. A failure's
/// message reads its fields, through `Debug`.
#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct Disagreement {
    pub(crate) name: String,
    /// The function that declares it: `path:start_byte`.
    pub(crate) function: String,
    pub(crate) ownership: BTreeSet<DropState>,
    pub(crate) elaboration: BTreeSet<DropState>,
}

/// Whether the local is whole at some drop, and whether it isn't at some
/// drop. The passes name the parts of a value differently (a spread moves
/// the whole value for one and the fields it takes for the other; a value
/// taken out of a box is a part for one and the box for the other), so
/// `Partial` and `Moved` compare as the same.
fn summary(states: &BTreeSet<DropState>) -> (bool, bool) {
    (
        states.contains(&DropState::Whole),
        states.iter().any(|state| *state != DropState::Whole),
    )
}

/// Each named local the two passes disagree on; empty when they agree.
///
/// A local is compared when both passes drop it: one of a type with no
/// destructor has no drop in the IR, and a function nothing calls is not
/// lowered. Each local's states are those at all its drops in all the
/// instantiations of its function.
pub(crate) fn drop_disagreements(checked: &CheckedProject, program: &Program) -> Vec<Disagreement> {
    let mut lowered: BTreeMap<Local, (BTreeSet<DropState>, bool, bool)> = BTreeMap::new();
    let mut names: BTreeMap<Local, &str> = BTreeMap::new();
    let mut functions: BTreeMap<&str, BTreeSet<(u32, u32)>> = BTreeMap::new();
    for drop in &program.local_drops {
        let range = &drop.function;
        functions
            .entry(&range.path)
            .or_default()
            .insert((range.start_byte, range.end_byte));
        for declaration in &drop.declarations {
            let local = (
                range.path.clone(),
                range.start_byte,
                range.end_byte,
                *declaration,
            );
            names.insert(local.clone(), &drop.name);
            let entry = lowered.entry(local).or_default();
            entry.0.insert(drop.state);
            entry.1 |= drop.generic;
            entry.2 |= drop.called_once;
        }
    }
    let lookups = crate::ownership::Lookups::new(&checked.resolved, &checked.analysis.types);
    let safety = crate::ownership::analyze_safety(&lookups);
    let mut owned: BTreeMap<Local, BTreeSet<DropState>> = BTreeMap::new();
    for drop in &safety.local_drops {
        let (path, at) = &drop.declared_at;
        // The innermost lowered function that declares it: a lambda's
        // locals are the lambda's.
        let Some((start, end)) = functions.get(path.as_str()).and_then(|ranges| {
            ranges
                .iter()
                .filter(|(start, end)| start <= at && at < end)
                .min_by_key(|(start, end)| end - start)
        }) else {
            continue;
        };
        owned
            .entry((path.clone(), *start, *end, drop.declaration))
            .or_default()
            .insert(drop.state);
    }
    let mut differences = Vec::new();
    for (local, (elaboration, generic, called_once)) in &lowered {
        let Some(ownership) = owned.get(local) else {
            continue;
        };
        let (graph, ir) = (summary(ownership), summary(elaboration));
        // Generic code is checked once and lowered for each instantiation.
        // A move of a `T` is a copy where `T` is `i32`, so there the IR
        // may find whole what the ownership pass found moved, never the
        // reverse, unless a call there consumed a closure called once.
        let agree = if *generic {
            !ir.1 || graph.1 || *called_once
        } else {
            graph == ir
        };
        if !agree {
            differences.push(Disagreement {
                name: names.get(local).copied().unwrap_or_default().to_owned(),
                function: format!("{}:{}", local.0, local.1),
                ownership: ownership.clone(),
                elaboration: elaboration.clone(),
            });
        }
    }
    differences
}

/// [`drop_disagreements`] of the project at `root`, entered at `main`.
/// `None` when the project has errors or can't be lowered: there is
/// nothing to compare.
pub(crate) fn project_drop_disagreements(root: &std::path::Path) -> Option<Vec<Disagreement>> {
    let loaded = crate::project::load_project(root).ok()?;
    crate::driver::on_large_stack(move || {
        let checked = crate::driver::check_project(loaded);
        let has_errors = checked
            .analysis
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error);
        if has_errors {
            return None;
        }
        let program = super::lower(&checked, "main").ok()?;
        Some(drop_disagreements(&checked, &program))
    })
}
