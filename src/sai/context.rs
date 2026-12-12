//! `context.render`: the context of a path, a module, a symbol or the
//! symbols a change touched, as Struck source or JSON (05 §13.04 "Project
//! context").

use super::changes::{changed_symbols, load_base, wanted_symbols, ChangeBase};
use super::graph::{enclosing_declarations, GraphNode};
use super::*;
use crate::diagnostic::Severity;
use crate::driver::CheckedProject;
use crate::project::ModuleKind;
use crate::resolver::ResolvedModule;
use crate::semantic::{SemanticSymbolKind, SymbolInfo};

/// How the context is written.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextFormat {
    /// Each declaration as written, with the facts it doesn't write as
    /// comments.
    #[default]
    Struck,
    /// The same text, with each symbol's facts beside it.
    Json,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRenderParams {
    /// A source file or folder, relative to the root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<SymbolRef>,
    /// The symbols that changed from this state, as `change.analyze`
    /// compares them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ChangeBase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ContextFormat>,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

/// One declaration of the context.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextItem {
    pub path: String,
    /// The symbols the text declares, in written order.
    pub symbols: Vec<SymbolRef>,
    /// The declaration as written, from the comments above it, with the
    /// signature written elsewhere and computed effects as comments.
    pub text: String,
    /// In the JSON form: each symbol's facts, as `symbol.inspect` gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<Vec<SymbolInfo>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRenderResult {
    pub format: ContextFormat,
    /// The errors of the check.
    pub diagnostics: Vec<Diagnostic>,
    /// Sorted by path, then position.
    pub items: Vec<ContextItem>,
    pub meta: ResultMeta,
}

/// A piece of a module's text: a whole declaration or one member of it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Piece {
    module: usize,
    start: u32,
    end: u32,
}

pub(crate) fn context_render(
    session: &Session,
    params: ContextRenderParams,
) -> Result<ContextRenderResult, SaiCallError> {
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let queries = [
        params.path.is_some(),
        params.module.is_some(),
        params.symbol.is_some(),
        params.base.is_some(),
    ];
    if queries.iter().filter(|given| **given).count() != 1 {
        return Err(SaiCallError::InvalidParams(
            "give one of `path`, `module`, `symbol` and `base`".to_owned(),
        ));
    }
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let pieces = pieces(session, &checked, &params)?;
    let format = params.format.unwrap_or_default();
    let items: Vec<ContextItem> = pieces
        .iter()
        .map(|piece| item(&checked, *piece, format))
        .collect();
    let diagnostics: Vec<&Diagnostic> = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .collect();
    let data = json!({ "format": format, "diagnostics": diagnostics, "items": items });
    super::helpers::output_options(
        "context.render",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

/// The project's own modules, by index into `resolved.modules`.
fn own_modules(checked: &CheckedProject) -> impl Iterator<Item = (usize, &ResolvedModule)> {
    checked
        .resolved
        .modules
        .iter()
        .enumerate()
        .filter(|(_, module)| !module.source_path.starts_with('<'))
}

/// What the query selects, sorted, with every piece another holds left out.
fn pieces(
    session: &Session,
    checked: &CheckedProject,
    params: &ContextRenderParams,
) -> Result<Vec<Piece>, SaiCallError> {
    let whole = |keep: &dyn Fn(&ResolvedModule) -> bool| -> Vec<Piece> {
        own_modules(checked)
            .filter(|(_, module)| keep(module))
            .flat_map(|(index, module)| {
                module
                    .ast
                    .declarations
                    .iter()
                    .map(move |declaration| Piece {
                        module: index,
                        start: declaration.span.start,
                        end: declaration.span.end,
                    })
            })
            .collect()
    };
    let mut found = if let Some(path) = &params.path {
        let path = path.trim_end_matches('/');
        let under = |module: &ResolvedModule| {
            module.source_path == path || module.source_path.starts_with(&format!("{path}/"))
        };
        if !own_modules(checked).any(|(_, module)| under(module)) {
            return Err(SaiCallError::Operation(SaiError::not_found(
                "path.not_found",
                "path",
                path.to_owned(),
            )));
        }
        whole(&under)
    } else if let Some(name) = &params.module {
        let named = |module: &ResolvedModule| module.module_path.join(":") == *name;
        if !own_modules(checked).any(|(_, module)| named(module)) {
            return Err(SaiCallError::Operation(SaiError::not_found(
                "module.not_found",
                "module",
                name.clone(),
            )));
        }
        whole(&named)
    } else {
        let symbols: Vec<SymbolRef> = match (&params.symbol, &params.base) {
            (Some(symbol), _) => wanted_symbols(checked, std::iter::once(symbol))?
                .into_values()
                .collect(),
            (None, Some(base)) => changed_symbols(checked, &*load_base(session, base)?),
            (None, None) => Vec::new(),
        };
        let mut found = Vec::new();
        for method in matched_methods(checked) {
            if symbols.contains(&method.symbol) {
                if let Some((index, _)) = own_modules(checked)
                    .find(|(_, module)| module.source_path == method.signature.path)
                {
                    found.push(Piece {
                        module: index,
                        start: method.signature.start_byte,
                        end: method.signature.end_byte,
                    });
                }
            }
        }
        for (index, module) in own_modules(checked) {
            for (start, end, node) in enclosing_declarations(checked, module) {
                if matches!(&node, GraphNode::Symbol { symbol } if symbols.contains(symbol)) {
                    found.push(Piece {
                        module: index,
                        start,
                        end,
                    });
                }
            }
        }
        found
    };
    let path = |piece: &Piece| &checked.resolved.modules[piece.module].source_path;
    found.sort_by(|a, b| (path(a), a.start, a.end).cmp(&(path(b), b.start, b.end)));
    found.dedup();
    let held = |piece: &Piece, all: &[Piece]| {
        all.iter().any(|other| {
            other != piece
                && other.module == piece.module
                && other.start <= piece.start
                && piece.end <= other.end
        })
    };
    let all = found.clone();
    found.retain(|piece| !held(piece, &all));
    Ok(found)
}

fn item(checked: &CheckedProject, piece: Piece, format: ContextFormat) -> ContextItem {
    let module = &checked.resolved.modules[piece.module];
    let text = module.source.text();
    let enclosing = enclosing_declarations(checked, module);
    let methods = matched_methods(checked);
    let mut inside: Vec<(u32, &SymbolRef)> = enclosing
        .iter()
        .filter(|(start, end, _)| piece.start <= *start && *end <= piece.end)
        .filter_map(|(start, _, node)| match node {
            GraphNode::Symbol { symbol } => Some((*start, symbol)),
            _ => None,
        })
        .chain(
            methods
                .iter()
                .filter(|method| {
                    method.signature.path == module.source_path
                        && piece.start <= method.signature.start_byte
                        && method.signature.end_byte <= piece.end
                })
                .map(|method| (method.signature.start_byte, &method.symbol)),
        )
        .collect();
    inside.sort_by_key(|(start, _)| *start);
    let mut symbols: Vec<SymbolRef> = Vec::new();
    for (_, symbol) in &inside {
        if !symbols.contains(symbol) {
            symbols.push((*symbol).clone());
        }
    }
    // Comment lines to put above each function's first line: the
    // signature its schema writes, and the effects nothing writes.
    let mut notes: Vec<(usize, Vec<String>)> = Vec::new();
    for (start, symbol) in &inside {
        if !matches!(
            symbol.kind,
            SemanticSymbolKind::Function | SemanticSymbolKind::Method
        ) {
            continue;
        }
        let Some(info) = facts(checked, symbol) else {
            continue;
        };
        let mut lines = Vec::new();
        if let Some(signature) = schema_signature(checked, module, &methods, symbol) {
            lines.push(format!("// {signature}"));
        }
        if info.effects_computed && !info.effects.names.is_empty() {
            lines.push(format!(
                "// @effects({}), computed",
                info.effects.names.join(", ")
            ));
        }
        if !lines.is_empty() {
            notes.push((line_start(text, *start as usize), lines));
        }
    }
    let start = comments_above(text, line_start(text, piece.start as usize));
    let mut rendered = String::new();
    let mut at = start;
    notes.sort_by_key(|(offset, _)| *offset);
    for (offset, lines) in notes {
        let offset = offset.max(start);
        rendered.push_str(&text[at..offset]);
        let indent: String = text[offset..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        for line in lines {
            rendered.push_str(&indent);
            rendered.push_str(&line);
            rendered.push('\n');
        }
        at = offset;
    }
    rendered.push_str(&text[at..piece.end as usize]);
    let facts = (format == ContextFormat::Json).then(|| {
        symbols
            .iter()
            .filter_map(|symbol| facts(checked, symbol).cloned())
            .collect()
    });
    ContextItem {
        path: module.source_path.clone(),
        symbols,
        text: rendered.trim_end().to_owned(),
        facts,
    }
}

fn facts<'c>(checked: &'c CheckedProject, symbol: &SymbolRef) -> Option<&'c SymbolInfo> {
    checked
        .model
        .symbols
        .iter()
        .find(|info| info.symbol == *symbol)
}

/// A method whose `.srd` signature the resolver matched with its `.sr`
/// body, which takes the signature out of the schema's syntax tree.
struct MatchedMethod {
    symbol: SymbolRef,
    signature: crate::source::SourceRange,
}

fn matched_methods(checked: &CheckedProject) -> Vec<MatchedMethod> {
    let mut found = Vec::new();
    for (body, signature) in &checked.resolved.method_signatures {
        let Some((_, module)) =
            own_modules(checked).find(|(_, module)| module.source_path == body.path)
        else {
            continue;
        };
        for (start, end, node) in enclosing_declarations(checked, module) {
            if let GraphNode::Symbol { symbol } = node {
                if start == body.start_byte && end == body.end_byte {
                    found.push(MatchedMethod {
                        symbol,
                        signature: signature.clone(),
                    });
                }
            }
        }
    }
    found
}

/// The `.srd` signature of a method whose body is in the code file at hand,
/// on one line.
fn schema_signature(
    checked: &CheckedProject,
    module: &ResolvedModule,
    methods: &[MatchedMethod],
    symbol: &SymbolRef,
) -> Option<String> {
    if module.kind != ModuleKind::Code {
        return None;
    }
    let method = methods.iter().find(|method| method.symbol == *symbol)?;
    let (_, schema) =
        own_modules(checked).find(|(_, other)| other.source_path == method.signature.path)?;
    let text = &schema.source.text()
        [method.signature.start_byte as usize..method.signature.end_byte as usize];
    Some(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The start of the line that holds `offset`.
fn line_start(text: &str, offset: usize) -> usize {
    text[..offset].rfind('\n').map_or(0, |newline| newline + 1)
}

/// The start of the comment and attribute lines right above the line at
/// `start`, or `start` itself.
fn comments_above(text: &str, start: usize) -> usize {
    let mut at = start;
    while at > 0 {
        let previous = line_start(text, at - 1);
        let line = text[previous..at].trim();
        if line.starts_with("//") || line.starts_with('@') {
            at = previous;
        } else {
            break;
        }
    }
    at
}
