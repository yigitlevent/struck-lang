//! `signature.change`: changes a function's or method's parameters, then
//! rewrites its `.srd` signature, its `.sr` definition and every call of it,
//! and writes the result (04 §11.03.25).

use std::collections::BTreeSet;

use super::at::{Finder, SymbolAtKind};
use super::graph::{enclosing_declarations, project_sites, EdgeKind, GraphNode};
use super::*;
use crate::ast::{
    walk_expression, BinaryOperator, DeclarationKind, Expression, ExpressionKind, Function,
    ParameterMode, Visitor,
};
use crate::diagnostic::{Severity, TextEdit};
use crate::driver::CheckedProject;
use crate::project::ModuleKind;
use crate::resolver::{ReferenceTarget, ResolvedModule};
use crate::semantic::SemanticSymbolKind;
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureChangeParams {
    /// A function or method declared in the project.
    pub symbol: SymbolRef,
    /// The new parameter list, after the receiver.
    pub parameters: Vec<ParameterChange>,
    /// Return the edits without writing them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// Text that replaces files on disk, as in `code.check`; only with
    /// `dry_run`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Must equal the session root when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

/// One parameter of the new list: an existing one (`from`) or a new one.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ModeChange>,
    /// The expression each call passes a new parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument: Option<String>,
}

/// A parameter's mode (02 §06.01.06).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeChange {
    Read,
    Mut,
    Move,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureChangeResult {
    /// Sorted by path and position, in the coordinates before the change.
    pub edits: Vec<TextEdit>,
    /// The errors of the changed project.
    pub diagnostics: Vec<Diagnostic>,
    pub snapshot: String,
    pub meta: ResultMeta,
}

/// A parameter of the new list, checked.
struct NewParameter {
    /// The index of the existing parameter, after the receiver.
    old: Option<usize>,
    name: String,
    /// A new type, as written.
    ty: Option<String>,
    mode: ParameterMode,
    argument: Option<String>,
}

type Refusal = SaiCallError;

fn refuse(code: &str, details: Value) -> Refusal {
    SaiCallError::Operation(SaiError::new(code, details))
}

pub(crate) fn signature_change(
    session: &Session,
    params: SignatureChangeParams,
) -> Result<SignatureChangeResult, SaiCallError> {
    let project_root = session.root();
    super::handlers::check_requested_root(project_root, params.project_root.as_deref())?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        if !params.dry_run {
            return Err(SaiCallError::InvalidParams(
                "`sources` needs `dry_run`: a change writes files only from the disk's text"
                    .to_owned(),
            ));
        }
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) = session.check(project, params.expected_snapshot.as_deref())?;
    let symbol = &params.symbol;
    let unsupported = |reason: &str| {
        refuse(
            "signature.unsupported",
            json!({ "symbol": symbol, "reason": reason }),
        )
    };
    if !matches!(
        symbol.kind,
        SemanticSymbolKind::Function | SemanticSymbolKind::Method
    ) {
        return Err(unsupported("only functions and methods have parameters"));
    }
    if let Some(diagnostic) = checked
        .model
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code.starts_with(['P', 'R']))
    {
        return Err(unsupported(&format!(
            "the project has a {} error to fix first",
            diagnostic.code
        )));
    }
    if checked
        .model
        .extern_items
        .iter()
        .any(|item| item.module == symbol.module && item.name == symbol.name)
    {
        return Err(unsupported("an `extern` item gives the symbol its C name"));
    }
    let Some((module, definition, in_trait_impl)) = definition(&checked, symbol) else {
        return Err(unsupported("the symbol has no definition in this project"));
    };
    if in_trait_impl {
        return Err(unsupported(
            "the method implements a trait: change the trait's method",
        ));
    }
    let receiver = definition
        .parameters
        .first()
        .is_some_and(|parameter| parameter.name == "this");
    let skip = usize::from(receiver);
    let old = &definition.parameters[skip..];
    let new = new_parameters(old, &params.parameters)?;
    let unchanged = new.len() == old.len()
        && new.iter().enumerate().all(|(index, parameter)| {
            parameter.old == Some(index)
                && parameter.name == old[index].name
                && parameter.ty.is_none()
                && parameter.mode == old[index].mode
        });
    if unchanged {
        return Ok(SignatureChangeResult {
            edits: Vec::new(),
            diagnostics: errors(&checked),
            meta: no_more(session.meta_snapshot(&snapshot)),
            snapshot,
        });
    }
    let only_renames = new.len() == old.len()
        && new.iter().enumerate().all(|(index, parameter)| {
            parameter.old == Some(index)
                && parameter.ty.is_none()
                && parameter.mode == old[index].mode
        });
    let renames: Vec<(String, String)> = new
        .iter()
        .filter_map(|parameter| {
            let from = &old[parameter.old?].name;
            (*from != parameter.name).then(|| (from.clone(), parameter.name.clone()))
        })
        .collect();

    let change = Change {
        checked: &checked,
        symbol,
        old,
        new: &new,
        receiver,
    };
    let mut edits = Vec::new();
    edits.extend(change.definition_edits(module, definition, &renames));
    edits.extend(change.call_edits(only_renames)?);
    edits.sort_by(|a, b| {
        (&a.range.path, a.range.start_byte).cmp(&(&b.range.path, b.range.start_byte))
    });
    edits.dedup();

    let mut changed_project = checked.project.clone();
    let mut changed = BTreeMap::new();
    for source in &mut changed_project.modules {
        let mut text = source.source.text().to_owned();
        let mut touched = false;
        for edit in edits
            .iter()
            .rev()
            .filter(|edit| edit.range.path == source.source_path)
        {
            text.replace_range(
                edit.range.start_byte as usize..edit.range.end_byte as usize,
                &edit.replacement,
            );
            touched = true;
        }
        if touched {
            *source = ModuleSource::new(&source.source_path, text.clone())
                .map_err(|error| SaiCallError::Operation(super::helpers::project_error(error)))?;
            changed.insert(source.source_path.clone(), text);
        }
    }
    let (after, snapshot) = session.check_unrecorded(changed_project, None)?;
    let diagnostics = errors(&after);
    if params.dry_run {
        return Ok(SignatureChangeResult {
            edits,
            diagnostics,
            meta: no_more(session.meta_snapshot(&snapshot)),
            snapshot,
        });
    }
    for (path, text) in &changed {
        fs::write(project_root.join(path), text).map_err(|_| {
            refuse(
                "io.failure",
                json!({ "operation": "write source", "path": path }),
            )
        })?;
    }
    session.remember(&snapshot, &after.model.diagnostics);
    Ok(SignatureChangeResult {
        edits,
        diagnostics,
        meta: no_more(session.meta_snapshot(&snapshot)),
        snapshot,
    })
}

fn no_more(snapshot: Option<String>) -> ResultMeta {
    ResultMeta {
        truncated: false,
        continuation: None,
        snapshot,
    }
}

fn errors(checked: &CheckedProject) -> Vec<Diagnostic> {
    checked
        .model
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .cloned()
        .collect()
}

/// The code module and function that define `symbol`, and whether the
/// function is a method of a trait's impl.
fn definition<'c>(
    checked: &'c CheckedProject,
    symbol: &SymbolRef,
) -> Option<(&'c ResolvedModule, &'c Function, bool)> {
    let wanted = GraphNode::Symbol {
        symbol: symbol.clone(),
    };
    for module in &checked.resolved.modules {
        if module.kind != ModuleKind::Code || module.source_path.starts_with('<') {
            continue;
        }
        let Some((start, end, _)) = enclosing_declarations(checked, module)
            .into_iter()
            .find(|(_, _, node)| *node == wanted)
        else {
            continue;
        };
        let spans = |function: &Function| function.span.start == start && function.span.end == end;
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) if spans(function) => {
                    return Some((module, function, false));
                }
                DeclarationKind::Impl(block) => {
                    if let Some(function) = block.methods.iter().find(|method| spans(method)) {
                        return Some((module, function, block.trait_ref.is_some()));
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// The new list, checked against the old one.
fn new_parameters(
    old: &[crate::ast::Parameter],
    changes: &[ParameterChange],
) -> Result<Vec<NewParameter>, Refusal> {
    let invalid = |index: usize, reason: String| {
        refuse(
            "signature.invalid",
            json!({ "index": index, "reason": reason }),
        )
    };
    let mut taken = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut new = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        let old_index = match &change.from {
            Some(from) => {
                let Some(found) = old.iter().position(|parameter| parameter.name == *from) else {
                    return Err(invalid(index, format!("no parameter `{from}`")));
                };
                if !taken.insert(found) {
                    return Err(invalid(index, format!("`{from}` is named twice")));
                }
                Some(found)
            }
            None => None,
        };
        let Some(name) = change.name.clone().or_else(|| change.from.clone()) else {
            return Err(invalid(index, "a new parameter needs a `name`".to_owned()));
        };
        if let Some(reason) = super::rename::invalid_name(&name) {
            return Err(invalid(index, format!("`{name}`: {reason}")));
        }
        if !names.insert(name.clone()) {
            return Err(invalid(index, format!("two parameters are named `{name}`")));
        }
        if let Some(ty) = &change.r#type {
            if crate::parser::parse_type_text(ty).is_none() {
                return Err(invalid(index, format!("`{ty}` is not a type")));
            }
        }
        if old_index.is_none() {
            if change.r#type.is_none() {
                return Err(invalid(
                    index,
                    format!("the new parameter `{name}` needs a `type`"),
                ));
            }
            if change.argument.is_none() {
                return Err(invalid(
                    index,
                    format!("the new parameter `{name}` needs an `argument` for each call"),
                ));
            }
        }
        let mode = match change.mode {
            Some(ModeChange::Read) => ParameterMode::Read,
            Some(ModeChange::Mut) => ParameterMode::Mut,
            Some(ModeChange::Move) => ParameterMode::Move,
            None => old_index.map_or(ParameterMode::Read, |found| old[found].mode),
        };
        new.push(NewParameter {
            old: old_index,
            name,
            ty: change.r#type.clone(),
            mode,
            argument: change.argument.clone(),
        });
    }
    Ok(new)
}

struct Change<'a> {
    checked: &'a CheckedProject,
    symbol: &'a SymbolRef,
    /// The parameters after the receiver.
    old: &'a [crate::ast::Parameter],
    new: &'a [NewParameter],
    receiver: bool,
}

/// `mut ` or `move ` for a mode, as a parameter writes it.
fn mode_word(mode: ParameterMode) -> &'static str {
    match mode {
        ParameterMode::Read => "",
        ParameterMode::Mut => "mut ",
        ParameterMode::Move => "move ",
    }
}

impl Change<'_> {
    fn edit(path: &str, start: usize, end: usize, replacement: String) -> TextEdit {
        TextEdit {
            range: SourceRange {
                path: path.to_owned(),
                start_byte: start as u32,
                end_byte: end as u32,
            },
            replacement,
        }
    }

    /// The edits to the `.sr` definition and the `.srd` signature.
    fn definition_edits(
        &self,
        module: &ResolvedModule,
        definition: &Function,
        renames: &[(String, String)],
    ) -> Vec<TextEdit> {
        let mut edits = Vec::new();
        let text = module.source.text();
        let has_schema = definition.signature.is_some();
        let spans: Vec<(usize, usize)> = definition
            .parameters
            .iter()
            .map(|parameter| (parameter.span.start as usize, parameter.span.end as usize))
            .collect();
        if let Some((open, close)) = parameter_parens(text, definition.span.start as usize, &spans)
        {
            let written = self.list(text, &spans, !has_schema);
            if text[open + 1..close] != written {
                edits.push(Self::edit(&module.source_path, open + 1, close, written));
            }
            let head_end = definition
                .body
                .as_ref()
                .map_or(definition.span.end as usize, |body| {
                    body.span.start as usize
                });
            edits.extend(word_edits(
                &module.source_path,
                text,
                close,
                head_end,
                renames,
            ));
        }
        if let Some(site) = definition.signature.as_ref().filter(|site| !site.derived) {
            if let Some(schema) = self
                .checked
                .resolved
                .modules
                .iter()
                .find(|other| other.source_path == site.path)
            {
                let schema_text = schema.source.text();
                let spans: Vec<(usize, usize)> = site
                    .parameters
                    .iter()
                    .map(|span| (span.start as usize, span.end as usize))
                    .collect();
                if spans.len() == definition.parameters.len() {
                    if let Some((open, close)) =
                        parameter_parens(schema_text, site.span.start as usize, &spans)
                    {
                        let written = self.list(schema_text, &spans, true);
                        if schema_text[open + 1..close] != written {
                            edits.push(Self::edit(&site.path, open + 1, close, written));
                        }
                        edits.extend(word_edits(
                            &site.path,
                            schema_text,
                            close,
                            site.span.end as usize,
                            renames,
                        ));
                    }
                }
            }
        }
        edits.extend(self.body_renames(module, definition, renames));
        edits
    }

    /// The parameter list as `text` writes it after the change: the
    /// receiver and each kept parameter as written unless it changes.
    fn list(&self, text: &str, spans: &[(usize, usize)], typed: bool) -> String {
        let skip = usize::from(self.receiver);
        let mut parts = Vec::new();
        if self.receiver {
            parts.push(text[spans[0].0..spans[0].1].to_owned());
        }
        for parameter in self.new {
            let Some(index) = parameter.old else {
                let ty = parameter.ty.as_deref().unwrap_or_default();
                parts.push(if typed {
                    format!("{}{}: {ty}", mode_word(parameter.mode), parameter.name)
                } else {
                    format!("{}{}", mode_word(parameter.mode), parameter.name)
                });
                continue;
            };
            let old = &self.old[index];
            let (start, end) = spans[index + skip];
            let written = &text[start..end];
            if parameter.name == old.name && parameter.ty.is_none() && parameter.mode == old.mode {
                parts.push(written.to_owned());
                continue;
            }
            let old_type = written.split_once(':').map(|(_, ty)| ty.trim().to_owned());
            let ty = parameter.ty.clone().or(old_type.clone());
            let mutable = if old.mutable && parameter.mode == ParameterMode::Move {
                "mut "
            } else {
                ""
            };
            let mut part = format!("{}{mutable}{}", mode_word(parameter.mode), parameter.name);
            if let Some(ty) = ty.filter(|_| typed || old_type.is_some()) {
                part.push_str(": ");
                part.push_str(&ty);
            }
            parts.push(part);
        }
        parts.join(", ")
    }

    /// Each use of a renamed parameter in the definition's body.
    fn body_renames(
        &self,
        module: &ResolvedModule,
        definition: &Function,
        renames: &[(String, String)],
    ) -> Vec<TextEdit> {
        let Some(body) = &definition.body else {
            return Vec::new();
        };
        if renames.is_empty() {
            return Vec::new();
        }
        let text = module.source.text();
        let finder = Finder::brief(self.checked, &module.source_path, text);
        let mut edits = Vec::new();
        for (start, end, _) in super::tokens::names(&module.source) {
            if start < body.span.start as usize || end > body.span.end as usize {
                continue;
            }
            let word = &text[start..end];
            let Some((_, new)) = renames.iter().find(|(old, _)| old == word) else {
                continue;
            };
            let Some(found) = finder.at(start) else {
                continue;
            };
            // A parameter declared inside the body is a lambda's.
            let outside_body = found.declarations.iter().all(|range| {
                range.path != module.source_path
                    || range.end_byte <= body.span.start
                    || range.start_byte >= body.span.end
            });
            // Declared in the definition's head, or in its `.srd` signature.
            let in_head = found.declarations.iter().any(|range| {
                range.path != module.source_path
                    || (definition.span.start <= range.start_byte
                        && range.end_byte <= body.span.start)
            });
            if found.kind == SymbolAtKind::Local && outside_body && in_head {
                edits.push(Self::edit(&module.source_path, start, end, new.clone()));
            }
        }
        edits
    }

    /// The edits to every call; a use that can't be rewritten refuses.
    fn call_edits(&self, only_renames: bool) -> Result<Vec<TextEdit>, Refusal> {
        let mut edits = Vec::new();
        let mut called = BTreeSet::new();
        for module in &self.checked.resolved.modules {
            if module.kind != ModuleKind::Code || module.source_path.starts_with('<') {
                continue;
            }
            let text = module.source.text();
            let finder = Finder::brief(self.checked, &module.source_path, text);
            let mut calls = Calls::default();
            for declaration in &module.ast.declarations {
                match &declaration.kind {
                    DeclarationKind::Function(function) => calls.visit_function(function),
                    DeclarationKind::Impl(block) => {
                        for method in &block.methods {
                            calls.visit_function(method);
                        }
                    }
                    DeclarationKind::Binding(binding) => calls.visit_expression(&binding.value),
                    _ => {}
                }
            }
            for call in calls.found {
                let ExpressionKind::Call { callee, arguments } = &call.kind else {
                    continue;
                };
                let (name_start, field_value) = callee_name(callee);
                let Some(found) = finder.at(name_start) else {
                    continue;
                };
                if found.symbol.as_ref() != Some(self.symbol) {
                    continue;
                }
                called.insert((module.source_path.clone(), name_start));
                if only_renames {
                    continue;
                }
                let piped = calls.piped.contains(&call.id);
                let static_form = self.receiver
                    && field_value.is_some_and(|value| names_type(self.checked, module, value));
                if let Some(edit) =
                    self.call_edit(module, &finder, call, callee, arguments, piped, static_form)?
                {
                    edits.push(edit);
                }
            }
        }
        if !only_renames {
            let target = GraphNode::Symbol {
                symbol: self.symbol.clone(),
            };
            for site in project_sites(self.checked) {
                let Some(range) = &site.range else {
                    continue;
                };
                if site.kind == EdgeKind::Call
                    && site.to == target
                    && !called.contains(&(range.path.clone(), range.start_byte as usize))
                {
                    return Err(refuse(
                        "signature.unsupported_call",
                        json!({ "range": range, "reason": "the function is named as a value, not called" }),
                    ));
                }
            }
        }
        Ok(edits)
    }

    #[allow(clippy::too_many_arguments)]
    fn call_edit(
        &self,
        module: &ResolvedModule,
        finder: &Finder,
        call: &Expression,
        callee: &Expression,
        arguments: &[Expression],
        piped: bool,
        static_form: bool,
    ) -> Result<Option<TextEdit>, Refusal> {
        let text = module.source.text();
        let range = module.source.range(call.span);
        let unsupported = |reason: &str| {
            refuse(
                "signature.unsupported_call",
                json!({ "range": range, "reason": reason }),
            )
        };
        let end = call.span.end as usize;
        let open = text[callee.span.end as usize..end]
            .find('(')
            .map(|at| at + callee.span.end as usize);
        let (Some(open), true) = (open, text[..end].ends_with(')')) else {
            return Err(unsupported("the call has no argument list to rewrite"));
        };
        let close = end - 1;
        let explicit: Vec<&Expression> = arguments
            .iter()
            .filter(|argument| argument.span.start as usize > open)
            .collect();
        // A pipeline stage's value is its first argument, outside the list,
        // unless a `$` in the list takes it (06 §15.08.02).
        let placeholder = explicit
            .iter()
            .any(|argument| matches!(argument.kind, ExpressionKind::Placeholder));
        let implicit = (piped || explicit.len() < arguments.len()) && !placeholder;
        let (receiver, explicit) = if static_form && !explicit.is_empty() {
            (Some(explicit[0]), &explicit[1..])
        } else {
            (None, &explicit[..])
        };
        let first = usize::from(implicit);
        if explicit.len() + first != self.old.len() {
            return Err(unsupported(
                "the call's arguments don't match the parameters",
            ));
        }
        let argument_text = |index: usize| {
            let argument = explicit[index - first];
            text[argument.span.start as usize..argument.span.end as usize].to_owned()
        };
        for (index, _) in self.old.iter().enumerate() {
            if self
                .new
                .iter()
                .any(|parameter| parameter.old == Some(index))
            {
                continue;
            }
            if index < first {
                return Err(unsupported("the piped value's parameter is removed"));
            }
            let argument = explicit[index - first];
            if has_effect(self.checked, finder, argument) {
                return Err(refuse(
                    "signature.effectful_argument",
                    json!({
                        "parameter": self.old[index].name,
                        "range": module.source.range(argument.span),
                    }),
                ));
            }
        }
        let mut parts: Vec<String> = receiver
            .map(|receiver| {
                text[receiver.span.start as usize..receiver.span.end as usize].to_owned()
            })
            .into_iter()
            .collect();
        for (position, parameter) in self.new.iter().enumerate() {
            match parameter.old {
                Some(index) if index < first || position < first => {
                    if index != 0 || position != 0 {
                        return Err(unsupported(
                            "the piped value would stop being the first argument",
                        ));
                    }
                }
                Some(index) => {
                    let written = argument_text(index);
                    if parameter.mode == self.old[index].mode {
                        parts.push(written);
                    } else {
                        parts.push(remark(&written, parameter.mode));
                    }
                }
                None => parts.push(parameter.argument.clone().unwrap_or_default()),
            }
        }
        let written = parts.join(", ");
        if text[open + 1..close] == written {
            return Ok(None);
        }
        Ok(Some(Self::edit(
            &module.source_path,
            open + 1,
            close,
            written,
        )))
    }
}

/// An argument written with the mark a mode needs (02 §06.01.06 "Marks at a call"):
/// `mut` always, `move` only on a named place.
fn remark(written: &str, mode: ParameterMode) -> String {
    let bare = written
        .strip_prefix("mut ")
        .or_else(|| written.strip_prefix("move "))
        .unwrap_or(written)
        .trim_start();
    let named = bare
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.');
    match mode {
        ParameterMode::Read => bare.to_owned(),
        ParameterMode::Mut => format!("mut {bare}"),
        ParameterMode::Move if named => format!("move {bare}"),
        ParameterMode::Move => bare.to_owned(),
    }
}

/// Where the name a callee calls starts, and the value before its `.`.
fn callee_name(callee: &Expression) -> (usize, Option<&Expression>) {
    match &callee.kind {
        ExpressionKind::Turbofish { value, .. } => callee_name(value),
        ExpressionKind::Field { value, name } => {
            (callee.span.end as usize - name.len(), Some(value))
        }
        _ => (callee.span.start as usize, None),
    }
}

/// Whether `value` names a type: `Square` in `Square.scaled(s, 4)`.
fn names_type(checked: &CheckedProject, module: &ResolvedModule, value: &Expression) -> bool {
    matches!(
        checked.resolved.reference_index.get(&module.key(value.id)),
        Some(ReferenceTarget::Global(key)) if key.kind == SymbolKind::Type
    )
}

/// Whether evaluating `argument` does more than read: it calls a function
/// with effects, or something whose effects aren't known.
fn has_effect(checked: &CheckedProject, finder: &Finder, argument: &Expression) -> bool {
    let mut calls = Calls::default();
    calls.visit_expression(argument);
    calls.found.iter().any(|call| {
        let ExpressionKind::Call { callee, .. } = &call.kind else {
            return false;
        };
        let (start, _) = callee_name(callee);
        let symbol = finder.at(start).and_then(|found| found.symbol);
        let info = symbol.and_then(|symbol| {
            checked
                .model
                .symbols
                .iter()
                .find(|info| info.symbol == symbol)
        });
        info.is_none_or(|info| {
            info.effects.status != crate::semantic::EffectStatus::Known
                || !info.effects.names.is_empty()
        })
    })
}

/// The edits that rename whole words of `renames` in `text[start..end]`: a
/// `from` clause's parameter names.
fn word_edits(
    path: &str,
    text: &str,
    start: usize,
    end: usize,
    renames: &[(String, String)],
) -> Vec<TextEdit> {
    let mut edits = Vec::new();
    let region = &text[start..end.max(start)];
    let mut at = 0;
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    while at < region.len() {
        let rest = &region[at..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        if is_word(first) && !region[..at].ends_with(is_word) {
            let length = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
            let word = &rest[..length];
            if let Some((_, new)) = renames.iter().find(|(old, _)| old == word) {
                edits.push(Change::edit(
                    path,
                    start + at,
                    start + at + length,
                    new.clone(),
                ));
            }
            at += length;
        } else {
            at += first.len_utf8();
        }
    }
    edits
}

/// The `(` and `)` of a declaration's parameter list, from where it starts
/// and its parameters' spans.
fn parameter_parens(text: &str, start: usize, spans: &[(usize, usize)]) -> Option<(usize, usize)> {
    let open = match spans.first() {
        Some((first, _)) => text[start..*first].rfind('(')? + start,
        None => text[start..].find('(')? + start,
    };
    let mut depth = 0usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open, open + offset));
                }
            }
            _ => {}
        }
    }
    None
}

/// Every call of a syntax tree, and the calls that are a pipeline stage.
#[derive(Default)]
struct Calls<'ast> {
    found: Vec<&'ast Expression>,
    piped: BTreeSet<crate::ast::NodeId>,
}

impl<'ast> Visitor<'ast> for Calls<'ast> {
    fn visit_expression(&mut self, expression: &'ast Expression) {
        match &expression.kind {
            ExpressionKind::Call { .. } => self.found.push(expression),
            ExpressionKind::Binary {
                operator: BinaryOperator::Pipeline,
                right,
                ..
            } => {
                if matches!(right.kind, ExpressionKind::Call { .. }) {
                    self.piped.insert(right.id);
                }
            }
            _ => {}
        }
        walk_expression(self, expression);
    }
}
