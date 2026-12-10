//! `test` used as a name (P0025), and where a test may be declared (05 §13.08).

use std::collections::BTreeMap;

use super::{ReferenceTarget, ResolvedProject, SymbolKey};
use crate::ast::DeclarationKind;
use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::source::SourceRange;

/// What one `test` name stands for: a local, by its declaring node, or a
/// module-level symbol.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Binding {
    Local(super::NodeKey),
    Global(SymbolKey),
}

/// Gives each P0025 the repair that renames its binding with every use the
/// resolver followed, to `check` or the first free `checkN`. An exported
/// binding may be used by other packages, so its repair renames the
/// declaration alone and is only suggested.
pub(super) fn add_rename_repairs(output: &mut ResolvedProject) {
    let reported: Vec<SourceRange> = output
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "P0025")
        .map(|diagnostic| diagnostic.primary.clone())
        .collect();
    if reported.is_empty() {
        return;
    }
    let within = |outer: &SourceRange, inner: &SourceRange| {
        outer.path == inner.path
            && outer.start_byte <= inner.start_byte
            && inner.end_byte <= outer.end_byte
    };
    let mut bindings: BTreeMap<Binding, Vec<SourceRange>> = BTreeMap::new();
    let mut exported = BTreeMap::new();
    for range in &reported {
        let binding = output
            .references
            .iter()
            .find(|reference| reference.range == *range)
            .and_then(|reference| match &reference.target {
                ReferenceTarget::Local { node, .. } => Some(Binding::Local(*node)),
                ReferenceTarget::Global(key) => Some(Binding::Global(key.clone())),
                ReferenceTarget::GlobalVariant(..) => None,
            })
            .or_else(|| {
                output
                    .locals
                    .iter()
                    .find(|local| local.name == "test" && within(&local.declaration, range))
                    .map(|local| Binding::Local(local.node))
            })
            .or_else(|| {
                output.symbols.iter().find_map(|symbol| {
                    let declared = symbol.declaration.as_ref()?;
                    (symbol.key.name == "test" && within(declared, range)).then(|| {
                        exported.insert(symbol.key.clone(), symbol.exported);
                        Binding::Global(symbol.key.clone())
                    })
                })
            });
        if let Some(binding) = binding {
            bindings.entry(binding).or_default().push(range.clone());
        }
    }
    let taken: Vec<&str> = output
        .symbols
        .iter()
        .map(|symbol| symbol.key.name.as_str())
        .collect();
    let mut repairs: BTreeMap<(String, u32), Repair> = BTreeMap::new();
    for (binding, mut ranges) in bindings {
        ranges.sort_by_key(|range| (range.path.clone(), range.start_byte));
        let declaration_only = match &binding {
            Binding::Global(key) => exported.get(key).copied().unwrap_or(false),
            Binding::Local(_) => false,
        };
        let name = free_name(output, &ranges, &taken);
        let edits: Vec<TextEdit> = if declaration_only {
            ranges[..1].to_vec()
        } else {
            ranges.clone()
        }
        .into_iter()
        .map(|range| TextEdit {
            range,
            replacement: name.clone(),
        })
        .collect();
        let repair = Repair {
            label: format!("rename `test` to `{name}`"),
            certainty: if declaration_only {
                RepairCertainty::Suggested
            } else {
                RepairCertainty::Proven
            },
            edits,
        };
        for range in ranges {
            repairs.insert((range.path, range.start_byte), repair.clone());
        }
    }
    for diagnostic in &mut output.diagnostics {
        if diagnostic.code == "P0025" {
            let at = (
                diagnostic.primary.path.clone(),
                diagnostic.primary.start_byte,
            );
            if let Some(repair) = repairs.get(&at) {
                diagnostic.repairs.push(repair.clone());
            }
        }
    }
}

/// `check`, or `check2`, `check3`, …: the first that no file the renamed
/// name appears in uses as a word, and that no symbol has.
fn free_name(output: &ResolvedProject, ranges: &[SourceRange], taken: &[&str]) -> String {
    let texts: Vec<&str> = output
        .modules
        .iter()
        .filter(|module| ranges.iter().any(|range| range.path == module.source_path))
        .map(|module| module.source.text())
        .collect();
    (1..)
        .map(|n| {
            if n == 1 {
                "check".to_owned()
            } else {
                format!("check{n}")
            }
        })
        .find(|name| {
            !taken.contains(&name.as_str()) && !texts.iter().any(|text| uses_word(text, name))
        })
        .expect("some `checkN` is free")
}

fn uses_word(text: &str, word: &str) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].ends_with(is_name) && !text[at + word.len()..].starts_with(is_name)
    })
}

/// A test is declared only under `tests/` (R0025), and nothing there is
/// exported (R0026): no build holds a test file.
pub(super) fn check_test_placement(output: &ResolvedProject, diagnostics: &mut Vec<Diagnostic>) {
    for module in &output.modules {
        if module.source_path.starts_with("tests/") {
            for declaration in module.ast.declarations.iter().filter(|d| d.exported) {
                let text = module.source.text();
                let start = declaration.span.start as usize;
                let at = text[start..].find("export").map_or(start, |at| start + at);
                diagnostics.push(Diagnostic::error(
                    "R0026",
                    "nothing in a test file is exported; a build never holds it",
                    module.source.range(crate::source::Span {
                        start: at as u32,
                        end: (at + "export".len()) as u32,
                    }),
                ));
            }
            continue;
        }
        for declaration in &module.ast.declarations {
            let DeclarationKind::Function(function) = &declaration.kind else {
                continue;
            };
            if let Some((name, span)) = &function.test {
                diagnostics.push(Diagnostic::error(
                    "R0025",
                    format!(
                        "test \"{name}\" is outside `tests/`; tests live in `tests/**/*.tests.sr`"
                    ),
                    module.source.range(crate::source::Span {
                        start: declaration.span.start,
                        end: span.end,
                    }),
                ));
            }
        }
    }
}
