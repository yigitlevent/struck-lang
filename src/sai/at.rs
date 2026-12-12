//! `symbol.at`: the symbol under a cursor, for editors.
//!
//! The answer comes from the checker's records: a resolved name, a method
//! call's callee, a field access's type, or a declaration's own name. It
//! never guesses from the text alone; the text only finds the word under
//! the cursor and matches it to a record.

use super::*;
use crate::resolver::{ReferenceTarget, SymbolKey};
use crate::semantic::{SemanticSymbolKind, TypeArgument};
use crate::source::SourceRange;
use crate::typecheck::TypeCheckOutput;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolAtParams {
    /// The file, relative to the project root (`src/main.sr`).
    pub path: String,
    /// A byte offset into the file's text; the end of a word counts as in it.
    pub offset: u32,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolAtResult {
    /// What is at the offset; `null` for whitespace, a literal, a keyword
    /// or a name the checker didn't resolve.
    pub target: Option<SymbolAt>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolAt {
    /// The name as written at the offset: its last segment (`sum` in `p.sum`).
    pub name: String,
    pub kind: SymbolAtKind,
    /// Where the name is written.
    pub range: SourceRange,
    /// The project symbol; `null` for a local, a field, or a method a
    /// trait bound or a `dyn` value gives.
    pub symbol: Option<SymbolRef>,
    /// The value's type at the offset; `null` for a type or a trait, or
    /// when source errors hide it.
    pub r#type: Option<TypeExpr>,
    /// Where it is declared: a `.srd` declaration first, then the `.sr`
    /// body; one range for a local (its `let` or parameter) or a field.
    pub declarations: Vec<SourceRange>,
    /// A function's or method's `@effects`, declared or inferred, sorted;
    /// absent when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
    /// The effects were computed from a body, not stated (03 §09.03.01):
    /// the hover marks them.
    #[serde(skip)]
    pub effects_computed: bool,
    /// A method signature a `when` section takes from its trait, as code
    /// (01 §05.04.06): the hover shows it in place of the declaration.
    #[serde(skip)]
    pub derived_signature: Option<String>,
    /// A type's derived traits (01 §05.04.07): the hover lists them and
    /// the part that blocks a missing one.
    #[serde(skip)]
    pub derived_traits: Vec<crate::semantic::DerivedTraitInfo>,
    /// The fields of `this` a method's call lends (02 §06.01.08): the
    /// hover lists them.
    #[serde(skip)]
    pub receiver_fields: Option<crate::semantic::ReceiverFields>,
    /// How a local holds its value (02 §06.01.04, 02 §06.01.06; 1.20.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<LocalBinding>,
    /// A parameter's mode as written (1.20.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::semantic::ParameterModeName>,
}

/// How a local holds its value.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalBinding {
    /// A `let` that views its place: it reads the place, never moves it.
    View,
    /// A `let` that holds its own value: moved, copied or made.
    Value,
    /// A function's or lambda's parameter, with its `mode`.
    Parameter,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolAtKind {
    Type,
    Function,
    Value,
    Method,
    Variant,
    Trait,
    Local,
    Field,
    /// A `test "name" { … }` block (05 §13.08), by its written name.
    Test,
}

pub(crate) fn symbol_at(
    session: &Session,
    params: SymbolAtParams,
) -> Result<SymbolAtResult, SaiCallError> {
    let (_, snapshot, target) = target_at(session, params)?;
    Ok(SymbolAtResult {
        target,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

/// Checks the project with the overlays and finds what is at the offset;
/// returns the check and its snapshot with it.
pub(super) fn target_at(
    session: &Session,
    params: SymbolAtParams,
) -> Result<(std::sync::Arc<CheckedProject>, String, Option<SymbolAt>), SaiCallError> {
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
    let finder = Finder::new(&checked, &path, module.source.text());
    let target = finder
        .at(params.offset as usize)
        .map(|target| finder.with_binding(target, session.at_least("1.20.0")));
    Ok((checked.clone(), snapshot, target))
}

pub(super) struct Finder<'a> {
    pub(super) checked: &'a CheckedProject,
    pub(super) path: &'a str,
    pub(super) text: &'a str,
    /// The records of this file, gathered on the first question: a file
    /// asks about each of its names, and the project's records are mostly
    /// the prelude's.
    file: std::cell::OnceCell<FileRecords<'a>>,
    /// Each symbol's declarations and its methods' `.srd` signatures.
    declarations: std::cell::OnceCell<BTreeMap<&'a SymbolKey, Vec<SourceRange>>>,
    /// Leave out what only a hover shows: effects, derived traits and a
    /// derived signature.
    brief: bool,
}

/// One file's share of the checker's records.
struct FileRecords<'a> {
    references: Vec<&'a crate::resolver::ResolvedReference>,
    /// The references that hold a word, by the word's first byte.
    references_at: std::collections::HashMap<usize, Vec<&'a crate::resolver::ResolvedReference>>,
    expressions: Vec<&'a crate::semantic::ExpressionInfo>,
    /// The first expression with each range.
    expression_at: std::collections::HashMap<(u32, u32), &'a crate::semantic::ExpressionInfo>,
    method_calls: Vec<&'a crate::typecheck::MethodCall>,
    pipeline_names: Vec<&'a crate::typecheck::PipelineName>,
    /// The symbols declared in this file.
    symbols: Vec<&'a crate::resolver::Symbol>,
    /// Each field name a record literal writes, by its first byte: the
    /// literal's bytes and the variant it builds, when it names one.
    record_fields: std::collections::HashMap<usize, (crate::source::Span, Option<&'a str>)>,
}

/// The field names of the record literals in a file (06 §15.07).
#[derive(Default)]
struct RecordFields<'a> {
    found: std::collections::HashMap<usize, (crate::source::Span, Option<&'a str>)>,
}

impl<'a> RecordFields<'a> {
    fn add(
        &mut self,
        literal: crate::source::Span,
        variant: Option<&'a str>,
        fields: &'a [crate::ast::RecordInitializer],
    ) {
        for field in fields {
            if let crate::ast::RecordInitializer::Field { name_span, .. } = field {
                if name_span.end > name_span.start {
                    self.found
                        .insert(name_span.start as usize, (literal, variant));
                }
            }
        }
    }
}

impl<'a> crate::ast::Visitor<'a> for RecordFields<'a> {
    fn visit_expression(&mut self, expression: &'a crate::ast::Expression) {
        match &expression.kind {
            crate::ast::ExpressionKind::Record { type_path, fields } => {
                let variant = type_path
                    .as_ref()
                    .filter(|path| path.len() > 1)
                    .and_then(|path| path.last())
                    .map(String::as_str);
                self.add(expression.span, variant, fields);
            }
            crate::ast::ExpressionKind::Variant {
                name,
                payload: crate::ast::VariantArguments::Record(fields),
            } => self.add(expression.span, Some(name), fields),
            _ => {}
        }
        crate::ast::walk_expression(self, expression);
    }
}

impl<'a> Finder<'a> {
    pub(super) fn new(checked: &'a CheckedProject, path: &'a str, text: &'a str) -> Self {
        Finder {
            checked,
            path,
            text,
            file: std::cell::OnceCell::new(),
            declarations: std::cell::OnceCell::new(),
            brief: false,
        }
    }

    /// A finder for what a name is, without what a hover adds.
    pub(super) fn brief(checked: &'a CheckedProject, path: &'a str, text: &'a str) -> Self {
        Finder {
            brief: true,
            ..Finder::new(checked, path, text)
        }
    }

    fn declarations_of(&self, key: &SymbolKey) -> Vec<SourceRange> {
        let index = self.declarations.get_or_init(|| {
            let resolved = &self.checked.resolved;
            let at =
                |range: &'a SourceRange| (range.path.as_str(), range.start_byte, range.end_byte);
            let mut signatures: std::collections::HashMap<_, Vec<&SourceRange>> =
                std::collections::HashMap::new();
            for (body, signature) in &resolved.method_signatures {
                signatures.entry(at(body)).or_default().push(signature);
            }
            let mut index: BTreeMap<&SymbolKey, Vec<SourceRange>> = BTreeMap::new();
            for symbol in &resolved.symbols {
                let Some(declaration) = &symbol.declaration else {
                    continue;
                };
                let entry = index.entry(&symbol.key).or_default();
                entry.push(declaration.clone());
                for signature in signatures.get(&at(declaration)).into_iter().flatten() {
                    entry.push((*signature).clone());
                }
            }
            index
        });
        index.get(key).cloned().unwrap_or_default()
    }

    fn file(&self) -> &FileRecords<'a> {
        self.file.get_or_init(|| {
            let checked = self.checked;
            let here = |range: &SourceRange| range.path == self.path;
            let expressions: Vec<_> = checked
                .model
                .expressions
                .iter()
                .filter(|expression| here(&expression.range))
                .collect();
            let mut expression_at = std::collections::HashMap::new();
            for expression in &expressions {
                expression_at
                    .entry((expression.range.start_byte, expression.range.end_byte))
                    .or_insert(*expression);
            }
            let references: Vec<_> = checked
                .resolved
                .references
                .iter()
                .filter(|reference| here(&reference.range))
                .collect();
            let bytes = self.text.as_bytes();
            let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
            let mut references_at: std::collections::HashMap<usize, Vec<_>> =
                std::collections::HashMap::new();
            for reference in &references {
                let from = reference.range.start_byte as usize;
                let to = (reference.range.end_byte as usize).min(bytes.len());
                for at in from..to {
                    if is_word(bytes[at]) && (at == 0 || !is_word(bytes[at - 1])) {
                        references_at.entry(at).or_default().push(*reference);
                    }
                }
            }
            let mut record_fields = RecordFields::default();
            if let Some(module) = checked
                .resolved
                .modules
                .iter()
                .find(|module| module.source_path == self.path)
            {
                use crate::ast::Visitor;
                for declaration in &module.ast.declarations {
                    match &declaration.kind {
                        crate::ast::DeclarationKind::Function(function) => {
                            record_fields.visit_function(function);
                        }
                        crate::ast::DeclarationKind::Binding(binding) => {
                            record_fields.visit_expression(&binding.value);
                        }
                        crate::ast::DeclarationKind::Impl(implementation) => {
                            for method in &implementation.methods {
                                record_fields.visit_function(method);
                            }
                        }
                        crate::ast::DeclarationKind::Trait(declared) => {
                            for method in &declared.methods {
                                record_fields.visit_function(method);
                            }
                        }
                        _ => {}
                    }
                }
            }
            FileRecords {
                record_fields: record_fields.found,
                references,
                references_at,
                expressions,
                expression_at,
                method_calls: checked
                    .analysis
                    .types
                    .method_calls
                    .values()
                    .filter(|call| here(&call.range))
                    .collect(),
                pipeline_names: checked
                    .analysis
                    .types
                    .pipeline_names
                    .values()
                    .filter(|stage| here(&stage.range))
                    .collect(),
                symbols: checked
                    .resolved
                    .symbols
                    .iter()
                    .filter(|symbol| symbol.declaration.as_ref().is_some_and(here))
                    .collect(),
            }
        })
    }
    pub(super) fn at(&self, offset: usize) -> Option<SymbolAt> {
        if let Some(test) = self.test_name(offset) {
            return Some(test);
        }
        let (start, end) = word_at(self.text, offset)?;
        let word = &self.text[start..end];
        let range = SourceRange {
            path: self.path.to_owned(),
            start_byte: start as u32,
            end_byte: end as u32,
        };
        self.reference(start, end, word, &range)
            .or_else(|| self.pipeline_stage(word, &range))
            .or_else(|| self.method_call(start, end, word, &range))
            .or_else(|| self.field_access(start, end, word, &range))
            .or_else(|| self.builtin_path(start, end, word, &range))
            .or_else(|| self.text_function_path(start, word, &range))
            .or_else(|| self.record_field(start, word, &range))
            .or_else(|| self.declared_here(start, end, word, &range))
    }

    /// The written name of a `test "name" { … }` block (05 §13.08): the
    /// test, with its effects; its function's own name is never shown.
    fn test_name(&self, offset: usize) -> Option<SymbolAt> {
        let module = self
            .checked
            .resolved
            .modules
            .iter()
            .find(|module| module.source_path == self.path)?;
        module
            .ast
            .declarations
            .iter()
            .find_map(|declaration| match &declaration.kind {
                crate::ast::DeclarationKind::Function(function) => {
                    let (name, span) = function.test.as_ref()?;
                    let holds = span.start as usize <= offset && offset < span.end as usize;
                    holds.then(|| {
                        let key = SymbolKey {
                            module: module.module_path.clone(),
                            name: function.name.clone(),
                            kind: crate::resolver::SymbolKind::Function,
                        };
                        let range = SourceRange {
                            path: self.path.to_owned(),
                            start_byte: span.start,
                            end_byte: span.end,
                        };
                        SymbolAt {
                            name: name.clone(),
                            kind: SymbolAtKind::Test,
                            symbol: None,
                            ..self.global(&key, name, &range, None)
                        }
                    })
                }
                _ => None,
            })
    }

    /// A name the resolver resolved: the smallest reference holding the
    /// word as one of its segments.
    fn reference(
        &self,
        start: usize,
        end: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        let reference = self
            .file()
            .references_at
            .get(&start)?
            .iter()
            .filter(|reference| {
                self.holds(&reference.range, start, end)
                    && reference.name.split('.').any(|segment| segment == word)
            })
            .min_by_key(|reference| reference.range.end_byte - reference.range.start_byte)?;
        let ty = self.expression_type(&reference.range);
        match &reference.target {
            ReferenceTarget::Global(key) => Some(self.global(key, word, range, ty)),
            ReferenceTarget::GlobalVariant(ty_name, variant) => {
                let name = SymbolKey::member_name(ty_name, variant);
                let symbol = self.checked.resolved.symbols.iter().find(|symbol| {
                    symbol.key.kind == SymbolKind::Variant && symbol.key.name == name
                })?;
                Some(self.global(&symbol.key, word, range, ty))
            }
            ReferenceTarget::Local {
                name,
                declaration,
                node,
            } => Some(SymbolAt {
                name: name.clone(),
                kind: SymbolAtKind::Local,
                range: range.clone(),
                symbol: None,
                r#type: self.local_type(node).or(ty),
                declarations: vec![declaration.clone()],
                effects: Vec::new(),
                effects_computed: false,
                derived_signature: None,
                derived_traits: Vec::new(),
                receiver_fields: None,
                binding: None,
                mode: None,
            }),
        }
    }

    /// A short pipeline stage's name, `sum` in `v |> sum`: the function the
    /// checker found in the piped value's namespace, `Vec.sum` (06 §15.08
    /// "Pipeline-directed names").
    fn pipeline_stage(&self, word: &str, range: &SourceRange) -> Option<SymbolAt> {
        let stage = self
            .file()
            .pipeline_names
            .iter()
            .find(|stage| stage.range == *range)?;
        let key = stage.owner.member(word, SymbolKind::Method);
        Some(self.global(&key, word, range, self.expression_type(range)))
    }

    /// The name of a method call, `sum` in `p.sum()`: the method of the
    /// receiver's type.
    fn method_call(
        &self,
        start: usize,
        end: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        let call = self.file().method_calls.iter().find(|call| {
            call.range.path == self.path && call.range.end_byte as usize == end && call.name == word
        })?;
        let receiver = SourceRange {
            path: self.path.to_owned(),
            start_byte: call.range.start_byte,
            end_byte: (start - 1) as u32,
        };
        let owner = self.expression_type(&receiver).and_then(named);
        let symbol = owner.and_then(|(module, owner)| {
            let name = SymbolKey::member_name(&owner, word);
            let symbols = || {
                self.checked.resolved.symbols.iter().filter(|symbol| {
                    symbol.key.kind == SymbolKind::Method && symbol.key.name == name
                })
            };
            symbols()
                .find(|symbol| symbol.key.module.join(":") == module)
                .or_else(|| symbols().next())
        });
        Some(match symbol {
            Some(symbol) => self.global(&symbol.key, word, range, None),
            None => SymbolAt {
                name: word.to_owned(),
                kind: SymbolAtKind::Method,
                range: range.clone(),
                symbol: None,
                r#type: None,
                declarations: Vec::new(),
                effects: Vec::new(),
                effects_computed: false,
                derived_signature: None,
                derived_traits: Vec::new(),
                receiver_fields: None,
                binding: None,
                mode: None,
            },
        })
    }

    /// A field read, `x` in `p.x`: the field the receiver's record declares.
    fn field_access(
        &self,
        start: usize,
        end: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        if start == 0 || self.text.as_bytes()[start - 1] != b'.' {
            return None;
        }
        // `s + p.x` ends where `p.x` does: the access is the one whose
        // receiver, before the `.`, is a typed expression.
        let (access, module, owner) = self.file().expressions.iter().find_map(|expression| {
            let from = expression.range.start_byte as usize;
            if expression.range.path != self.path
                || expression.range.end_byte as usize != end
                || from >= start
            {
                return None;
            }
            // A field shorthand's parameter is written as its dot
            // (06 §15.08 "Field shorthand").
            let receiver_end = if from + 1 == start { start } else { start - 1 };
            let receiver = SourceRange {
                path: self.path.to_owned(),
                start_byte: expression.range.start_byte,
                end_byte: receiver_end as u32,
            };
            if matches!(expression.r#type, Some(TypeExpr::Closure { .. })) {
                return None;
            }
            let (module, owner) = self.expression_type(&receiver).and_then(named)?;
            Some((expression, module, owner))
        })?;
        if let Some(variant) = self.sub_table_variant(access.r#type.as_ref(), word) {
            return Some(self.global(&variant, word, range, access.r#type.clone()));
        }
        if let Some(variant) = self.variant_path(access, start, word) {
            return Some(self.global(&variant, word, range, access.r#type.clone()));
        }
        let declaration = self.field_declaration(&module, &owner, word);
        Some(SymbolAt {
            name: word.to_owned(),
            kind: SymbolAtKind::Field,
            range: range.clone(),
            symbol: None,
            r#type: access.r#type.clone(),
            declarations: declaration.into_iter().collect(),
            effects: Vec::new(),
            effects_computed: false,
            derived_signature: None,
            derived_traits: Vec::new(),
            receiver_fields: None,
            binding: None,
            mode: None,
        })
    }

    /// A field a record literal writes, `x` in `Point { x: 1 }` or `r` in
    /// `.Circle { r: 1 }`: the field the record or the variant declares.
    fn record_field(&self, start: usize, word: &str, range: &SourceRange) -> Option<SymbolAt> {
        let (literal, variant) = *self.file().record_fields.get(&start)?;
        let ty = self.expression_type(&SourceRange {
            path: self.path.to_owned(),
            start_byte: literal.start,
            end_byte: literal.end,
        });
        let (module, owner) = ty.and_then(named)?;
        // A variant's literal has the variant's type, `Shape.Circle`.
        let key = SymbolKey {
            module: Vec::new(),
            name: owner.clone(),
            kind: SymbolKind::Variant,
        };
        if let Some((union, variant)) = key.split_member() {
            return self
                .variant_field_declaration(&module, union, variant, word)
                .map(|declaration| self.field_at(word, range, declaration));
        }
        let declaration = match variant {
            Some(variant) => self
                .variant_field_declaration(&module, &owner, variant, word)
                .or_else(|| self.field_declaration(&module, &owner, word)),
            None => self.field_declaration(&module, &owner, word),
        }?;
        Some(self.field_at(word, range, declaration))
    }

    fn field_at(&self, word: &str, range: &SourceRange, declaration: SourceRange) -> SymbolAt {
        SymbolAt {
            name: word.to_owned(),
            kind: SymbolAtKind::Field,
            range: range.clone(),
            symbol: None,
            r#type: None,
            declarations: vec![declaration],
            effects: Vec::new(),
            effects_computed: false,
            derived_signature: None,
            derived_traits: Vec::new(),
            receiver_fields: None,
            binding: None,
            mode: None,
        }
    }

    /// The variant a path names, `Dot` in `Shape.Dot`: the receiver before
    /// the `.` is the union's name, not a value (01 §05.03).
    fn variant_path(
        &self,
        access: &crate::semantic::ExpressionInfo,
        start: usize,
        word: &str,
    ) -> Option<SymbolKey> {
        let from = access.range.start_byte as usize;
        let receiver = self
            .file()
            .references_at
            .get(&from)?
            .iter()
            .find(|reference| reference.range.end_byte as usize + 1 == start)?;
        let ReferenceTarget::Global(owner) = &receiver.target else {
            return None;
        };
        if owner.kind != SymbolKind::Type {
            return None;
        }
        let variant = owner.member(word, SymbolKind::Variant);
        self.checked
            .resolved
            .symbols
            .iter()
            .any(|symbol| symbol.key == variant)
            .then_some(variant)
    }

    /// The variant a sub-table names, `Circle` in `shapes.Circle` of type
    /// `Table<Shape.Circle>` (02 §07.02).
    fn sub_table_variant(&self, ty: Option<&TypeExpr>, word: &str) -> Option<SymbolKey> {
        let Some(TypeExpr::Named {
            name, arguments, ..
        }) = ty
        else {
            return None;
        };
        if name != "Table" {
            return None;
        }
        let Some(TypeArgument::Type(TypeExpr::Named {
            module: row_module,
            name: row,
            ..
        })) = arguments.first()
        else {
            return None;
        };
        self.checked
            .resolved
            .symbols
            .iter()
            .find(|symbol| {
                symbol.key.kind == SymbolKind::Variant
                    && symbol.key.name == *row
                    && symbol.key.module.join(":") == *row_module
                    && symbol.key.split_member().map(|(_, variant)| variant) == Some(word)
            })
            .map(|symbol| symbol.key.clone())
    }

    /// A string literal union's generated function, `toText` in
    /// `Keyword.toText(k)` (06 §15.05.01 "Text"): no declaration, so the
    /// hover shows its signature.
    fn text_function_path(
        &self,
        start: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        if !crate::typecheck::texts::TEXT_FUNCTIONS.contains(&word) {
            return None;
        }
        let owner_end = start.checked_sub(1)?;
        if self.text.as_bytes().get(owner_end) != Some(&b'.') {
            return None;
        }
        let (owner_start, _) = word_at(self.text, owner_end)?;
        let key = self
            .file()
            .references
            .iter()
            .find_map(|reference| match &reference.target {
                ReferenceTarget::Global(key)
                    if reference.range.path == self.path
                        && reference.range.start_byte as usize == owner_start
                        && key.kind == crate::resolver::SymbolKind::Type =>
                {
                    Some(key)
                }
                _ => None,
            })?;
        let texts = self
            .checked
            .resolved
            .modules
            .iter()
            .filter(|module| module.module_path == key.module)
            .flat_map(|module| &module.ast.declarations)
            .find_map(|declaration| match &declaration.kind {
                crate::ast::DeclarationKind::Type(ty)
                    if ty.name == key.name && ty.type_parameters.is_empty() =>
                {
                    match &ty.definition {
                        crate::ast::TypeDefinition::Union(variants) => {
                            crate::typecheck::texts::union_texts(variants)
                        }
                        _ => None,
                    }
                }
                _ => None,
            });
        texts?;
        let union = &key.name;
        let signature = if word == "toText" {
            format!("let {union}.toText(value: {union}): str")
        } else {
            format!("let {union}.tryFromText(text: str): Option<{union}>")
        };
        let member = key.member(word, crate::resolver::SymbolKind::Function);
        Some(SymbolAt {
            name: word.to_owned(),
            kind: SymbolAtKind::Function,
            range: range.clone(),
            symbol: Some(SymbolRef {
                module: member.module.join(":"),
                name: member.name,
                kind: SemanticSymbolKind::Function,
            }),
            r#type: None,
            declarations: Vec::new(),
            effects: Vec::new(),
            effects_computed: false,
            derived_signature: Some(signature),
            derived_traits: Vec::new(),
            receiver_fields: None,
            binding: None,
            mode: None,
        })
    }

    /// A compiler-known function of a builtin type, `fromLossy` in
    /// `i64.fromLossy(n)`: no declaration, but the checker typed the path.
    fn builtin_path(
        &self,
        start: usize,
        end: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        let owner_end = start.checked_sub(1)?;
        if self.text.as_bytes().get(owner_end) != Some(&b'.') {
            return None;
        }
        let (owner_start, _) = word_at(self.text, owner_end)?;
        let owner = &self.text[owner_start..owner_end];
        let reference = self.file().references.iter().find(|reference| {
            reference.range.path == self.path
                && reference.range.start_byte as usize == owner_start
                && matches!(&reference.target, ReferenceTarget::Global(key) if key.module == ["builtin"])
        })?;
        let _ = reference;
        // The checker types the call and its argument, not the callee:
        // `Fn(argument) -> call`.
        if self.text.as_bytes().get(end) != Some(&b'(') {
            return None;
        }
        let expressions = &self.file().expressions;
        let call = expressions.iter().find(|expression| {
            expression.range.path == self.path
                && expression.range.start_byte as usize == owner_start
                && expression.range.end_byte as usize > end
        })?;
        let inside =
            end + 1 + (self.text.len() - end - 1 - self.text[end + 1..].trim_start().len());
        let argument = expressions
            .iter()
            .filter(|expression| {
                expression.range.path == self.path
                    && expression.range.start_byte as usize == inside
                    && expression.range.end_byte < call.range.end_byte
            })
            .max_by_key(|expression| expression.range.end_byte)
            .and_then(|expression| expression.r#type.clone());
        let ty = TypeExpr::Function {
            parameters: argument.into_iter().collect(),
            result: Box::new(call.r#type.clone()?),
        };
        Some(SymbolAt {
            name: word.to_owned(),
            kind: SymbolAtKind::Function,
            range: range.clone(),
            symbol: Some(SymbolRef {
                module: "builtin".to_owned(),
                name: format!("{owner}.{word}"),
                kind: SemanticSymbolKind::Function,
            }),
            r#type: Some(ty),
            declarations: Vec::new(),
            effects: Vec::new(),
            effects_computed: false,
            derived_signature: None,
            derived_traits: Vec::new(),
            receiver_fields: None,
            binding: None,
            mode: None,
        })
    }

    /// A name where it is declared: a function, type, method or variant,
    /// a field of a record, or a local that is read somewhere.
    fn declared_here(
        &self,
        start: usize,
        end: usize,
        word: &str,
        range: &SourceRange,
    ) -> Option<SymbolAt> {
        if let Some(method) = self.trait_method_here(start, word, range) {
            return Some(method);
        }
        let resolved = &self.checked.resolved;
        if let Some(symbol) =
            self.file()
                .symbols
                .iter()
                .filter(|symbol| {
                    symbol.key.name.rsplit('.').next() == Some(word)
                        && symbol.declaration.as_ref().is_some_and(|declaration| {
                            self.first_in(declaration, word) == Some(start)
                        })
                })
                .min_by_key(|symbol| {
                    symbol.declaration.as_ref().map_or(u32::MAX, |declaration| {
                        declaration.end_byte - declaration.start_byte
                    })
                })
        {
            return Some(self.global(&symbol.key, word, range, None));
        }
        // A method's `.srd` signature: the resolver keeps the body's symbol.
        if let Some(symbol) = resolved
            .method_signatures
            .iter()
            .filter(|(_, signature)| self.first_in(signature, word) == Some(start))
            .find_map(|(body, _)| {
                resolved
                    .symbols
                    .iter()
                    .find(|symbol| symbol.declaration.as_ref() == Some(body))
            })
        {
            return Some(self.global(&symbol.key, word, range, None));
        }
        if let Some(field) = self.record_field_at(start, word) {
            return Some(SymbolAt {
                name: word.to_owned(),
                kind: SymbolAtKind::Field,
                range: range.clone(),
                symbol: None,
                r#type: None,
                declarations: vec![field],
                effects: Vec::new(),
                effects_computed: false,
                derived_signature: None,
                derived_traits: Vec::new(),
                receiver_fields: None,
                binding: None,
                mode: None,
            });
        }
        let _ = end;
        self.file()
            .references
            .iter()
            .find_map(|reference| match &reference.target {
                ReferenceTarget::Local {
                    name,
                    declaration,
                    node,
                } if name == word && self.first_in(declaration, word) == Some(start) => {
                    Some(SymbolAt {
                        name: name.clone(),
                        kind: SymbolAtKind::Local,
                        range: range.clone(),
                        symbol: None,
                        r#type: self.local_type(node),
                        declarations: vec![declaration.clone()],
                        effects: Vec::new(),
                        effects_computed: false,
                        derived_signature: None,
                        derived_traits: Vec::new(),
                        receiver_fields: None,
                        binding: None,
                        mode: None,
                    })
                }
                _ => None,
            })
            .or_else(|| {
                // A local nothing uses is declared all the same.
                resolved
                    .locals
                    .iter()
                    .find(|local| {
                        local.name == word && self.first_in(&local.declaration, word) == Some(start)
                    })
                    .map(|local| SymbolAt {
                        name: local.name.clone(),
                        kind: SymbolAtKind::Local,
                        range: range.clone(),
                        symbol: None,
                        r#type: self.local_type(&local.node),
                        declarations: vec![local.declaration.clone()],
                        effects: Vec::new(),
                        effects_computed: false,
                        derived_signature: None,
                        derived_traits: Vec::new(),
                        receiver_fields: None,
                        binding: None,
                        mode: None,
                    })
            })
    }

    /// A trait's own method where it is declared: `Trait.method`, which
    /// no impl's symbol stands for, not the body an impl inherits from it
    /// (04 §11.03.15).
    fn trait_method_here(&self, start: usize, word: &str, range: &SourceRange) -> Option<SymbolAt> {
        let module = self
            .checked
            .resolved
            .modules
            .iter()
            .find(|module| module.source_path == self.path)?;
        module
            .ast
            .declarations
            .iter()
            .find_map(|declaration| match &declaration.kind {
                crate::ast::DeclarationKind::Trait(declared) => declared
                    .methods
                    .iter()
                    .find(|method| {
                        method.name == word
                            && self.first_in(&module.source.range(method.span), word) == Some(start)
                    })
                    .map(|method| (declared, method)),
                _ => None,
            })
            .map(|(declared, method)| SymbolAt {
                name: word.to_owned(),
                kind: SymbolAtKind::Method,
                range: range.clone(),
                symbol: Some(SymbolRef {
                    module: module.module_path.join(":"),
                    name: SymbolKey::member_name(&declared.name, word),
                    kind: SemanticSymbolKind::Method,
                }),
                r#type: None,
                declarations: vec![module.source.range(method.span)],
                effects: Vec::new(),
                effects_computed: false,
                derived_signature: None,
                derived_traits: Vec::new(),
                receiver_fields: None,
                binding: None,
                mode: None,
            })
    }

    fn global(
        &self,
        key: &SymbolKey,
        word: &str,
        range: &SourceRange,
        ty: Option<TypeExpr>,
    ) -> SymbolAt {
        // With a method's `.srd` signature, which the resolver pairs with
        // its body.
        let mut declarations = self.declarations_of(key);
        declarations.sort_by_key(|declaration| !declaration.path.ends_with(".srd"));
        declarations.dedup();
        let kind = crate::semantic::symbol_kind(key.kind);
        let symbol = SymbolRef {
            module: key.module.join(":"),
            name: key.name.clone(),
            kind,
        };
        let model = &self.checked.model;
        let info = (!self.brief)
            .then(|| model.symbols.iter().find(|info| info.symbol == symbol))
            .flatten();
        let (effects, effects_computed) = info
            .map(|info| (info.effects.names.clone(), info.effects_computed))
            .unwrap_or_default();
        let receiver_fields = info.and_then(|info| info.ownership.receiver_fields.clone());
        let derived_traits = (!self.brief && kind == SemanticSymbolKind::Type)
            .then(|| model.types.iter())
            .into_iter()
            .flatten()
            .find(|info| {
                kind == SemanticSymbolKind::Type
                    && info.r#type.module == symbol.module
                    && info.r#type.name == symbol.name
            })
            .map(|info| info.derived_traits.clone())
            .unwrap_or_default();
        SymbolAt {
            name: word.to_owned(),
            kind: match kind {
                SemanticSymbolKind::Type => SymbolAtKind::Type,
                SemanticSymbolKind::Function => SymbolAtKind::Function,
                SemanticSymbolKind::Value => SymbolAtKind::Value,
                SemanticSymbolKind::Method => SymbolAtKind::Method,
                SemanticSymbolKind::Variant => SymbolAtKind::Variant,
                SemanticSymbolKind::Trait => SymbolAtKind::Trait,
            },
            range: range.clone(),
            symbol: Some(symbol),
            r#type: if matches!(kind, SemanticSymbolKind::Type | SemanticSymbolKind::Trait) {
                None
            } else {
                ty
            },
            declarations,
            effects,
            effects_computed,
            derived_signature: (!self.brief).then(|| self.derived_signature(key)).flatten(),
            derived_traits,
            receiver_fields,
            binding: None,
            mode: None,
        }
    }

    /// `let size(this): i64 // from `Size``: a method whose signature a
    /// `when` section takes from its trait, from the body's filled-in
    /// types (01 §05.04.06).
    fn derived_signature(&self, key: &SymbolKey) -> Option<String> {
        let resolved = &self.checked.resolved;
        let from = crate::semantic::signature_from(resolved, key)?;
        let function = crate::semantic::function_for_symbol(resolved, key)?;
        let parameters: Vec<String> = function
            .parameters
            .iter()
            .map(|parameter| {
                let mode = match parameter.mode {
                    crate::ast::ParameterMode::Read => "",
                    crate::ast::ParameterMode::Mut => "mut ",
                    crate::ast::ParameterMode::Move => "move ",
                };
                let ty = parameter.ty.as_ref().map(|ty| {
                    let mut ty = ty.clone();
                    if parameter.mode == crate::ast::ParameterMode::Mut {
                        ty.references
                            .truncate(ty.references.len().saturating_sub(1));
                    }
                    format!(": {}", ty.written())
                });
                format!("{mode}{}{}", parameter.name, ty.unwrap_or_default())
            })
            .collect();
        let result = function
            .result
            .as_ref()
            .map(|result| format!(": {}", result.written()))
            .unwrap_or_default();
        Some(format!(
            "let {}({}){result} // from `{}`",
            function.name,
            parameters.join(", "),
            from.name
        ))
    }

    /// The field `name` of the record type `owner` in `module`, where its
    /// schema declares it.
    fn field_declaration(&self, module: &str, owner: &str, name: &str) -> Option<SourceRange> {
        self.checked
            .resolved
            .modules
            .iter()
            .filter(|candidate| candidate.module_path.join(":") == module)
            .find_map(|candidate| {
                candidate
                    .ast
                    .declarations
                    .iter()
                    .find_map(|declaration| match &declaration.kind {
                        crate::ast::DeclarationKind::Type(ty) if ty.name == owner => {
                            match &ty.definition {
                                crate::ast::TypeDefinition::Record(fields) => fields
                                    .iter()
                                    .find(|field| field.name == name)
                                    .map(|field| candidate.source.range(field.span)),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
            })
    }

    /// The field `name` of the variant `variant` of the union `owner` in
    /// `module`, where the union declares it.
    fn variant_field_declaration(
        &self,
        module: &str,
        owner: &str,
        variant: &str,
        name: &str,
    ) -> Option<SourceRange> {
        self.checked
            .resolved
            .modules
            .iter()
            .filter(|candidate| candidate.module_path.join(":") == module)
            .find_map(|candidate| {
                candidate
                    .ast
                    .declarations
                    .iter()
                    .find_map(|declaration| match &declaration.kind {
                        crate::ast::DeclarationKind::Type(ty) if ty.name == owner => {
                            match &ty.definition {
                                crate::ast::TypeDefinition::Union(variants) => variants
                                    .iter()
                                    .filter(|declared| declared.name == variant)
                                    .flat_map(|declared| declared.fields.iter().flatten())
                                    .find(|field| field.name == name)
                                    .map(|field| candidate.source.range(field.span)),
                                _ => None,
                            }
                        }
                        _ => None,
                    })
            })
    }

    /// A record field declared at `start` in this file.
    fn record_field_at(&self, start: usize, word: &str) -> Option<SourceRange> {
        let module = self
            .checked
            .resolved
            .modules
            .iter()
            .find(|module| module.source_path == self.path)?;
        module
            .ast
            .declarations
            .iter()
            .find_map(|declaration| match &declaration.kind {
                crate::ast::DeclarationKind::Type(ty) => match &ty.definition {
                    crate::ast::TypeDefinition::Record(fields) => fields.iter().find_map(|field| {
                        let range = module.source.range(field.span);
                        (field.name == word && range.start_byte as usize == start).then_some(range)
                    }),
                    _ => None,
                },
                _ => None,
            })
    }

    fn types(&self) -> &TypeCheckOutput {
        &self.checked.analysis.types
    }

    /// A local's binding and a parameter's mode, found by its declaration.
    fn with_binding(&self, mut target: SymbolAt, reported: bool) -> SymbolAt {
        if !reported || target.kind != SymbolAtKind::Local {
            return target;
        }
        let Some(declaration) = target.declarations.first() else {
            return target;
        };
        let node = self
            .file()
            .references
            .iter()
            .find_map(|reference| match &reference.target {
                ReferenceTarget::Local {
                    declaration: declared,
                    node,
                    ..
                } if declared == declaration => Some(*node),
                _ => None,
            });
        let Some(node) = node else {
            return target;
        };
        let types = self.types();
        if let Some(mode) = types.parameter_modes.get(&node) {
            target.binding = Some(LocalBinding::Parameter);
            target.mode = Some((*mode).into());
        } else if types.elaborations.get(&node) == Some(&crate::typecheck::Elaboration::ViewBinding)
        {
            target.binding = Some(LocalBinding::View);
        } else {
            target.binding = Some(LocalBinding::Value);
        }
        target
    }

    fn local_type(&self, node: &crate::resolver::NodeKey) -> Option<TypeExpr> {
        let ty = self.types().local_types.get(node)?;
        crate::semantic::type_expr(self.types(), ty)
    }

    fn expression_type(&self, range: &SourceRange) -> Option<TypeExpr> {
        if range.path != self.path {
            return None;
        }
        self.file()
            .expression_at
            .get(&(range.start_byte, range.end_byte))
            .and_then(|expression| expression.r#type.clone())
    }

    /// Whether `range`, in this file, holds the word `start..end`.
    fn holds(&self, range: &SourceRange, start: usize, end: usize) -> bool {
        range.path == self.path
            && range.start_byte as usize <= start
            && end <= range.end_byte as usize
    }

    /// Where `word` first stands as a whole word inside `range`, in this file.
    pub(super) fn first_in(&self, range: &SourceRange, word: &str) -> Option<usize> {
        if range.path != self.path {
            return None;
        }
        let (from, to) = (
            range.start_byte as usize,
            (range.end_byte as usize).min(self.text.len()),
        );
        let inside = self.text.get(from..to)?;
        inside
            .match_indices(word)
            .map(|(at, _)| from + at)
            .find(|&at| word_at(self.text, at) == Some((at, at + word.len())))
    }
}

/// The identifier around `offset`, or ending at it.
pub(super) fn word_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    if offset > bytes.len() {
        return None;
    }
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut start = offset;
    while start > 0 && is_word(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_word(bytes[end]) {
        end += 1;
    }
    let first = *bytes.get(start)?;
    (start < end && !first.is_ascii_digit()).then_some((start, end))
}

/// The module and name of a named type, through any references.
pub(super) fn named(ty: TypeExpr) -> Option<(String, String)> {
    match ty {
        TypeExpr::Named { module, name, .. } => Some((module, name)),
        TypeExpr::Primitive { name } => Some(("builtin".to_owned(), name)),
        TypeExpr::Reference { target, .. } => named(*target),
        _ => None,
    }
}
