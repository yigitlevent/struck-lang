//! Names in the wrong case (R0031, 06 §15.03 "Naming"): types, variants,
//! traits and type parameters are PascalCase; a module-level immutable
//! variable is SCREAMING_SNAKE_CASE; functions, other values, fields and
//! parameters are camelCase. Names in `extern` blocks are the C symbol and
//! are exempt (04 §12.05).

use std::collections::BTreeMap;

use super::{NodeKey, ReferenceTarget, ResolvedModule, ResolvedProject, SymbolKey, SymbolKind};
use crate::ast::{
    DeclarationKind, ExternDirection, ExternItem, Function, TypeDefinition, TypeParameter,
    VariantForm,
};
use crate::diagnostic::{Diagnostic, Repair, RepairCertainty, TextEdit};
use crate::project::PRELUDE_MODULE;
use crate::source::{SourceRange, Span};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Case {
    Pascal,
    Camel,
    Screaming,
}

/// What a declared name stands for, when the resolver follows every use of
/// it: a module-level symbol or a local, by its declaring node.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Binding {
    Global(SymbolKey),
    Local(NodeKey),
}

impl Case {
    fn holds(self, name: &str) -> bool {
        match self {
            Case::Pascal => {
                name.starts_with(|c: char| c.is_ascii_uppercase()) && !name.contains('_')
            }
            Case::Camel => {
                // A leading `_` marks a name kept unused.
                let rest = name.trim_start_matches('_');
                rest.is_empty()
                    || (!rest.starts_with(|c: char| c.is_ascii_uppercase()) && !rest.contains('_'))
            }
            Case::Screaming => {
                let rest = name.trim_start_matches('_');
                rest.starts_with(|c: char| c.is_ascii_uppercase())
                    && !rest.contains(|c: char| c.is_ascii_lowercase())
                    && !rest.contains("__")
                    && !rest.ends_with('_')
            }
        }
    }

    /// `name` in this case: its `_`-separated words joined, each after the
    /// first capitalized (camelCase) or every one (PascalCase).
    pub(super) fn apply(self, name: &str) -> String {
        if self == Case::Screaming {
            return screaming(name);
        }
        let leading = &name[..name.len() - name.trim_start_matches('_').len()];
        let mut out = if self == Case::Camel {
            leading.to_owned()
        } else {
            String::new()
        };
        // `LEFT_PAREN` is two words, not two acronyms.
        let screaming = !name.contains(|c: char| c.is_ascii_lowercase());
        let lowered = name.to_ascii_lowercase();
        let source = if screaming { lowered.as_str() } else { name };
        let words = source.split('_').filter(|word| !word.is_empty());
        for (index, word) in words.enumerate() {
            let mut chars = word.chars();
            let Some(first) = chars.next() else { continue };
            if index == 0 && self == Case::Camel {
                // `HTTPServer` → `httpServer`: lower the run of capitals but
                // the one that starts the next word.
                let upper: Vec<char> = word.chars().collect();
                let run = upper.iter().take_while(|c| c.is_ascii_uppercase()).count();
                let lowered = if run > 1 && run < upper.len() {
                    run - 1
                } else {
                    run.max(1)
                };
                out.extend(upper[..lowered].iter().map(char::to_ascii_lowercase));
                out.extend(&upper[lowered..]);
            } else {
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
            }
        }
        out
    }

    fn describe(self) -> &'static str {
        match self {
            Case::Pascal => "PascalCase",
            Case::Camel => "camelCase",
            Case::Screaming => "SCREAMING_SNAKE_CASE",
        }
    }
}

/// One declared name: what it is, its case, and where its name is written.
pub(super) struct Declared {
    name: String,
    what: &'static str,
    case: Case,
    range: SourceRange,
    binding: Option<Binding>,
}

/// Reports R0031 at each name of the project's own modules in the wrong
/// case. The repair renames the declaration with every use the resolver
/// followed, and is proven when nothing else is named so in the files it
/// touches. Other packages may use an exported name, so its repair is
/// suggested. For a name whose uses the type checker finds (a field, a
/// method, a variant, a type parameter) it renames the declaration alone and
/// is suggested.
pub(super) fn check_name_case(output: &ResolvedProject, diagnostics: &mut Vec<Diagnostic>) {
    let found = wrong_case_names(output);
    let mut declarations: BTreeMap<&Binding, Vec<SourceRange>> = BTreeMap::new();
    for declared in &found {
        if let Some(binding) = &declared.binding {
            declarations
                .entry(binding)
                .or_default()
                .push(declared.range.clone());
        }
    }
    for declared in &found {
        let fixed = declared.case.apply(&declared.name);
        let mut diagnostic = Diagnostic::error(
            "R0031",
            format!(
                "{} `{}` is not {}: write `{fixed}`",
                declared.what,
                declared.name,
                declared.case.describe()
            ),
            declared.range.clone(),
        );
        let uses = declared
            .binding
            .as_ref()
            .map(|binding| uses_of(output, binding, &declared.name, &declarations[binding]))
            .filter(|uses| is_free(output, uses, &fixed));
        let proven = uses.is_some()
            && !declared
                .binding
                .as_ref()
                .is_some_and(|binding| exported(output, binding));
        let ranges = uses.unwrap_or_else(|| vec![declared.range.clone()]);
        diagnostic.repairs.push(Repair {
            label: format!("rename `{}` to `{fixed}`", declared.name),
            certainty: if proven {
                RepairCertainty::Proven
            } else {
                RepairCertainty::Suggested
            },
            edits: ranges
                .into_iter()
                .map(|range| TextEdit {
                    range,
                    replacement: fixed.clone(),
                })
                .collect(),
        });
        diagnostics.push(diagnostic);
    }
}

fn exported(output: &ResolvedProject, binding: &Binding) -> bool {
    let Binding::Global(key) = binding else {
        return false;
    };
    output
        .symbols
        .iter()
        .any(|symbol| symbol.key == *key && symbol.exported)
}

/// The declarations of `binding`, each reference to it and each `import`
/// item that names it, sorted and without repeats.
fn uses_of(
    output: &ResolvedProject,
    binding: &Binding,
    name: &str,
    declarations: &[SourceRange],
) -> Vec<SourceRange> {
    let mut ranges = declarations.to_vec();
    for reference in &output.references {
        let refers = match (&reference.target, binding) {
            (ReferenceTarget::Global(key), Binding::Global(wanted)) => key == wanted,
            (ReferenceTarget::Local { node, .. }, Binding::Local(wanted)) => node == wanted,
            _ => false,
        };
        if refers {
            ranges.extend(word_in(output, &reference.range, name, true));
        }
    }
    if let Binding::Global(key) = binding {
        for module in &output.modules {
            for declaration in &module.ast.declarations {
                let DeclarationKind::Import(import) = &declaration.kind else {
                    continue;
                };
                if import.module != key.module {
                    continue;
                }
                for item in import.items.iter().filter(|item| item.name == name) {
                    let range = module.source.range(item.span);
                    ranges.extend(word_in(output, &range, name, false));
                }
            }
        }
    }
    ranges.sort_by_key(|range| (range.path.clone(), range.start_byte));
    ranges.dedup_by_key(|range| (range.path.clone(), range.start_byte));
    ranges
}

/// The range of the word `name` within `range`: its last occurrence for a
/// reference (`geo.Point`), its first for an import item (`Point as P`).
fn word_in(
    output: &ResolvedProject,
    range: &SourceRange,
    name: &str,
    last: bool,
) -> Option<SourceRange> {
    let module = output
        .modules
        .iter()
        .find(|module| module.source_path == range.path)?;
    let span = Span {
        start: range.start_byte,
        end: range.end_byte,
    };
    let text = module.source.text();
    let found = words(text, name, span);
    let at = if last { found.last() } else { found.first() }?;
    Some(module.source.range(*at))
}

/// No symbol is named `fixed`, and no file the rename touches uses it as a
/// word, so the renamed binding takes no other name's place.
fn is_free(output: &ResolvedProject, uses: &[SourceRange], fixed: &str) -> bool {
    !output.symbols.iter().any(|symbol| symbol.key.name == fixed)
        && !output
            .modules
            .iter()
            .filter(|module| uses.iter().any(|range| range.path == module.source_path))
            .any(|module| {
                let text = module.source.text();
                let all = Span {
                    start: 0,
                    end: text.len() as u32,
                };
                !words(text, fixed, all).is_empty()
            })
}

pub(super) fn wrong_case_names(output: &ResolvedProject) -> Vec<Declared> {
    let mut found = Vec::new();
    // The prelude declares the primitive types, which are lowercase.
    for module in &output.modules {
        if module.module_path == [PRELUDE_MODULE] {
            continue;
        }
        let key = |name: &str, kind| {
            Some(Binding::Global(SymbolKey {
                module: module.module_path.clone(),
                name: name.to_owned(),
                kind,
            }))
        };
        let mut names = Names {
            module,
            found: &mut found,
            c_names: c_names(module),
        };
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Type(ty) => {
                    let binding = key(&ty.name, SymbolKind::Type);
                    names.add(&ty.name, "type", Case::Pascal, ty.span, binding);
                    names.type_parameters(&ty.type_parameters);
                    let fields = match &ty.definition {
                        TypeDefinition::Record(fields) | TypeDefinition::Schema(fields) => {
                            fields.iter().collect()
                        }
                        TypeDefinition::Union(variants) => {
                            let mut fields = Vec::new();
                            for variant in variants {
                                if variant.form == VariantForm::Named {
                                    names.add(
                                        &variant.name,
                                        "variant",
                                        Case::Pascal,
                                        variant.span,
                                        None,
                                    );
                                }
                                fields.extend(variant.fields.iter().flatten());
                            }
                            fields
                        }
                        TypeDefinition::Nominal(_) | TypeDefinition::Alias(_) => Vec::new(),
                    };
                    for field in fields {
                        names.add(&field.name, "field", Case::Camel, field.span, None);
                    }
                }
                DeclarationKind::Function(function) => {
                    let binding = key(&function.name, SymbolKind::Function);
                    names.function(function, "function", binding);
                }
                DeclarationKind::Binding(binding) => {
                    // A module-level variable that can't change is a
                    // constant: SCREAMING_SNAKE_CASE.
                    let case = if binding.mutable {
                        Case::Camel
                    } else {
                        Case::Screaming
                    };
                    let symbol = key(&binding.name, SymbolKind::Value);
                    names.add(&binding.name, "variable", case, binding.span, symbol);
                }
                DeclarationKind::Impl(block) => {
                    if block.section {
                        continue;
                    }
                    names.type_parameters(&block.type_parameters);
                    for method in &block.methods {
                        names.function(method, "method", None);
                    }
                }
                DeclarationKind::Trait(declared) => {
                    let binding = key(&declared.name, SymbolKind::Trait);
                    names.add(
                        &declared.name,
                        "trait",
                        Case::Pascal,
                        declared.span,
                        binding,
                    );
                    names.type_parameters(&declared.type_parameters);
                    for associated in &declared.associated_types {
                        names.add(
                            &associated.name,
                            "associated type",
                            Case::Pascal,
                            associated.span,
                            None,
                        );
                    }
                    for method in &declared.methods {
                        names.function(method, "method", None);
                    }
                }
                DeclarationKind::Import(_) | DeclarationKind::Extern(_) => {}
            }
        }
    }
    for local in &output.locals {
        if local.name == "this" || Case::Camel.holds(&local.name) {
            continue;
        }
        let Some(module) = output.modules.iter().find(|module| {
            module.source_path == local.declaration.path && module.module_path != [PRELUDE_MODULE]
        }) else {
            continue;
        };
        let span = Span {
            start: local.declaration.start_byte,
            end: local.declaration.end_byte,
        };
        found.push(Declared {
            name: local.name.clone(),
            what: "local",
            case: Case::Camel,
            range: module.source.range(name_span(module, &local.name, span)),
            binding: Some(Binding::Local(local.node)),
        });
    }
    found
}

struct Names<'a> {
    module: &'a ResolvedModule,
    found: &'a mut Vec<Declared>,
    /// The declarations an `extern` block exports under their own name:
    /// that name is the C symbol (04 §12.05).
    c_names: Vec<&'a str>,
}

fn c_names(module: &ResolvedModule) -> Vec<&str> {
    let mut names = Vec::new();
    for declaration in &module.ast.declarations {
        let DeclarationKind::Extern(block) = &declaration.kind else {
            continue;
        };
        for item in &block.items {
            let (direction, name, link_name) = match item {
                ExternItem::Function(function) => {
                    (function.direction, &function.name, &function.link_name)
                }
                ExternItem::Data(data) => (data.direction, &data.name, &data.link_name),
            };
            if direction == ExternDirection::Export && link_name.is_none() {
                names.push(name.as_str());
            }
        }
    }
    names
}

impl Names<'_> {
    fn add(
        &mut self,
        name: &str,
        what: &'static str,
        case: Case,
        span: Span,
        binding: Option<Binding>,
    ) {
        if case.holds(name) || name.contains('#') || self.c_names.contains(&name) {
            return;
        }
        let range = self.module.source.range(name_span(self.module, name, span));
        self.found.push(Declared {
            name: name.to_owned(),
            what,
            case,
            range,
            binding,
        });
    }

    fn type_parameters(&mut self, parameters: &[TypeParameter]) {
        for parameter in parameters {
            self.add(
                &parameter.name,
                "type parameter",
                Case::Pascal,
                parameter.span,
                None,
            );
        }
    }

    /// A function's name and type parameters; its parameters are locals.
    fn function(&mut self, function: &Function, what: &'static str, binding: Option<Binding>) {
        if function.test.is_none() {
            self.add(&function.name, what, Case::Camel, function.span, binding);
        }
        self.type_parameters(&function.type_parameters);
    }
}

/// The span of the first word `name` within `span`, or `span` when the text
/// doesn't hold it.
fn name_span(module: &ResolvedModule, name: &str, span: Span) -> Span {
    words(module.source.text(), name, span)
        .first()
        .copied()
        .unwrap_or(span)
}

/// Each place in `span` where `name` is a whole word.
fn words(text: &str, name: &str, span: Span) -> Vec<Span> {
    let (start, end) = (span.start as usize, (span.end as usize).min(text.len()));
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text[start..end]
        .match_indices(name)
        .map(move |(at, _)| start + at)
        .filter(move |&at| {
            !text[..at].ends_with(is_name) && !text[at + name.len()..].starts_with(is_name)
        })
        .map(move |at| Span {
            start: at as u32,
            end: (at + name.len()) as u32,
        })
        .collect()
}

/// `name` in SCREAMING_SNAKE_CASE: a `_` before each capital that starts a
/// word (`maxSize` → `MAX_SIZE`, `HTTPServer` → `HTTP_SERVER`).
fn screaming(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, &c) in chars.iter().enumerate() {
        let previous = index.checked_sub(1).map(|at| chars[at]);
        let next = chars.get(index + 1);
        let starts_word = c.is_ascii_uppercase()
            && previous.is_some_and(|p| {
                p.is_ascii_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_ascii_uppercase() && next.is_some_and(char::is_ascii_lowercase))
            });
        if starts_word && !out.ends_with('_') {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}
