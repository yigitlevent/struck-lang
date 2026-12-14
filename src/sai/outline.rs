//! `symbol.outline`: the declarations of one file, in source order, for an
//! editor's outline. The file is only parsed, so the outline holds while
//! the project has errors.

use super::at::{word_at, SymbolAtKind};
use super::*;
use crate::ast::{Declaration, DeclarationKind, ExternItem, Function};
use crate::source::{SourceRange, Span};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolOutlineParams {
    /// The file, relative to the project root (`src/main.sr`).
    pub path: String,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolOutlineResult {
    pub symbols: Vec<OutlineSymbol>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineSymbol {
    /// As written: a test's name is the text of its string (05 §13.08).
    pub name: String,
    pub kind: SymbolAtKind,
    /// The whole declaration, its attributes included.
    pub range: SourceRange,
    /// The name in the declaration: a test's string, quotes included.
    pub name_range: SourceRange,
}

pub(crate) fn symbol_outline(
    session: &Session,
    params: SymbolOutlineParams,
) -> Result<SymbolOutlineResult, SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let path = normalize_source_path(&params.path).unwrap_or(params.path.clone());
    // The dependencies' files and the prelude's two texts are modules of
    // the build, outside the project's own.
    let prelude = crate::project::prelude_modules(&project);
    let Some(module) = project
        .modules
        .iter()
        .chain(project.packages.modules())
        .chain(&prelude)
        .find(|module| module.source_path == path)
    else {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "file.not_found",
            "path",
            params.path,
        )));
    };
    let outline = Outline {
        path: &path,
        text: module.source.text(),
    };
    let parsed = crate::parser::parse(&module.source);
    let mut symbols = Vec::new();
    for declaration in &parsed.module.declarations {
        outline.declaration(declaration, &mut symbols);
    }
    let snapshot = super::helpers::snapshot(&project);
    Ok(SymbolOutlineResult {
        symbols,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

pub(super) struct Outline<'a> {
    pub(super) path: &'a str,
    pub(super) text: &'a str,
}

impl Outline<'_> {
    pub(super) fn declaration(&self, declaration: &Declaration, symbols: &mut Vec<OutlineSymbol>) {
        let start = declaration
            .attributes
            .iter()
            .map(|attribute| attribute.span.start)
            .fold(declaration.span.start, u32::min);
        let span = Span {
            start,
            end: declaration.span.end,
        };
        match &declaration.kind {
            DeclarationKind::Type(ty) => self.named(&ty.name, SymbolAtKind::Type, span, symbols),
            DeclarationKind::Trait(tr) => self.named(&tr.name, SymbolAtKind::Trait, span, symbols),
            DeclarationKind::Binding(binding) => {
                self.named(&binding.name, SymbolAtKind::Value, span, symbols)
            }
            DeclarationKind::Function(function) => {
                self.function(function, SymbolAtKind::Function, span, symbols)
            }
            DeclarationKind::Impl(implementation) => {
                for method in &implementation.methods {
                    self.function(method, SymbolAtKind::Method, method.span, symbols);
                }
            }
            DeclarationKind::Extern(block) => {
                for item in &block.items {
                    match item {
                        ExternItem::Function(function) => self.named(
                            &function.name,
                            SymbolAtKind::Function,
                            function.span,
                            symbols,
                        ),
                        ExternItem::Data(data) => {
                            self.named(&data.name, SymbolAtKind::Value, data.span, symbols)
                        }
                    }
                }
            }
            DeclarationKind::Import(_) => {}
        }
    }

    fn function(
        &self,
        function: &Function,
        kind: SymbolAtKind,
        span: Span,
        symbols: &mut Vec<OutlineSymbol>,
    ) {
        match &function.test {
            Some((name, name_span)) => symbols.push(OutlineSymbol {
                name: name.clone(),
                kind: SymbolAtKind::Test,
                range: self.range(span),
                name_range: self.range(*name_span),
            }),
            None => self.named(&function.name, kind, span, symbols),
        }
    }

    /// A declaration whose name is its first whole word `name` in `span`.
    pub(super) fn named(
        &self,
        name: &str,
        kind: SymbolAtKind,
        span: Span,
        symbols: &mut Vec<OutlineSymbol>,
    ) {
        let (from, to) = (
            span.start as usize,
            (span.end as usize).min(self.text.len()),
        );
        let at = self
            .text
            .get(from..to)
            .and_then(|inside| {
                inside
                    .match_indices(name)
                    .map(|(at, _)| from + at)
                    .find(|&at| word_at(self.text, at) == Some((at, at + name.len())))
            })
            .unwrap_or(from);
        symbols.push(OutlineSymbol {
            name: name.to_owned(),
            kind,
            range: self.range(span),
            name_range: self.range(Span {
                start: at as u32,
                end: (at + name.len()).min(to) as u32,
            }),
        });
    }

    fn range(&self, span: Span) -> SourceRange {
        SourceRange {
            path: self.path.to_owned(),
            start_byte: span.start,
            end_byte: span.end,
        }
    }
}
