//! `tokens.classify`: what each name in a file resolves to, for an
//! editor's semantic highlighting (04 §11.03.16). Each identifier is asked
//! what it names, as `symbol.at` would answer, so the colors agree with
//! hover and definition by construction. Keywords, literals, operators and
//! comments are left to the editor's grammar.

use super::at::{Finder, SymbolAt, SymbolAtKind};
use super::*;
use crate::lexer::{StringPiece, TokenKind};
use crate::resolver::ReferenceTarget;
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TokensClassifyParams {
    /// The file, relative to the project root (`src/main.sr`).
    pub path: String,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TokensClassifyResult {
    /// One per resolved name, by position.
    pub tokens: Vec<ClassifiedToken>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClassifiedToken {
    /// The name as written.
    pub range: SourceRange,
    pub kind: NameKind,
    /// Sorted; absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<NameModifier>,
}

/// What a name resolves to, named as LSP's standard token types.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameKind {
    Namespace,
    Type,
    Interface,
    TypeParameter,
    EnumMember,
    Function,
    Method,
    Parameter,
    Variable,
    Property,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameModifier {
    /// Where the name is declared.
    Declaration,
    /// A local or a parameter the body can't change.
    Readonly,
    /// A prelude or builtin name.
    DefaultLibrary,
}

pub(crate) fn tokens_classify(
    session: &Session,
    params: TokensClassifyParams,
) -> Result<TokensClassifyResult, SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let (checked, snapshot) =
        session.check_unrecorded(project, params.expected_snapshot.as_deref())?;
    let path = normalize_source_path(&params.path).unwrap_or(params.path.clone());
    let Some(module) = checked
        .resolved
        .modules
        .iter()
        .find(|module| module.source_path == path)
    else {
        return Err(SaiCallError::Operation(SaiError::not_found(
            "file.not_found",
            "path",
            params.path,
        )));
    };
    // A file that doesn't parse gets no tokens: its recovered tree drops
    // statements, and the editor's grammar colors it whole.
    let broken = checked.resolved.diagnostics.iter().any(|diagnostic| {
        diagnostic.primary.path == path
            && diagnostic.severity == crate::diagnostic::Severity::Error
            && (diagnostic.code.starts_with('L') || diagnostic.code.starts_with('P'))
    });
    let finder = Finder::brief(&checked, &path, module.source.text());
    let mut tokens: Vec<ClassifiedToken> = if broken {
        Vec::new()
    } else {
        names(&module.source)
            .into_iter()
            .filter_map(|(start, end, namespace)| {
                if namespace {
                    return Some(ClassifiedToken {
                        range: finder_range(&finder, start, end),
                        kind: NameKind::Namespace,
                        modifiers: Vec::new(),
                    });
                }
                classify(&finder, start, end)
            })
            .collect()
    };
    if !broken {
        tokens.extend(imported(&finder, &module.ast));
    }
    tokens.sort_by_key(|token| token.range.start_byte);
    tokens.dedup_by_key(|token| token.range.start_byte);
    Ok(TokensClassifyResult {
        tokens,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

fn finder_range(finder: &Finder, start: usize, end: usize) -> SourceRange {
    SourceRange {
        path: finder.path.to_owned(),
        start_byte: start as u32,
        end_byte: end as u32,
    }
}

/// Every name the file writes, by its bytes, with whether it is a segment
/// of an `import`'s module path: identifier tokens, and the words inside
/// a string literal's parts.
pub(super) fn names(source: &crate::source::SourceFile) -> Vec<(usize, usize, bool)> {
    let lexed = crate::lexer::lex(source);
    let mut names = Vec::new();
    // Inside `import a:b(…)`, before its `(`.
    let mut in_path = false;
    for token in &lexed.tokens {
        let (start, end) = (token.span.start as usize, token.span.end as usize);
        match &token.kind {
            TokenKind::Keyword(crate::lexer::Keyword::Import) => in_path = true,
            TokenKind::Symbol(crate::lexer::Symbol::LeftParen)
            | TokenKind::Symbol(crate::lexer::Symbol::Semicolon) => in_path = false,
            TokenKind::Identifier => names.push((start, end, in_path)),
            TokenKind::InterpolatedString(pieces) => {
                for piece in pieces {
                    let StringPiece::Part(span) = piece else {
                        continue;
                    };
                    // A part's own tokens: the names of its expression,
                    // before its format (06 §15.09.05).
                    let expression = crate::lexer::part_format(source, *span)
                        .map_or(*span, |split| split.expression);
                    let part = crate::lexer::lex_span(source, expression);
                    names.extend(part.tokens.iter().filter_map(|token| {
                        matches!(token.kind, TokenKind::Identifier).then_some((
                            token.span.start as usize,
                            token.span.end as usize,
                            false,
                        ))
                    }));
                }
            }
            _ => {}
        }
    }
    names
}

/// The names an `import` brings in, and their aliases, by what they name
/// in the module they come from.
fn imported(finder: &Finder, ast: &crate::ast::Module) -> Vec<ClassifiedToken> {
    let mut tokens = Vec::new();
    for declaration in &ast.declarations {
        let crate::ast::DeclarationKind::Import(import) = &declaration.kind else {
            continue;
        };
        for item in &import.items {
            let Some(symbol) =
                finder.checked.resolved.symbols.iter().find(|symbol| {
                    symbol.key.module == import.module && symbol.key.name == item.name
                })
            else {
                continue;
            };
            let kind = match symbol.key.kind {
                crate::resolver::SymbolKind::Type => NameKind::Type,
                crate::resolver::SymbolKind::Trait => NameKind::Interface,
                crate::resolver::SymbolKind::Function => NameKind::Function,
                crate::resolver::SymbolKind::Value => NameKind::Variable,
                _ => continue,
            };
            let modifiers = if kind == NameKind::Variable {
                vec![NameModifier::Readonly]
            } else {
                Vec::new()
            };
            let span = SourceRange {
                path: finder.path.to_owned(),
                start_byte: item.span.start,
                end_byte: item.span.end,
            };
            let mut names = vec![item.name.as_str()];
            names.extend(item.alias.as_deref());
            let mut from = span.clone();
            for name in names {
                let Some(start) = finder.first_in(&from, name) else {
                    continue;
                };
                let end = start + name.len();
                tokens.push(ClassifiedToken {
                    range: finder_range(finder, start, end),
                    kind,
                    modifiers: modifiers.clone(),
                });
                from.start_byte = end as u32;
            }
        }
    }
    tokens
}

/// The token of the name at `start..end`, or `None` when it resolved to
/// nothing (04 §11.03.16).
fn classify(finder: &Finder, start: usize, end: usize) -> Option<ClassifiedToken> {
    let target = finder.at(start)?;
    if target.range.start_byte as usize != start || target.range.end_byte as usize != end {
        return None;
    }
    let word = &finder.text[start..end];
    let declaration = target
        .declarations
        .iter()
        .any(|declared| finder.first_in(declared, word) == Some(start));
    let library = target.symbol.as_ref().is_some_and(|symbol| {
        symbol.module == crate::project::PRELUDE_MODULE || symbol.module == "builtin"
    });
    // In `Shape.Circle` the resolver's reference is the whole path: the
    // word before the symbol's own name is its owner type or trait, and
    // any other word is a module.
    if let Some(symbol) = &target.symbol {
        let mut segments = symbol.name.rsplit('.');
        let own = segments.next().unwrap_or_default();
        if own != word {
            let owner = segments.next().filter(|owner| *owner == word);
            let kind = match owner {
                Some(_) => owner_kind(finder, &symbol.module, &symbol.name),
                None => NameKind::Namespace,
            };
            let modifiers = if library && kind != NameKind::Namespace {
                vec![NameModifier::DefaultLibrary]
            } else {
                Vec::new()
            };
            return Some(ClassifiedToken {
                range: target.range,
                kind,
                modifiers,
            });
        }
    }
    let kind = match target.kind {
        SymbolAtKind::Type => NameKind::Type,
        SymbolAtKind::Trait => NameKind::Interface,
        SymbolAtKind::Variant => NameKind::EnumMember,
        SymbolAtKind::Function | SymbolAtKind::Test => NameKind::Function,
        SymbolAtKind::Method => NameKind::Method,
        SymbolAtKind::Value => NameKind::Variable,
        SymbolAtKind::Field => NameKind::Property,
        SymbolAtKind::Local => local_kind(finder, &target),
    };
    let mut modifiers = Vec::new();
    if declaration {
        modifiers.push(NameModifier::Declaration);
    }
    let readonly = match kind {
        NameKind::Parameter | NameKind::Variable | NameKind::Function
            if target.kind == SymbolAtKind::Local =>
        {
            !written_mut(finder, &target)
        }
        NameKind::Variable => true,
        _ => false,
    };
    if readonly {
        modifiers.push(NameModifier::Readonly);
    }
    if library {
        modifiers.push(NameModifier::DefaultLibrary);
    }
    Some(ClassifiedToken {
        range: target.range,
        kind,
        modifiers,
    })
}

/// The kind of the type or trait that owns the member `name` of `module`.
fn owner_kind(finder: &Finder, module: &str, name: &str) -> NameKind {
    let owner = name.rsplit_once('.').map_or(name, |(owner, _)| owner);
    let trait_owner = finder.checked.resolved.symbols.iter().any(|symbol| {
        symbol.key.kind == crate::resolver::SymbolKind::Trait
            && symbol.key.name == owner
            && symbol.key.module.join(":") == module
    });
    if trait_owner {
        NameKind::Interface
    } else {
        NameKind::Type
    }
}

/// A local is a parameter, a `let` or pattern binding, or a type
/// parameter, by the node that declares it; a binding that holds a
/// function is a function.
fn local_kind(finder: &Finder, target: &SymbolAt) -> NameKind {
    let resolved = &finder.checked.resolved;
    let Some(declaration) = target.declarations.first() else {
        return NameKind::Variable;
    };
    let node = resolved
        .locals
        .iter()
        .find(|local| local.declaration == *declaration)
        .map(|local| local.node)
        .or_else(|| {
            resolved
                .references
                .iter()
                .find_map(|reference| match &reference.target {
                    ReferenceTarget::Local {
                        declaration: declared,
                        node,
                        ..
                    } if declared == declaration => Some(*node),
                    _ => None,
                })
        });
    let Some(node) = node else {
        return NameKind::Variable;
    };
    let types = &finder.checked.analysis.types;
    if types.parameter_modes.contains_key(&node) {
        NameKind::Parameter
    } else if resolved.type_parameters.contains_key(&node) {
        NameKind::TypeParameter
    } else if matches!(
        target.r#type,
        Some(
            TypeExpr::Function { .. } | TypeExpr::Closure { .. } | TypeExpr::DynamicFunction { .. }
        )
    ) {
        // Called like a function, so shown as one (04 §11.03.16).
        NameKind::Function
    } else {
        NameKind::Variable
    }
}

/// Whether the local is declared with `mut` before its name: `let mut x`,
/// `mut v: T`, `move mut v`.
fn written_mut(finder: &Finder, target: &SymbolAt) -> bool {
    let Some(declaration) = target.declarations.first() else {
        return false;
    };
    let Some(at) = finder.first_in(declaration, &target.name) else {
        return false;
    };
    let before = finder.text[..at].trim_end();
    before.ends_with("mut")
        && before[..before.len() - 3]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
}
