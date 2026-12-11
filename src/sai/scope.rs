//! `scope.names`: the names an editor can complete at a cursor.
//!
//! Text being typed seldom parses: `p.` or `p.su` ends no statement. The
//! word under the cursor, and the `.` before it, are blanked before the
//! check; while the file still doesn't parse, the blank becomes `;` (after
//! a `.`), or `0`, `0;`, then `;`: each edit is only parsed, and the one
//! with the fewest syntax errors is checked. The
//! names then come from the checker's records of that text: the locals
//! the resolver saw in scope, the receiver's type, the scrutinee's type.

use super::at::{named, word_at};
use super::helpers::project_error;
use super::*;
use crate::ast::{
    DeclarationKind, Expression, ExpressionKind, PatternKind, TypeDefinition, Visitor,
};
use crate::resolver::{ReferenceTarget, ResolvedModule, SymbolKind};
use crate::semantic::{type_expr_text, SemanticSymbolKind};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeNamesParams {
    /// The file, relative to the project root (`src/main.sr`).
    pub path: String,
    /// A byte offset into the file's text: the cursor.
    pub offset: u32,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeNamesResult {
    pub context: ScopeContext,
    /// Sorted by name; empty when the checker has no record to answer from.
    pub names: Vec<ScopeName>,
    /// The snapshot of the text as checked, with the word under the
    /// cursor blanked.
    pub meta: ResultMeta,
}

/// Where the cursor is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeContext {
    /// In a body or at the top level: locals, then the module's names,
    /// its imports and the prelude's.
    Scope,
    /// After a `.`: a value's fields and methods, or a type's variants
    /// and functions.
    Member,
    /// Between the arms of a `match`: the variants no arm lists yet.
    MatchArm,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeName {
    /// As it would be written: `p`, `sum`, `Shape.Circle`.
    pub name: String,
    pub kind: SymbolAtKind,
    /// Its type as text (`main:Point`, `Fn(i32) -> i32`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The project symbol, for a global, a method or a variant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<SymbolRef>,
}

pub(crate) fn scope_names(
    session: &Session,
    params: ScopeNamesParams,
) -> Result<ScopeNamesResult, SaiCallError> {
    let mut project = session.load_project()?;
    if let Some(overlays) = params.sources {
        super::handlers::apply_overlays(&mut project, overlays)?;
    }
    let path = normalize_source_path(&params.path).unwrap_or(params.path.clone());
    let Some(source) = project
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
    let text = source.source.text().to_owned();
    let mut offset = (params.offset as usize).min(text.len());
    // An offset inside a character means the character's start.
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    // The word being typed, and whether a `.` comes before it.
    // A word that starts at the cursor isn't being typed.
    let (start, end) = match word_at(&text, offset) {
        Some((start, end)) if start < offset => (start, end),
        _ => (offset, offset),
    };
    let dot = (start > 0 && text.as_bytes()[start - 1] == b'.').then(|| start - 1);
    let from = dot.unwrap_or(start);

    // After a `.`, a `0` would join the receiver's name (`p0`).
    let stops: &[&str] = if dot.is_some() {
        &[" ", ";"]
    } else {
        &[" ", "0", "0;", ";"]
    };
    // Each edit is only parsed; the one with the fewest syntax errors (the
    // first with none) is checked. The rest of the file's own errors are
    // the same for every edit.
    let mut best: Option<(usize, ModuleSource)> = None;
    for stop in stops {
        let mut edited = text.clone();
        let blank = match (end > from, *stop) {
            (true, _) => format!(
                "{stop}{}",
                " ".repeat((end - from).saturating_sub(stop.len()))
            ),
            (false, " ") => String::new(),
            // Nothing typed yet: `let x = ` still needs a value.
            (false, stop) => stop.to_owned(),
        };
        edited.replace_range(from..end, &blank);
        let module = ModuleSource::new(&path, edited)
            .map_err(|error| SaiCallError::Operation(project_error(error)))?;
        let errors = crate::parser::parse(&module.source)
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .count();
        if best.as_ref().is_none_or(|(fewest, _)| errors < *fewest) {
            best = Some((errors, module));
        }
        if errors == 0 {
            break;
        }
    }
    let (_, module) = best.expect("one edit was parsed");
    let mut attempt = project;
    attempt
        .modules
        .retain(|candidate| candidate.source_path != path);
    attempt.modules.push(module);
    attempt
        .modules
        .sort_by(|left, right| left.source_path.cmp(&right.source_path));
    let (checked, snapshot) = session.check_unrecorded(attempt, None)?;
    let names = Names {
        checked: &checked,
        path: &path,
        text: &text,
    };
    // A `.` with no receiver before it, between a `match`'s arms, starts a
    // variant pattern (06 §15.05).
    let leading = dot.filter(|&dot| {
        text[..dot]
            .trim_end()
            .ends_with(|character: char| matches!(character, '{' | '}' | ','))
    });
    let (context, mut names) = match dot {
        Some(dot) => match leading.and_then(|_| names.missing_variants(dot)) {
            Some(variants) => (
                ScopeContext::MatchArm,
                variants
                    .into_iter()
                    .map(|mut name| {
                        name.name = name.name.rsplit('.').next().unwrap_or_default().to_owned();
                        name
                    })
                    .collect(),
            ),
            None => (ScopeContext::Member, names.members(dot)),
        },
        None => match names.missing_variants(from) {
            Some(variants) => (ScopeContext::MatchArm, variants),
            None => (ScopeContext::Scope, names.in_scope(from)),
        },
    };
    names.sort_by(|left, right| left.name.cmp(&right.name));
    names.dedup_by(|left, right| left.name == right.name && left.kind == right.kind);
    Ok(ScopeNamesResult {
        context,
        names,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

struct Names<'a> {
    checked: &'a CheckedProject,
    path: &'a str,
    /// The file as the editor has it; the same as the checked text before
    /// the word being typed.
    text: &'a str,
}

impl Names<'_> {
    fn module(&self) -> Option<&ResolvedModule> {
        self.checked
            .resolved
            .modules
            .iter()
            .find(|module| module.source_path == self.path)
    }

    /// Locals visible at `offset`, then the module's own names, its
    /// imports and the prelude's.
    fn in_scope(&self, offset: usize) -> Vec<ScopeName> {
        let offset = offset as u32;
        let mut locals = self
            .checked
            .resolved
            .locals
            .iter()
            .filter(|local| {
                let declaration = &local.declaration;
                // `this` and a recursive function's own name are declared
                // by the whole function: visible all through it.
                let whole = declaration.end_byte >= local.scope_end;
                declaration.path == self.path
                    && declaration.start_byte <= offset
                    && offset <= local.scope_end
                    && (whole || declaration.end_byte <= offset)
            })
            .collect::<Vec<_>>();
        // The innermost declaration of a name hides the others.
        locals.sort_by_key(|local| std::cmp::Reverse(local.declaration.start_byte));
        let mut seen = std::collections::BTreeSet::new();
        let types = &self.checked.analysis.types;
        let mut names = locals
            .into_iter()
            .filter(|local| seen.insert(local.name.clone()))
            .map(|local| ScopeName {
                name: local.name.clone(),
                kind: SymbolAtKind::Local,
                detail: types
                    .local_types
                    .get(&local.node)
                    .and_then(|ty| crate::semantic::type_expr(types, ty))
                    .map(|ty| type_expr_text(&ty)),
                symbol: None,
            })
            .collect::<Vec<_>>();

        let here = self
            .module()
            .map(|module| module.module_path.join(":"))
            .unwrap_or_default();
        let imports = self.imports();
        for info in &self.checked.model.symbols {
            let symbol = &info.symbol;
            if !matches!(
                symbol.kind,
                SemanticSymbolKind::Type
                    | SemanticSymbolKind::Function
                    | SemanticSymbolKind::Value
                    | SemanticSymbolKind::Trait
            ) || symbol.name.contains('.')
                || seen.contains(&symbol.name)
            {
                continue;
            }
            if let Some(name) = self.visible_as(info, &here, &imports) {
                names.push(self.global(name, info));
            }
        }
        names
    }

    /// The name this file sees a global by: its own, an import's alias,
    /// or the prelude's and builtins' (every one of theirs is in scope).
    fn visible_as(
        &self,
        info: &crate::semantic::SymbolInfo,
        here: &str,
        imports: &std::collections::BTreeMap<(String, String), String>,
    ) -> Option<String> {
        let symbol = &info.symbol;
        if symbol.module == here
            || matches!(
                symbol.module.as_str(),
                crate::project::PRELUDE_MODULE | "builtin"
            )
        {
            Some(symbol.name.clone())
        } else {
            imports
                .get(&(symbol.module.clone(), symbol.name.clone()))
                .cloned()
        }
    }

    /// `import geometry:{ area as size }` names `area` as `size`.
    fn imports(&self) -> std::collections::BTreeMap<(String, String), String> {
        self.module()
            .map(|module| {
                module
                    .ast
                    .declarations
                    .iter()
                    .filter_map(|declaration| match &declaration.kind {
                        DeclarationKind::Import(import) => Some(import),
                        _ => None,
                    })
                    .flat_map(|import| {
                        import.items.iter().map(|item| {
                            (
                                (import.module.join(":"), item.name.clone()),
                                item.alias.clone().unwrap_or(item.name.clone()),
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The type a name written just before `dot` names, as this file sees
    /// it: `Vec` in `Vec.`, even when `Vec.` alone doesn't resolve.
    fn type_named_before(&self, dot: usize) -> Option<(String, String)> {
        let (start, end) = word_at(self.text, dot)?;
        if end != dot || (start > 0 && self.text.as_bytes()[start - 1] == b'.') {
            return None;
        }
        let word = &self.text[start..end];
        let here = self
            .module()
            .map(|module| module.module_path.join(":"))
            .unwrap_or_default();
        let imports = self.imports();
        self.checked
            .model
            .symbols
            .iter()
            .filter(|info| info.symbol.kind == SemanticSymbolKind::Type)
            .find(|info| self.visible_as(info, &here, &imports).as_deref() == Some(word))
            .map(|info| (info.symbol.module.clone(), info.symbol.name.clone()))
    }

    /// After the `.` at `dot`: a type's variants and functions, or a
    /// value's fields and methods.
    fn members(&self, dot: usize) -> Vec<ScopeName> {
        let resolved = &self.checked.resolved;
        let dot = dot as u32;
        if let Some(names) = self.associated_types(dot) {
            return names;
        }
        if let Some(key) =
            resolved
                .references
                .iter()
                .find_map(|reference| match &reference.target {
                    ReferenceTarget::Global(key)
                        if key.kind == SymbolKind::Type
                            && reference.range.path == self.path
                            && reference.range.end_byte == dot =>
                    {
                        Some(key)
                    }
                    _ => None,
                })
        {
            return self.owned(&key.module.join(":"), &key.name, &[]);
        }
        let Some((module, owner)) = self
            .checked
            .model
            .expressions
            .iter()
            .filter(|expression| {
                expression.range.path == self.path
                    && expression.range.end_byte == dot
                    && expression.range.start_byte < dot
                    && expression.r#type.is_some()
            })
            .min_by_key(|expression| dot - expression.range.start_byte)
            .and_then(|expression| expression.r#type.clone())
            .and_then(named)
        else {
            return match self.type_named_before(dot as usize) {
                Some((module, owner)) => self.owned(&module, &owner, &[]),
                None => Vec::new(),
            };
        };
        let mut names = self.fields(&module, &owner);
        names.extend(
            self.owned(&module, &owner, &[])
                .into_iter()
                .filter(|name| name.kind == SymbolAtKind::Method),
        );
        names
    }

    /// After `S.` with `S` a type parameter: the associated types its
    /// bounds' traits declare, each named with its trait (01 §05.06).
    /// `None` when the name before the dot is no type parameter.
    fn associated_types(&self, dot: u32) -> Option<Vec<ScopeName>> {
        let resolved = &self.checked.resolved;
        let parameter =
            resolved
                .references
                .iter()
                .find_map(|reference| match &reference.target {
                    ReferenceTarget::Local { node, .. }
                        if reference.range.path == self.path
                            && reference.range.end_byte == dot
                            && resolved.type_parameters.contains_key(node) =>
                    {
                        Some(*node)
                    }
                    _ => None,
                })?;
        let module = resolved
            .modules
            .iter()
            .find(|module| module.id == parameter.module)?;
        let mut names = Vec::new();
        for bound in resolved.trait_bounds.get(&parameter).into_iter().flatten() {
            let Some(ReferenceTarget::Global(trait_key)) =
                resolved.reference_index.get(&module.key(bound.id))
            else {
                continue;
            };
            let trait_module = trait_key.module.join(":");
            let Some(info) = self.checked.model.types.iter().find(|info| {
                info.r#type.module == trait_module && info.r#type.name == trait_key.name
            }) else {
                continue;
            };
            names.extend(info.associated_types.iter().map(|name| ScopeName {
                name: name.clone(),
                kind: SymbolAtKind::Type,
                detail: Some(trait_key.name.clone()),
                symbol: None,
            }));
        }
        Some(names)
    }

    /// At `offset` between the arms of a `match` on a union: its variants
    /// that no arm lists, as `Union.Variant`. `None` elsewhere.
    fn missing_variants(&self, offset: usize) -> Option<Vec<ScopeName>> {
        let module = self.module()?;
        let mut finder = MatchAt {
            offset: offset as u32,
            found: None,
        };
        for declaration in &module.ast.declarations {
            match &declaration.kind {
                DeclarationKind::Function(function) => finder.visit_function(function),
                DeclarationKind::Impl(implementation) => {
                    for method in &implementation.methods {
                        finder.visit_function(method);
                    }
                }
                _ => {}
            }
        }
        let (scrutinee, listed) = finder.found?;
        let scrutinee = module.source.range(scrutinee);
        let (union_module, owner) = self
            .checked
            .model
            .expressions
            .iter()
            .filter(|expression| {
                expression.range.path == self.path
                    && scrutinee.start_byte <= expression.range.start_byte
                    && expression.range.end_byte <= scrutinee.end_byte
                    && expression.r#type.is_some()
            })
            .max_by_key(|expression| expression.range.end_byte - expression.range.start_byte)
            .and_then(|expression| expression.r#type.clone())
            .and_then(named)?;
        let short = owner.rsplit('.').next().unwrap_or(&owner).to_owned();
        Some(
            self.owned(&union_module, &owner, &listed)
                .into_iter()
                .filter(|name| name.kind == SymbolAtKind::Variant)
                .map(|mut name| {
                    name.name = format!("{short}.{}", name.name);
                    name
                })
                .collect(),
        )
    }

    /// The variants and methods of `owner` in `module`, by their last
    /// segment, leaving out `except`.
    fn owned(&self, module: &str, owner: &str, except: &[String]) -> Vec<ScopeName> {
        let prefix = format!("{owner}.");
        self.checked
            .model
            .symbols
            .iter()
            .filter(|info| {
                info.symbol.module == module
                    && matches!(
                        info.symbol.kind,
                        SemanticSymbolKind::Variant
                            | SemanticSymbolKind::Method
                            | SemanticSymbolKind::Function
                    )
            })
            .filter_map(|info| {
                let member = info.symbol.name.strip_prefix(&prefix)?;
                (!member.contains('.') && !except.iter().any(|name| name == member))
                    .then(|| self.global(member.to_owned(), info))
            })
            .collect()
    }

    /// The fields of the record `owner` in `module`, typed as its schema
    /// writes them.
    fn fields(&self, module: &str, owner: &str) -> Vec<ScopeName> {
        self.checked
            .resolved
            .modules
            .iter()
            .filter(|candidate| candidate.module_path.join(":") == module)
            .flat_map(|candidate| {
                candidate
                    .ast
                    .declarations
                    .iter()
                    .filter_map(move |declaration| match &declaration.kind {
                        DeclarationKind::Type(ty) if ty.name == owner => match &ty.definition {
                            TypeDefinition::Record(fields) => Some((candidate, fields)),
                            _ => None,
                        },
                        _ => None,
                    })
            })
            .flat_map(|(candidate, fields)| {
                fields.iter().map(move |field| {
                    let text = candidate.source.text();
                    let span = field.ty.span;
                    ScopeName {
                        name: field.name.clone(),
                        kind: SymbolAtKind::Field,
                        detail: text
                            .get(span.start as usize..span.end as usize)
                            .map(str::to_owned),
                        symbol: None,
                    }
                })
            })
            .collect()
    }

    fn global(&self, name: String, info: &crate::semantic::SymbolInfo) -> ScopeName {
        ScopeName {
            name,
            kind: match info.symbol.kind {
                SemanticSymbolKind::Type => SymbolAtKind::Type,
                SemanticSymbolKind::Function => SymbolAtKind::Function,
                SemanticSymbolKind::Value => SymbolAtKind::Value,
                SemanticSymbolKind::Method => SymbolAtKind::Method,
                SemanticSymbolKind::Variant => SymbolAtKind::Variant,
                SemanticSymbolKind::Trait => SymbolAtKind::Trait,
            },
            detail: match info.symbol.kind {
                SemanticSymbolKind::Type | SemanticSymbolKind::Trait => None,
                _ => info.type_expr.as_ref().map(type_expr_text),
            },
            symbol: Some(info.symbol.clone()),
        }
    }
}

/// The innermost `match` whose arms hold `offset` outside any one arm:
/// its scrutinee and the variants its arms list.
struct MatchAt {
    offset: u32,
    found: Option<(crate::source::Span, Vec<String>)>,
}

impl<'ast> Visitor<'ast> for MatchAt {
    fn visit_expression(&mut self, expression: &'ast Expression) {
        if let ExpressionKind::Match { scrutinee, arms } = &expression.kind {
            let inside = scrutinee.span.end < self.offset && self.offset < expression.span.end;
            let in_arm = arms
                .iter()
                .any(|arm| arm.span.start <= self.offset && self.offset <= arm.span.end);
            if inside && !in_arm {
                let listed = arms
                    .iter()
                    .filter_map(|arm| match &arm.pattern.kind {
                        PatternKind::Variant { path, .. } => path.last().cloned(),
                        _ => None,
                    })
                    .collect();
                self.found = Some((scrutinee.span, listed));
            }
        }
        crate::ast::walk_expression(self, expression);
    }
}
