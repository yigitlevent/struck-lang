//! `refactor.rename`: renames a type, trait, function or value across the
//! project's `.srd` and `.sr` files and writes the result.
//!
//! The edits come from the checker's own records: the declaration, every
//! reference resolved to the symbol and every `import` of it. The renamed
//! project is then checked again; a rename that makes any name resolve
//! differently, or adds a diagnostic, is refused before anything is written.

use super::*;
use crate::diagnostic::TextEdit;
use crate::lexer::{lex, TokenKind};
use crate::resolver::{ReferenceTarget, ResolvedProject};
use crate::sai::helpers::internal_error;
use crate::semantic::SemanticSymbolKind;

pub(crate) fn refactor_rename(
    session: &Session,
    params: RenameParams,
) -> Result<RenameResult, SaiCallError> {
    let project_root = session.root();
    super::handlers::check_requested_root(project_root, params.project_root.as_deref())?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        if !params.dry_run {
            return Err(SaiCallError::InvalidParams(
                "`sources` needs `dry_run`: a rename writes files only from the disk's text"
                    .to_owned(),
            ));
        }
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) = session.check(project, params.expected_snapshot.as_deref())?;
    let symbol = &params.symbol;
    let refuse =
        |code: &str, details: Value| Err(SaiCallError::Operation(SaiError::new(code, details)));
    if !super::helpers::module_exists(&checked.model, &symbol.module) {
        return refuse("module.not_found", json!({ "module": symbol.module }));
    }
    let kind = match symbol.kind {
        SemanticSymbolKind::Type => SymbolKind::Type,
        SemanticSymbolKind::Trait => SymbolKind::Trait,
        SemanticSymbolKind::Function => SymbolKind::Function,
        SemanticSymbolKind::Value => SymbolKind::Value,
        SemanticSymbolKind::Method | SemanticSymbolKind::Variant => {
            return refuse(
                "rename.unsupported",
                json!({ "symbol": symbol, "reason": "only types, traits, functions and values can be renamed" }),
            );
        }
    };
    let key = SymbolKey {
        module: symbol.module.split(':').map(str::to_owned).collect(),
        name: symbol.name.clone(),
        kind,
    };
    let Some(declaration) = checked
        .resolved
        .symbols
        .iter()
        .find(|candidate| candidate.key == key)
        .map(|found| found.declaration.clone())
    else {
        return refuse(
            "symbol.not_found",
            json!({ "module": symbol.module, "name": symbol.name }),
        );
    };
    let in_project = |path: &str| {
        checked
            .project
            .modules
            .iter()
            .any(|module| module.source_path == path)
    };
    let Some(declaration) = declaration.filter(|range| in_project(&range.path)) else {
        return refuse(
            "rename.unsupported",
            json!({ "symbol": symbol, "reason": "the symbol is not declared in this project" }),
        );
    };
    // An `extern` item is matched to its function by name, and its C symbol
    // defaults to that name, so renaming it would change what is linked.
    if checked
        .model
        .extern_items
        .iter()
        .any(|item| item.module == symbol.module && item.name == symbol.name)
    {
        return refuse(
            "rename.unsupported",
            json!({ "symbol": symbol, "reason": "an `extern` item gives the symbol its C name" }),
        );
    }
    let new_name = params.new_name.as_str();
    if let Some(reason) = invalid_name(new_name) {
        return refuse(
            "rename.invalid_name",
            json!({ "new_name": new_name, "reason": reason }),
        );
    }
    if let Some(reason) = checked
        .model
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.starts_with(['P', 'R']))
        .map(|diagnostic| format!("the project has a {} error to fix first", diagnostic.code))
    {
        return refuse(
            "rename.unsupported",
            json!({ "symbol": symbol, "reason": reason }),
        );
    }
    let renaming = Renaming {
        key: &key,
        new_name,
    };
    if new_name == symbol.name {
        return Ok(RenameResult {
            edits: Vec::new(),
            meta: no_more(session.meta_snapshot(&snapshot)),
            snapshot,
        });
    }
    if let Some(existing) = checked.resolved.symbols.iter().find(|other| {
        other.key.name == new_name
            && renaming.same_namespace(other.key.kind)
            && (other.key.module == key.module || renaming.is_type())
    }) {
        return refuse(
            "rename.collision",
            json!({ "symbol": symbol, "new_name": new_name, "range": existing.declaration }),
        );
    }

    let edits = renaming.edits(&checked.resolved, &declaration);
    let mut renamed = checked.project.clone();
    let mut changed = BTreeMap::new();
    for module in &mut renamed.modules {
        let mut text = module.source.text().to_owned();
        let mut touched = false;
        for edit in edits
            .iter()
            .rev()
            .filter(|edit| edit.range.path == module.source_path)
        {
            text.replace_range(
                edit.range.start_byte as usize..edit.range.end_byte as usize,
                &edit.replacement,
            );
            touched = true;
        }
        if touched {
            *module = ModuleSource::new(&module.source_path, text.clone())
                .map_err(|error| SaiCallError::Operation(super::helpers::project_error(error)))?;
            changed.insert(module.source_path.clone(), text);
        }
    }
    let (after, snapshot) = session.check_unrecorded(renamed, None)?;

    // Every name must resolve as before, with the symbol under its new name.
    let before = targets(&checked.resolved, |target| renaming.map(target));
    let now = targets(&after.resolved, Clone::clone);
    if let Some(node) = before
        .iter()
        .chain(&now)
        .map(|(node, _)| node)
        .find(|node| before.get(node) != now.get(node))
    {
        let range = checked
            .resolved
            .references
            .iter()
            .chain(&after.resolved.references)
            .find(|reference| reference.node == *node)
            .map(|reference| reference.range.clone());
        return refuse(
            "rename.shadowed",
            json!({ "symbol": symbol, "new_name": new_name, "range": range }),
        );
    }
    // A new diagnostic is a clash the checks above don't see, such as an
    // import that now has the name of the importing module's own symbol.
    let mut counts = BTreeMap::<&str, isize>::new();
    for diagnostic in &checked.model.diagnostics {
        *counts.entry(diagnostic.code.as_str()).or_default() += 1;
    }
    for diagnostic in &after.model.diagnostics {
        let count = counts.entry(diagnostic.code.as_str()).or_default();
        *count -= 1;
        if *count < 0 {
            return refuse(
                "rename.collision",
                json!({ "symbol": symbol, "new_name": new_name, "range": diagnostic.primary }),
            );
        }
    }

    if params.dry_run {
        return Ok(RenameResult {
            edits,
            meta: no_more(session.meta_snapshot(&snapshot)),
            snapshot,
        });
    }
    for (path, text) in &changed {
        fs::write(project_root.join(path), text).map_err(|_| {
            SaiCallError::Operation(SaiError::new(
                "io.failure",
                json!({ "operation": "write source", "path": path }),
            ))
        })?;
    }
    session.remember(&snapshot, &after.model.diagnostics);
    let result = RenameResult {
        edits,
        meta: no_more(session.meta_snapshot(&snapshot)),
        snapshot,
    };
    // Round-trip through JSON so the result has the shape a client decodes.
    serde_json::to_value(&result)
        .and_then(serde_json::from_value)
        .map_err(internal_error)
}

/// The `meta` of a result that is never paged.
fn no_more(snapshot: Option<String>) -> ResultMeta {
    ResultMeta {
        truncated: false,
        continuation: None,
        snapshot,
    }
}

/// Why `name` can't be a Struck name, if it can't.
pub(crate) fn invalid_name(name: &str) -> Option<&'static str> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Some("the name is empty");
    };
    // A leading `_` is the wildcard or a lint (L0013), not a plain name.
    if !first.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Some("the name is not an identifier");
    }
    if crate::lexer::is_reserved_word(name) {
        return Some("the name is a reserved word");
    }
    None
}

/// Each reference's target, keyed by the node that makes it. A local is
/// compared by its declaring node only, since its range moves with edits.
fn targets(
    project: &ResolvedProject,
    map: impl Fn(&ReferenceTarget) -> ReferenceTarget,
) -> BTreeMap<crate::resolver::NodeKey, String> {
    project
        .references
        .iter()
        .map(|reference| {
            let target = match map(&reference.target) {
                ReferenceTarget::Global(key) => format!("{key:?}"),
                ReferenceTarget::Local { node, .. } => format!("local {node:?}"),
                ReferenceTarget::GlobalVariant(ty, variant) => format!("variant {ty}.{variant}"),
            };
            (reference.node, target)
        })
        .collect()
}

/// Where each type a method body copied from its `.srd` signature is
/// written (06 §15.06 "Signatures in `.srd`, bodies in `.sr`"): the
/// signature's own types are resolved only through these copies, so a
/// rename edits the `.srd` text they stand for.
fn copied_types(
    project: &ResolvedProject,
) -> BTreeMap<crate::resolver::NodeKey, crate::source::SourceRange> {
    let mut copies = BTreeMap::new();
    for module in &project.modules {
        let functions = module
            .ast
            .declarations
            .iter()
            .flat_map(|item| match &item.kind {
                crate::ast::DeclarationKind::Function(function) => std::slice::from_ref(function),
                crate::ast::DeclarationKind::Impl(block) => block.methods.as_slice(),
                _ => &[],
            });
        for function in functions {
            let Some(site) = function.signature.as_ref().filter(|site| !site.derived) else {
                continue;
            };
            let Some(schema) = project
                .modules
                .iter()
                .find(|schema| schema.source_path == site.path)
            else {
                continue;
            };
            for (node, span) in &site.copied_types {
                copies.insert(module.key(*node), schema.source.range(*span));
            }
        }
    }
    copies
}

struct Renaming<'a> {
    key: &'a SymbolKey,
    new_name: &'a str,
}

impl Renaming<'_> {
    fn is_type(&self) -> bool {
        matches!(self.key.kind, SymbolKind::Type | SymbolKind::Trait)
    }

    fn same_namespace(&self, kind: SymbolKind) -> bool {
        if self.is_type() {
            matches!(kind, SymbolKind::Type | SymbolKind::Trait)
        } else {
            matches!(kind, SymbolKind::Function | SymbolKind::Value)
        }
    }

    /// The name a member of the renamed type has (`Point.len` for `Point`),
    /// after the type's own name.
    fn member<'n>(&self, name: &'n str) -> Option<&'n str> {
        self.is_type()
            .then(|| name.strip_prefix(self.key.name.as_str())?.strip_prefix('.'))
            .flatten()
    }

    /// Whether a reference to `target` is written with the symbol's name.
    fn names_it(&self, target: &ReferenceTarget) -> bool {
        match target {
            ReferenceTarget::Global(key) => {
                key == self.key
                    || (key.module == self.key.module && self.member(&key.name).is_some())
            }
            ReferenceTarget::GlobalVariant(ty, _) => self.is_type() && *ty == self.key.name,
            ReferenceTarget::Local { .. } => false,
        }
    }

    /// `target` as it reads after the rename.
    fn map(&self, target: &ReferenceTarget) -> ReferenceTarget {
        match target {
            ReferenceTarget::Global(key) if key == self.key => ReferenceTarget::Global(SymbolKey {
                name: self.new_name.to_owned(),
                ..key.clone()
            }),
            ReferenceTarget::Global(key) if key.module == self.key.module => {
                match self.member(&key.name) {
                    Some(member) => ReferenceTarget::Global(SymbolKey {
                        name: SymbolKey::member_name(self.new_name, member),
                        ..key.clone()
                    }),
                    None => target.clone(),
                }
            }
            ReferenceTarget::GlobalVariant(ty, variant) if self.names_it(target) => {
                let _ = ty;
                ReferenceTarget::GlobalVariant(self.new_name.to_owned(), variant.clone())
            }
            _ => target.clone(),
        }
    }

    /// One edit per place the name is written: the declaration, each
    /// reference and each `import` item, sorted by file and position.
    fn edits(
        &self,
        project: &ResolvedProject,
        declaration: &crate::source::SourceRange,
    ) -> Vec<TextEdit> {
        let copies = copied_types(project);
        let mut ranges = vec![declaration.clone()];
        ranges.extend(
            project
                .references
                .iter()
                .filter(|reference| self.names_it(&reference.target))
                .map(|reference| {
                    copies
                        .get(&reference.node)
                        .unwrap_or(&reference.range)
                        .clone()
                }),
        );
        for module in &project.modules {
            for item in &module.ast.declarations {
                let crate::ast::DeclarationKind::Import(import) = &item.kind else {
                    continue;
                };
                if import.module != self.key.module {
                    continue;
                }
                ranges.extend(
                    import
                        .items
                        .iter()
                        .filter(|imported| imported.name == self.key.name)
                        .map(|imported| module.source.range(imported.span)),
                );
            }
        }
        let mut edits = Vec::new();
        for module in &project.modules {
            let tokens = lex(&module.source).tokens;
            for range in ranges
                .iter()
                .filter(|range| range.path == module.source_path)
            {
                // The first identifier in the range that spells the name:
                // the name after `type` or `let`, the head of a path.
                let Some(token) = tokens.iter().find(|token| {
                    token.kind == TokenKind::Identifier
                        && token.span.start >= range.start_byte
                        && token.span.end <= range.end_byte
                        && module.source.slice(token.span) == Some(self.key.name.as_str())
                }) else {
                    continue;
                };
                let edit = TextEdit {
                    range: module.source.range(token.span),
                    replacement: self.new_name.to_owned(),
                };
                if !edits.contains(&edit) {
                    edits.push(edit);
                }
            }
        }
        edits.sort_by(|left, right| {
            (&left.range.path, left.range.start_byte)
                .cmp(&(&right.range.path, right.range.start_byte))
        });
        edits
    }
}
