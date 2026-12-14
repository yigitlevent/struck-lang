//! `symbol.search`: the declarations whose name matches a query, across
//! every module of the project, then its dependencies and the prelude, for an editor's
//! workspace symbols (04 §11.03.15). Files are only parsed, as for
//! `symbol.outline`, and nothing is kept between requests.

use super::at::SymbolAtKind;
use super::outline::Outline;
use super::*;
use crate::ast::DeclarationKind;
use crate::source::SourceRange;

/// How many symbols a search gives unless it says.
const DEFAULT_LIMIT: u32 = 100;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolSearchParams {
    /// Letters the name holds in this order, case ignored.
    pub query: String,
    /// The most symbols to give, 1 to 2,000; 100 when left out.
    #[serde(default)]
    pub limit: Option<u32>,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolSearchResult {
    pub symbols: Vec<FoundSymbol>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundSymbol {
    pub name: String,
    pub kind: SymbolAtKind,
    /// The type a method's impl is for, as written (`Circle`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// The whole declaration, its attributes included.
    pub range: SourceRange,
    /// The name in the declaration.
    pub name_range: SourceRange,
}

pub(crate) fn symbol_search(
    session: &Session,
    params: SymbolSearchParams,
) -> Result<SymbolSearchResult, SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let limit = params
        .limit
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAXIMUM_MAX_ITEMS) as usize;
    let query = params.query.to_lowercase();
    let mut matched = Vec::new();
    if !query.is_empty() {
        let prelude = crate::project::prelude_modules(&project);
        let modules = project
            .modules
            .iter()
            .map(|module| (false, module))
            .chain(project.packages.modules().map(|module| (true, module)))
            .chain(prelude.iter().map(|module| (true, module)));
        for (outside, module) in modules {
            for symbol in declarations(&module.source_path, &module.source) {
                if let Some(rank) = rank(&query, &symbol.name) {
                    matched.push((rank, outside, symbol));
                }
            }
        }
    }
    // Ranked, then by name and path, so two runs give the same bytes; the
    // project's own before a dependency's or the prelude's of the same name.
    matched.sort_by(|(rank, prelude, a), (other, other_prelude, b)| {
        (rank, &a.name, prelude, &a.range.path, a.range.start_byte).cmp(&(
            other,
            &b.name,
            other_prelude,
            &b.range.path,
            b.range.start_byte,
        ))
    });
    let truncated = matched.len() > limit;
    let symbols = matched
        .into_iter()
        .take(limit)
        .map(|(_, _, symbol)| symbol)
        .collect();
    let snapshot = super::helpers::snapshot(&project);
    Ok(SymbolSearchResult {
        symbols,
        meta: ResultMeta {
            truncated,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

/// Where `name` ranks for a lower-case `query`: 0 the name itself, 1 a
/// prefix, 2 its letters in order elsewhere; `None` when it doesn't match.
fn rank(query: &str, name: &str) -> Option<u8> {
    let name = name.to_lowercase();
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    let mut letters = name.chars();
    query
        .chars()
        .all(|wanted| letters.any(|letter| letter == wanted))
        .then_some(2)
}

/// Each declaration of one file, as `symbol.outline` lists them, with
/// the type a method's impl is for.
fn declarations(path: &str, source: &crate::source::SourceFile) -> Vec<FoundSymbol> {
    let outline = Outline {
        path,
        text: source.text(),
    };
    let parsed = crate::parser::parse(source);
    let mut found = Vec::new();
    for declaration in &parsed.module.declarations {
        let mut symbols = Vec::new();
        outline.declaration(declaration, &mut symbols);
        let container = match &declaration.kind {
            DeclarationKind::Impl(block) => Some(block.target.path.join(".")),
            _ => None,
        };
        found.extend(symbols.into_iter().map(|symbol| FoundSymbol {
            name: symbol.name,
            kind: symbol.kind,
            container: container.clone(),
            range: symbol.range,
            name_range: symbol.name_range,
        }));
    }
    found
}
