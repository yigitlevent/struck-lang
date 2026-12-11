//! `symbol.implementations`: the impls of a trait, or of one of its
//! methods, for an editor's go to implementation (04 §11.03.15). It reads
//! the checked project; nothing is kept between requests.

use super::outline::Outline;
use super::*;
use crate::ast::{DeclarationKind, ImplDeclaration, TypeExpression};
use crate::project::ModuleKind;
use crate::resolver::{ReferenceTarget, ResolvedModule};
use crate::semantic::SemanticSymbolKind;
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolImplementationsParams {
    /// A trait, or a trait's method as `Trait.method` of kind `method`.
    pub symbol: SymbolRef,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolImplementationsResult {
    /// By path, then position.
    pub implementations: Vec<Implementation>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Implementation {
    /// The type the impl is for, as its `.srd` section writes it
    /// (`Pair<T>`).
    #[serde(rename = "type")]
    pub r#type: String,
    /// The trait the `.srd` section names, or the method's name where an
    /// impl writes the method.
    pub range: SourceRange,
    /// The impl inherits the trait's default body of the method.
    pub inherited: bool,
}

pub(crate) fn symbol_implementations(
    session: &Session,
    params: SymbolImplementationsParams,
) -> Result<SymbolImplementationsResult, SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let implementations = implementations_of(&checked, &params.symbol);
    Ok(SymbolImplementationsResult {
        implementations,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

/// A `when` section of a trait: the module it is in and its block.
type Section<'a> = (&'a ResolvedModule, &'a ImplDeclaration, &'a TypeExpression);

fn implementations_of(checked: &CheckedProject, symbol: &SymbolRef) -> Vec<Implementation> {
    let module = symbol
        .module
        .split(':')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let (trait_name, method) = match symbol.kind {
        SemanticSymbolKind::Trait => (symbol.name.as_str(), None),
        SemanticSymbolKind::Method => match symbol.name.rsplit_once('.') {
            Some((owner, method)) => (owner, Some(method)),
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let key = SymbolKey {
        module: module.clone(),
        name: trait_name.to_owned(),
        kind: SymbolKind::Trait,
    };
    let resolved = &checked.resolved;
    if let Some(method) = method {
        let declares = resolved
            .modules
            .iter()
            .filter(|candidate| candidate.module_path == module)
            .flat_map(|candidate| &candidate.ast.declarations)
            .any(|declaration| match &declaration.kind {
                DeclarationKind::Trait(declared) => {
                    declared.name == trait_name
                        && declared.methods.iter().any(|found| found.name == method)
                }
                _ => false,
            });
        if !declares {
            return Vec::new();
        }
    }
    // Every section naming the trait, in the project's own files.
    let sections = resolved
        .modules
        .iter()
        .filter(|candidate| !candidate.source_path.starts_with('<'))
        .flat_map(|candidate| {
            candidate
                .ast
                .declarations
                .iter()
                .filter_map(move |declaration| match &declaration.kind {
                    DeclarationKind::Impl(block) if block.section => block
                        .trait_ref
                        .as_ref()
                        .map(|trait_ref| (candidate, block, trait_ref)),
                    _ => None,
                })
        })
        .filter(|(candidate, _, trait_ref)| {
            resolved.reference_index.get(&candidate.key(trait_ref.id))
                == Some(&ReferenceTarget::Global(key.clone()))
        })
        .collect::<Vec<Section>>();
    let mut found = Vec::new();
    for (schema, block, trait_ref) in &sections {
        if schema.kind != ModuleKind::Schema {
            continue;
        }
        let ty = written(&block.target);
        let at_section = Implementation {
            r#type: ty.clone(),
            range: schema.source.range(trait_ref.path_span),
            inherited: false,
        };
        let Some(method) = method else {
            found.push(at_section);
            continue;
        };
        // The `.sr` section of the same impl that writes the method.
        let body = sections
            .iter()
            .filter(|(code, other, _)| {
                code.kind == ModuleKind::Code
                    && code.module_path == schema.module_path
                    && written(&other.target) == ty
            })
            .find_map(|(code, other, _)| {
                let function = other.methods.iter().find(|found| found.name == method)?;
                Some(name_range(code, &function.name, function.span))
            });
        found.push(match body {
            Some(range) => Implementation {
                r#type: ty,
                range,
                inherited: false,
            },
            None => Implementation {
                inherited: true,
                ..at_section
            },
        });
    }
    found.sort_by(|a, b| {
        (&a.range.path, a.range.start_byte).cmp(&(&b.range.path, b.range.start_byte))
    });
    found
}

/// A type as written: its path and its arguments (`Pair<T>`).
fn written(ty: &TypeExpression) -> String {
    let path = ty.path.join(".");
    if ty.arguments.is_empty() {
        return path;
    }
    let arguments = ty.arguments.iter().map(written).collect::<Vec<_>>();
    format!("{path}<{}>", arguments.join(", "))
}

/// Where `name` is written in the declaration at `span`.
fn name_range(module: &ResolvedModule, name: &str, span: crate::source::Span) -> SourceRange {
    let outline = Outline {
        path: &module.source_path,
        text: module.source.text(),
    };
    let mut symbols = Vec::new();
    outline.named(name, super::at::SymbolAtKind::Method, span, &mut symbols);
    symbols.remove(0).name_range
}
