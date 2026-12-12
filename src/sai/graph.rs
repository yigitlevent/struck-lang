//! `symbol.graph`: the project as nodes and kinded edges (05 §13.04
//! "Symbol graph"). Each name in a project file is asked what it names, as
//! `symbol.at` answers, so an edge and a reference never disagree; the
//! impls, variants, instantiations and imports come from the checker's
//! records.

use super::at::{Finder, SymbolAtKind};
use super::*;
use crate::ast::DeclarationKind;
use crate::resolver::{ReferenceTarget, ResolvedModule};
use crate::semantic::SemanticSymbolKind;
use crate::source::SourceRange;
use crate::typecheck::{Generic, Type};
use std::collections::VecDeque;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolGraphParams {
    /// The symbol whose edges are wanted; with neither this nor `module`,
    /// the whole project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<SymbolRef>,
    /// The module whose symbols' edges are wanted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    /// How many edges away from the start to go; 1 by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Which way to follow edges; `both` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// Only these kinds of edge; every kind by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<Vec<EdgeKind>>,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<SourceOverlay>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<OutputBudgetRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Edges that end at a node reached.
    In,
    /// Edges that start at a node reached.
    Out,
    Both,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// Names a function or a method: a call, or the function as a value.
    Call,
    /// Reads or writes a module's `let` value.
    Value,
    /// Names a type or a trait.
    TypeUse,
    /// Reads or writes a field of the type it ends at; `label` is the field.
    Field,
    /// A type implements the trait.
    Implements,
    /// A union declares the variant, or code names it.
    Variant,
    /// A generic is used with these type arguments.
    Instantiation,
    /// A module imports from the module.
    Import,
}

impl EdgeKind {
    fn name(self) -> &'static str {
        match self {
            EdgeKind::Call => "call",
            EdgeKind::Value => "value",
            EdgeKind::TypeUse => "type_use",
            EdgeKind::Field => "field",
            EdgeKind::Implements => "implements",
            EdgeKind::Variant => "variant",
            EdgeKind::Instantiation => "instantiation",
            EdgeKind::Import => "import",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "node", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphNode {
    Module {
        module: String,
    },
    Symbol {
        symbol: SymbolRef,
    },
    /// A `test "name" { … }` block, by its written name.
    Test {
        module: String,
        name: String,
    },
    /// A generic with type arguments: `first<i32>`.
    Instantiation {
        generic: SymbolRef,
        written: String,
    },
}

impl GraphNode {
    /// The order nodes sort in, and their identity.
    pub(crate) fn key(&self) -> String {
        match self {
            GraphNode::Module { module } => format!("0 {module}"),
            GraphNode::Symbol { symbol } => {
                format!("1 {} {} {:?}", symbol.module, symbol.name, symbol.kind)
            }
            GraphNode::Test { module, name } => format!("2 {module} {name}"),
            GraphNode::Instantiation { generic, written } => {
                format!("3 {} {written}", generic.module)
            }
        }
    }

    /// The module the node belongs to.
    pub(crate) fn module(&self) -> &str {
        match self {
            GraphNode::Module { module } | GraphNode::Test { module, .. } => module,
            GraphNode::Symbol { symbol } => &symbol.module,
            GraphNode::Instantiation { generic, .. } => &generic.module,
        }
    }

    /// A short name for a picture of the graph: `main:first`.
    pub(crate) fn label(&self) -> String {
        match self {
            GraphNode::Module { module } => module.clone(),
            GraphNode::Symbol { symbol } => format!("{}:{}", symbol.module, symbol.name),
            GraphNode::Test { module, name } => format!("{module}:test \"{name}\""),
            GraphNode::Instantiation { generic, written } => {
                format!("{}:{written}", generic.module)
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEdge {
    pub from: GraphNode,
    pub to: GraphNode,
    pub kind: EdgeKind,
    /// The field of a `field` edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// How many places make the edge.
    pub count: u32,
    /// The first of them; `null` for an edge no one place makes.
    pub range: Option<SourceRange>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphSummary {
    /// The nodes the selected edges touch.
    pub nodes: u32,
    /// The selected edges, all pages together.
    pub edges: u32,
    /// The selected edges by kind.
    pub kinds: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolGraphResult {
    /// The whole selection, whatever the page holds.
    pub summary: GraphSummary,
    /// By `from`, then `to`, then kind and label.
    pub edges: Vec<GraphEdge>,
    pub meta: ResultMeta,
}

pub(crate) fn symbol_graph(
    session: &Session,
    params: SymbolGraphParams,
) -> Result<SymbolGraphResult, SaiCallError> {
    if params.symbol.is_some() && params.module.is_some() {
        return Err(SaiCallError::InvalidParams(
            "give `symbol` or `module`, not both".to_owned(),
        ));
    }
    let original = serde_json::to_value(&params).map_err(super::helpers::internal_error)?;
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources.clone() {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let all = project_graph(&checked);
    let kinds = params.edges.clone();
    let wanted = |edge: &GraphEdge| {
        kinds
            .as_ref()
            .is_none_or(|kinds| kinds.contains(&edge.kind))
    };
    let edges: Vec<GraphEdge> = all.into_iter().filter(|edge| wanted(edge)).collect();
    let start: Option<Vec<GraphNode>> = if let Some(symbol) = &params.symbol {
        if !checked
            .model
            .symbols
            .iter()
            .any(|info| info.symbol == *symbol)
        {
            return Err(SaiCallError::Operation(SaiError::new(
                "symbol.not_found",
                json!({ "module": symbol.module, "name": symbol.name }),
            )));
        }
        Some(vec![GraphNode::Symbol {
            symbol: symbol.clone(),
        }])
    } else if let Some(module) = &params.module {
        if !super::helpers::module_exists(&checked.model, module) {
            return Err(SaiCallError::Operation(SaiError::not_found(
                "module.not_found",
                "module",
                module.clone(),
            )));
        }
        let mut nodes = vec![GraphNode::Module {
            module: module.clone(),
        }];
        for edge in &edges {
            for node in [&edge.from, &edge.to] {
                if node.module() == module && !nodes.contains(node) {
                    nodes.push(node.clone());
                }
            }
        }
        Some(nodes)
    } else {
        None
    };
    let selected = match start {
        Some(start) => around(
            &edges,
            &start,
            params.depth.unwrap_or(1),
            params.direction.unwrap_or(Direction::Both),
        ),
        None => edges,
    };
    let summary = summary(&selected);
    let data = json!({ "summary": summary, "edges": selected });
    super::helpers::output_options(
        "symbol.graph",
        &original,
        &session.query(params.output_budget, params.continuation, Some(&snapshot)),
        data,
    )
}

/// The edges within `depth` steps of `start`, following `direction`.
fn around(
    edges: &[GraphEdge],
    start: &[GraphNode],
    depth: u32,
    direction: Direction,
) -> Vec<GraphEdge> {
    let mut reached: BTreeMap<String, u32> = start.iter().map(|node| (node.key(), 0)).collect();
    let mut queue: VecDeque<(String, u32)> = start.iter().map(|node| (node.key(), 0)).collect();
    let mut taken = BTreeSet::new();
    while let Some((node, distance)) = queue.pop_front() {
        if distance >= depth {
            continue;
        }
        for (index, edge) in edges.iter().enumerate() {
            let from = edge.from.key();
            let to = edge.to.key();
            let next = match direction {
                Direction::Out if from == node => to,
                Direction::In if to == node => from,
                Direction::Both if from == node => to,
                Direction::Both if to == node => from,
                _ => continue,
            };
            taken.insert(index);
            if !reached.contains_key(&next) {
                reached.insert(next.clone(), distance + 1);
                queue.push_back((next, distance + 1));
            }
        }
    }
    taken
        .into_iter()
        .map(|index| edges[index].clone())
        .collect()
}

fn summary(edges: &[GraphEdge]) -> GraphSummary {
    let mut nodes = BTreeSet::new();
    let mut kinds = BTreeMap::new();
    for edge in edges {
        nodes.insert(edge.from.key());
        nodes.insert(edge.to.key());
        *kinds.entry(edge.kind.name().to_owned()).or_insert(0) += 1;
    }
    GraphSummary {
        nodes: nodes.len() as u32,
        edges: edges.len() as u32,
        kinds,
    }
}

/// Every edge of the project's own files, sorted, one per `from`, `to`,
/// kind and label.
pub(crate) fn project_graph(checked: &CheckedProject) -> Vec<GraphEdge> {
    let mut edges: BTreeMap<(String, String, EdgeKind, Option<String>), GraphEdge> =
        BTreeMap::new();
    for site in project_sites(checked) {
        let Site {
            from,
            to,
            kind,
            label,
            range,
        } = site;
        let key = (from.key(), to.key(), kind, label.clone());
        let edge = edges.entry(key).or_insert_with(|| GraphEdge {
            from,
            to,
            kind,
            label,
            count: 0,
            range: None,
        });
        edge.count += 1;
        let earlier = match (&edge.range, &range) {
            (None, Some(_)) => true,
            (Some(have), Some(new)) => (&new.path, new.start_byte) < (&have.path, have.start_byte),
            _ => false,
        };
        if earlier {
            edge.range = range;
        }
    }
    edges.into_values().collect()
}

/// One place that makes an edge, or an edge no one place makes.
pub(crate) struct Site {
    pub from: GraphNode,
    pub to: GraphNode,
    pub kind: EdgeKind,
    pub label: Option<String>,
    pub range: Option<SourceRange>,
}

/// Every place of the project's own files that makes an edge, unsorted.
pub(crate) fn project_sites(checked: &CheckedProject) -> Vec<Site> {
    let resolved = &checked.resolved;
    let own = |module: &ResolvedModule| !module.source_path.starts_with('<');
    let project_modules: BTreeSet<&Vec<String>> = resolved
        .modules
        .iter()
        .filter(|module| own(module))
        .map(|module| &module.module_path)
        .collect();
    let in_project = |key: &SymbolKey| project_modules.contains(&key.module);
    let types = type_declarations(checked);
    let mut sites: Vec<Site> = Vec::new();
    for module in resolved.modules.iter().filter(|module| own(module)) {
        let enclosing = enclosing_declarations(checked, module);
        let finder = Finder::brief(checked, &module.source_path, module.source.text());
        for (start, _, namespace) in super::tokens::names(&module.source) {
            if namespace {
                continue;
            }
            let Some(from) = innermost(&enclosing, start) else {
                continue;
            };
            let Some(found) = finder.at(start) else {
                continue;
            };
            let declared_here = found
                .declarations
                .iter()
                .any(|declared| finder.first_in(declared, &found.name) == Some(start));
            if declared_here {
                continue;
            }
            let (to, kind, label) = match (found.kind, &found.symbol) {
                (SymbolAtKind::Function | SymbolAtKind::Method, Some(symbol)) => {
                    (symbol_node(symbol), EdgeKind::Call, None)
                }
                (SymbolAtKind::Value, Some(symbol)) => (symbol_node(symbol), EdgeKind::Value, None),
                (SymbolAtKind::Type | SymbolAtKind::Trait, Some(symbol)) => {
                    (symbol_node(symbol), EdgeKind::TypeUse, None)
                }
                (SymbolAtKind::Variant, Some(symbol)) => {
                    (symbol_node(symbol), EdgeKind::Variant, None)
                }
                (SymbolAtKind::Field, _) => {
                    let Some(owner) = found
                        .declarations
                        .first()
                        .and_then(|declared| owner_of(&types, declared))
                    else {
                        continue;
                    };
                    (
                        GraphNode::Symbol {
                            symbol: symbol_ref(owner),
                        },
                        EdgeKind::Field,
                        Some(found.name.clone()),
                    )
                }
                _ => continue,
            };
            // A primitive is no declaration, so no node.
            if *from == to || to.module() == "builtin" {
                continue;
            }
            sites.push(site(from.clone(), to, kind, label, Some(found.range)));
        }
    }
    // A type implements a trait.
    for implementation in &checked.analysis.types.implementations {
        let Type::Named(target, _) = &implementation.target else {
            continue;
        };
        if !in_project(target) && !in_project(&implementation.trait_key) {
            continue;
        }
        sites.push(site(
            GraphNode::Symbol {
                symbol: symbol_ref(target),
            },
            GraphNode::Symbol {
                symbol: symbol_ref(&implementation.trait_key),
            },
            EdgeKind::Implements,
            None,
            None,
        ));
    }
    // A union declares its variants.
    for symbol in &resolved.symbols {
        if symbol.key.kind != SymbolKind::Variant || !in_project(&symbol.key) {
            continue;
        }
        let Some((owner, _)) = symbol.key.split_member() else {
            continue;
        };
        let union = SymbolKey {
            module: symbol.key.module.clone(),
            name: owner.to_owned(),
            kind: SymbolKind::Type,
        };
        sites.push(site(
            GraphNode::Symbol {
                symbol: symbol_ref(&union),
            },
            GraphNode::Symbol {
                symbol: symbol_ref(&symbol.key),
            },
            EdgeKind::Variant,
            None,
            symbol.declaration.clone(),
        ));
    }
    // A generic is used with type arguments.
    for instantiation in &checked.analysis.types.instantiations {
        let Generic::Symbol(key) = &instantiation.generic else {
            continue;
        };
        if !in_project(key) {
            continue;
        }
        let arguments = instantiation
            .arguments
            .iter()
            .map(|argument| {
                crate::typecheck::source_type(argument)
                    .unwrap_or_else(|| crate::typecheck::display_type(argument))
            })
            .collect::<Vec<_>>();
        let generic = symbol_ref(key);
        sites.push(site(
            GraphNode::Symbol {
                symbol: generic.clone(),
            },
            GraphNode::Instantiation {
                written: format!("{}<{}>", key.name, arguments.join(", ")),
                generic,
            },
            EdgeKind::Instantiation,
            None,
            None,
        ));
    }
    // A module imports from another.
    for edge in super::imports::import_edges(resolved) {
        sites.push(site(
            GraphNode::Module { module: edge.from },
            GraphNode::Module {
                module: edge.import.module,
            },
            EdgeKind::Import,
            None,
            Some(edge.import.range),
        ));
    }
    sites
}

fn site(
    from: GraphNode,
    to: GraphNode,
    kind: EdgeKind,
    label: Option<String>,
    range: Option<SourceRange>,
) -> Site {
    Site {
        from,
        to,
        kind,
        label,
        range,
    }
}

fn symbol_ref(key: &SymbolKey) -> SymbolRef {
    SymbolRef {
        module: key.module.join(":"),
        name: key.name.clone(),
        kind: match key.kind {
            SymbolKind::Type => SemanticSymbolKind::Type,
            SymbolKind::Function => SemanticSymbolKind::Function,
            SymbolKind::Value => SemanticSymbolKind::Value,
            SymbolKind::Method => SemanticSymbolKind::Method,
            SymbolKind::Variant => SemanticSymbolKind::Variant,
            SymbolKind::Trait => SemanticSymbolKind::Trait,
        },
    }
}

fn symbol_node(symbol: &SymbolRef) -> GraphNode {
    GraphNode::Symbol {
        symbol: symbol.clone(),
    }
}

/// A declaration's bytes in its file and the node it is.
pub(crate) type Enclosing = (u32, u32, GraphNode);

/// The declarations of a module that a name can be written in.
pub(crate) fn enclosing_declarations(
    checked: &CheckedProject,
    module: &ResolvedModule,
) -> Vec<Enclosing> {
    let path = &module.module_path;
    let key = |name: &str, kind: SymbolKind| SymbolKey {
        module: path.clone(),
        name: name.to_owned(),
        kind,
    };
    let node = |key: &SymbolKey| GraphNode::Symbol {
        symbol: symbol_ref(key),
    };
    let mut found = Vec::new();
    for declaration in &module.ast.declarations {
        let span = declaration.span;
        match &declaration.kind {
            DeclarationKind::Function(function) => {
                let node = match &function.test {
                    Some((name, _)) => GraphNode::Test {
                        module: path.join(":"),
                        name: name.clone(),
                    },
                    None => node(&key(&function.name, SymbolKind::Function)),
                };
                found.push((span.start, span.end, node));
            }
            DeclarationKind::Binding(binding) => {
                found.push((
                    span.start,
                    span.end,
                    node(&key(&binding.name, SymbolKind::Value)),
                ));
            }
            DeclarationKind::Type(declared) => {
                found.push((
                    span.start,
                    span.end,
                    node(&key(&declared.name, SymbolKind::Type)),
                ));
            }
            DeclarationKind::Trait(declared) => {
                let owner = key(&declared.name, SymbolKind::Trait);
                found.push((span.start, span.end, node(&owner)));
                for method in &declared.methods {
                    found.push((
                        method.span.start,
                        method.span.end,
                        node(&owner.member(&method.name, SymbolKind::Method)),
                    ));
                }
            }
            DeclarationKind::Impl(block) => {
                let Some(ReferenceTarget::Global(owner)) = checked
                    .resolved
                    .reference_index
                    .get(&module.key(block.target.id))
                else {
                    continue;
                };
                found.push((span.start, span.end, node(owner)));
                for method in &block.methods {
                    found.push((
                        method.span.start,
                        method.span.end,
                        node(&owner.member(&method.name, SymbolKind::Method)),
                    ));
                }
            }
            DeclarationKind::Import(_) | DeclarationKind::Extern(_) => {}
        }
    }
    found
}

/// The smallest declaration that holds the byte `offset`.
pub(super) fn innermost(enclosing: &[Enclosing], offset: usize) -> Option<&GraphNode> {
    let offset = offset as u32;
    enclosing
        .iter()
        .filter(|(start, end, _)| *start <= offset && offset < *end)
        .min_by_key(|(start, end, _)| end - start)
        .map(|(_, _, node)| node)
}

/// Every type declaration's range, prelude included, with its key: a
/// field belongs to the type whose declaration holds it.
fn type_declarations(checked: &CheckedProject) -> Vec<(SourceRange, SymbolKey)> {
    let mut found = Vec::new();
    for module in &checked.resolved.modules {
        for declaration in &module.ast.declarations {
            if let DeclarationKind::Type(declared) = &declaration.kind {
                found.push((
                    module.source.range(declaration.span),
                    SymbolKey {
                        module: module.module_path.clone(),
                        name: declared.name.clone(),
                        kind: SymbolKind::Type,
                    },
                ));
            }
        }
    }
    found
}

fn owner_of<'a>(
    types: &'a [(SourceRange, SymbolKey)],
    field: &SourceRange,
) -> Option<&'a SymbolKey> {
    types
        .iter()
        .find(|(range, _)| {
            range.path == field.path
                && range.start_byte <= field.start_byte
                && field.end_byte <= range.end_byte
        })
        .map(|(_, key)| key)
}
