//! `struck inspect graph`: SAI `symbol.graph` with every page joined, as
//! SAI's JSON or as `dot` (05 §13.04 "Symbol graph").

use std::path::PathBuf;
use std::process::ExitCode;

use super::{project_root, USAGE_ERROR};
use crate::sai::{
    Direction, EdgeKind, GraphEdge, OutputBudget, OutputBudgetRequest, Sai, SaiRequest,
    SaiResponse, SymbolGraphParams, SymbolGraphResult,
};
use crate::semantic::SymbolRef;

#[derive(clap::Args)]
pub(super) struct GraphArgs {
    /// A symbol (`Player`, `physics:integrate`), or a folder or file of the
    /// project; the whole project by default
    target: Option<String>,
    /// The project root; the working directory by default
    #[arg(long)]
    root: Option<PathBuf>,
    /// A module's edges instead (`physics`)
    #[arg(long)]
    module: Option<String>,
    /// How many edges away from the symbol or module to go
    #[arg(long)]
    depth: Option<u32>,
    /// Which way to follow edges
    #[arg(long, value_enum)]
    direction: Option<DirectionArg>,
    /// Only these kinds of edge, comma-separated (`call,import`)
    #[arg(long, value_delimiter = ',', value_enum)]
    edges: Vec<EdgeArg>,
    /// `json` (SAI's form) or `dot`
    #[arg(long, value_enum, default_value = "json")]
    format: Format,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Format {
    Json,
    Dot,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum DirectionArg {
    In,
    Out,
    Both,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum EdgeArg {
    Call,
    Value,
    TypeUse,
    Field,
    Implements,
    Variant,
    Instantiation,
    Import,
}

pub(super) fn run(arguments: GraphArgs) -> ExitCode {
    let root = match project_root(arguments.root.clone(), "inspect graph") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let sai = Sai::newest(&root);
    let mut params = SymbolGraphParams {
        symbol: None,
        module: arguments.module.clone(),
        depth: arguments.depth,
        direction: arguments.direction.map(|direction| match direction {
            DirectionArg::In => Direction::In,
            DirectionArg::Out => Direction::Out,
            DirectionArg::Both => Direction::Both,
        }),
        edges: (!arguments.edges.is_empty()).then(|| {
            arguments
                .edges
                .iter()
                .map(|edge| edge_kind(*edge))
                .collect()
        }),
        sources: None,
        output_budget: Some(OutputBudgetRequest {
            max_bytes: Some(OutputBudget::MAXIMUM.max_bytes),
            max_items: Some(OutputBudget::MAXIMUM.max_items),
        }),
        continuation: None,
        expected_snapshot: None,
    };
    if let Some(target) = &arguments.target {
        match target_of(&sai, &root, target) {
            Ok(Target::Project) => {}
            Ok(Target::Module(module)) => params.module = Some(module),
            Ok(Target::Symbol(symbol)) => params.symbol = Some(symbol),
            Err(message) => {
                eprintln!("struck inspect graph: {message}");
                return ExitCode::from(USAGE_ERROR);
            }
        }
    }
    let result = match whole(&sai, params) {
        Ok(result) => result,
        Err(message) => {
            eprintln!("struck inspect graph: {message}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    match arguments.format {
        Format::Json => match serde_json::to_string(&result) {
            Ok(text) => outln!("{text}"),
            Err(error) => {
                eprintln!("struck inspect graph: {error}");
                return ExitCode::FAILURE;
            }
        },
        Format::Dot => out!("{}", dot(&result.edges)),
    }
    ExitCode::SUCCESS
}

fn edge_kind(edge: EdgeArg) -> EdgeKind {
    match edge {
        EdgeArg::Call => EdgeKind::Call,
        EdgeArg::Value => EdgeKind::Value,
        EdgeArg::TypeUse => EdgeKind::TypeUse,
        EdgeArg::Field => EdgeKind::Field,
        EdgeArg::Implements => EdgeKind::Implements,
        EdgeArg::Variant => EdgeKind::Variant,
        EdgeArg::Instantiation => EdgeKind::Instantiation,
        EdgeArg::Import => EdgeKind::Import,
    }
}

pub(super) enum Target {
    Project,
    Module(String),
    Symbol(SymbolRef),
}

/// What the command's argument names: a folder is the project, a file
/// its module, anything else a symbol, `module:name` or a bare name the
/// project declares once.
pub(super) fn target_of(sai: &Sai, root: &std::path::Path, target: &str) -> Result<Target, String> {
    let path = root.join(target);
    if path.is_dir() {
        return Ok(Target::Project);
    }
    if path.is_file() {
        let relative = crate::project::normalize_source_path(target)
            .map_err(|_| format!("`{target}` is not a source file of the project"))?;
        let module = relative
            .strip_prefix("src/")
            .or_else(|| relative.strip_prefix("types/"))
            .and_then(|rest| {
                rest.strip_suffix(".sr")
                    .or_else(|| rest.strip_suffix(".srd"))
            })
            .ok_or_else(|| format!("`{target}` is not a source file of the project"))?;
        return Ok(Target::Module(module.replace('/', ":")));
    }
    let (module, name) = match target.rsplit_once(':') {
        Some((module, name)) => (Some(module), name),
        None => (None, target),
    };
    let last = name.rsplit('.').next().unwrap_or(name);
    let request = SaiRequest::SymbolSearch(crate::sai::SymbolSearchParams {
        query: last.to_owned(),
        limit: Some(OutputBudget::MAXIMUM.max_items),
        sources: None,
    });
    let found = match sai.call(request) {
        Ok(SaiResponse::SymbolSearch(result)) => result.symbols,
        Ok(_) => Vec::new(),
        Err(error) => return Err(crate::sai::sai_error(&error)),
    };
    let mut matching = found
        .iter()
        .filter_map(symbol_of)
        .filter(|symbol| symbol.name == name)
        .filter(|symbol| module.is_none_or(|module| symbol.module == module))
        .collect::<Vec<_>>();
    matching.sort_by(|a, b| (&a.module, &a.name).cmp(&(&b.module, &b.name)));
    matching.dedup();
    match matching.as_slice() {
        [symbol] => Ok(Target::Symbol(symbol.clone())),
        [] => Err(format!("no symbol `{target}` in the project")),
        _ => Err(format!(
            "`{target}` names {} symbols; write it as `module:name`",
            matching.len()
        )),
    }
}

/// The symbol a search found, as SAI names it.
fn symbol_of(found: &crate::sai::FoundSymbol) -> Option<SymbolRef> {
    use crate::sai::SymbolAtKind;
    use crate::semantic::SemanticSymbolKind;
    let path = &found.name_range.path;
    let module = path
        .strip_prefix("src/")
        .or_else(|| path.strip_prefix("types/"))
        .and_then(|rest| {
            rest.strip_suffix(".sr")
                .or_else(|| rest.strip_suffix(".srd"))
        })?
        .replace('/', ":");
    let kind = match found.kind {
        SymbolAtKind::Type => SemanticSymbolKind::Type,
        SymbolAtKind::Function => SemanticSymbolKind::Function,
        SymbolAtKind::Value => SemanticSymbolKind::Value,
        SymbolAtKind::Method => SemanticSymbolKind::Method,
        SymbolAtKind::Variant => SemanticSymbolKind::Variant,
        SymbolAtKind::Trait => SemanticSymbolKind::Trait,
        _ => return None,
    };
    let name = match &found.container {
        Some(container) => format!("{container}.{}", found.name),
        None => found.name.clone(),
    };
    Some(SymbolRef { module, name, kind })
}

/// The graph with every page joined.
fn whole(sai: &Sai, params: SymbolGraphParams) -> Result<SymbolGraphResult, String> {
    let mut params = params;
    let mut joined: Option<SymbolGraphResult> = None;
    loop {
        let page = match sai.call(SaiRequest::SymbolGraph(params.clone())) {
            Ok(SaiResponse::SymbolGraph(page)) => page,
            Ok(_) => return Err("SAI answered another method".to_owned()),
            Err(error) => return Err(crate::sai::sai_error(&error)),
        };
        let next = page.meta.continuation.clone();
        match &mut joined {
            Some(result) => {
                result.edges.extend(page.edges);
                result.meta = page.meta;
            }
            None => joined = Some(page),
        }
        match next {
            Some(token) => params.continuation = Some(token),
            None => break,
        }
    }
    joined.ok_or_else(|| "no result".to_owned())
}

/// The edges as a Graphviz `digraph`.
fn dot(edges: &[GraphEdge]) -> String {
    let quote = |text: &str| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""));
    let mut text = String::from("digraph struck {\n");
    for edge in edges {
        let kind = serde_json::to_value(edge.kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let label = match &edge.label {
            Some(label) => format!("{kind} {label}"),
            None => kind,
        };
        text.push_str(&format!(
            "  {} -> {} [label={}];\n",
            quote(&edge.from.label()),
            quote(&edge.to.label()),
            quote(&label)
        ));
    }
    text.push_str("}\n");
    text
}
