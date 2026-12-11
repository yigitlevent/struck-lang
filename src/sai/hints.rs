//! `hints.list`: what the compiler inferred, for an editor's inlay hints
//! (04 §11.03.17). A type hint follows each binding with no written type,
//! from the checker's type for its node; a chain hint follows each
//! transformation chain, from the fusion fact `symbol.inspect` reports
//! (03 §09.04). A hint is a label, never an edit.

use super::*;
use crate::ast::{
    DeclarationKind, Expression, ExpressionKind, Literal, Pattern, PatternKind, Statement, Visitor,
};
use crate::resolver::{NodeKey, ResolvedModule};
use crate::semantic::TypeExpr;
use crate::source::SourceRange;
use crate::typecheck::{Elaboration, TypeCheckOutput};

/// The longest label, in characters, before it is cut with `…`.
const LONGEST_LABEL: usize = 40;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HintsListParams {
    /// The file, relative to the project root (`src/main.sr`).
    pub path: String,
    /// Only the hints whose text ends inside this range; the whole file
    /// when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<SourceRange>,
    /// Text that replaces files on disk, as in `code.check`.
    #[serde(default)]
    pub sources: Option<Vec<SourceOverlay>>,
    /// Fails with `snapshot.mismatch` unless the project is in this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_snapshot: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HintsListResult {
    /// By position.
    pub hints: Vec<Hint>,
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    /// The text the hint follows: a binding's name or a whole chain.
    pub range: SourceRange,
    /// What the editor shows after `range`: `: i32`, `fused`.
    pub label: String,
    pub kind: HintKind,
    /// The whole label, or why a chain allocates.
    pub tooltip: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HintKind {
    Type,
    Chain,
}

pub(crate) fn hints_list(
    session: &Session,
    params: HintsListParams,
) -> Result<HintsListResult, SaiCallError> {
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
    let mut bindings = Bindings {
        module,
        types: &checked.analysis.types,
        hints: Vec::new(),
    };
    for declaration in &module.ast.declarations {
        match &declaration.kind {
            DeclarationKind::Function(function) => bindings.visit_function(function),
            DeclarationKind::Binding(binding) => bindings.visit_expression(&binding.value),
            DeclarationKind::Impl(implementation) => {
                for method in &implementation.methods {
                    bindings.visit_function(method);
                }
            }
            DeclarationKind::Trait(declared) => {
                for method in &declared.methods {
                    bindings.visit_function(method);
                }
            }
            _ => {}
        }
    }
    let mut hints = bindings.hints;
    hints.extend(
        checked
            .analysis
            .pipelines
            .iter()
            .filter(|pipeline| pipeline.range.path == path)
            .map(chain_hint),
    );
    if let Some(range) = &params.range {
        hints.retain(|hint| {
            range.start_byte <= hint.range.end_byte && hint.range.end_byte <= range.end_byte
        });
    }
    hints.sort_by_key(|hint| (hint.range.end_byte, hint.kind));
    Ok(HintsListResult {
        hints,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

/// `fused`, or `allocates` with the reason the chain isn't fused.
fn chain_hint(pipeline: &crate::effects::Pipeline) -> Hint {
    let (label, tooltip) = if pipeline.fused {
        (
            "fused",
            format!(
                "runs as one pass with no intermediate collection: {} then {}",
                pipeline.steps.join(", "),
                pipeline.consumer
            ),
        )
    } else {
        (
            "allocates",
            pipeline
                .reason
                .clone()
                .unwrap_or_else(|| "an intermediate collection is built".to_owned()),
        )
    };
    Hint {
        range: pipeline.range.clone(),
        label: label.to_owned(),
        kind: HintKind::Chain,
        tooltip,
    }
}

/// Walks a file's bodies for the bindings that have no written type.
struct Bindings<'a> {
    module: &'a ResolvedModule,
    types: &'a TypeCheckOutput,
    hints: Vec<Hint>,
}

impl Bindings<'_> {
    /// A type hint after the name at `start..end`, from the type of `node`.
    fn push(&mut self, node: crate::ast::NodeId, start: u32, end: u32) {
        let key = self.module.key(node);
        let Some(ty) = self
            .types
            .local_types
            .get(&key)
            .and_then(|ty| crate::semantic::type_expr(self.types, ty))
        else {
            return;
        };
        let text = format!(": {}", short_type_text(&self.viewed(&key, ty)));
        let label = if text.chars().count() > LONGEST_LABEL {
            let mut cut: String = text.chars().take(LONGEST_LABEL).collect();
            cut.push('…');
            cut
        } else {
            text.clone()
        };
        self.hints.push(Hint {
            range: SourceRange {
                path: self.module.source_path.clone(),
                start_byte: start,
                end_byte: end,
            },
            label,
            kind: HintKind::Type,
            tooltip: text,
        });
    }

    /// A `let` that views its place has the view type (02 §06.01.04 "A
    /// `let` from a place").
    fn viewed(&self, key: &NodeKey, ty: TypeExpr) -> TypeExpr {
        if self.types.elaborations.get(key) == Some(&Elaboration::ViewBinding)
            && !matches!(ty, TypeExpr::Reference { .. })
        {
            TypeExpr::Reference {
                mutable: false,
                target: Box::new(ty),
            }
        } else {
            ty
        }
    }

    /// Where `name` first stands as a whole word in `start..end`.
    fn name_at(&self, name: &str, start: u32, end: u32) -> Option<(u32, u32)> {
        let text = self.module.source.text();
        let (start, end) = (start as usize, (end as usize).min(text.len()));
        let within = text.get(start..end)?;
        let word = |at: usize| {
            let before = within[..at].chars().next_back();
            let after = within[at + name.len()..].chars().next();
            let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
            !part(before) && !part(after)
        };
        let at = within
            .match_indices(name)
            .map(|(at, _)| at)
            .find(|&at| word(at))?;
        let begin = (start + at) as u32;
        Some((begin, begin + name.len() as u32))
    }

    fn binding(&mut self, binding: &crate::ast::Binding) {
        if binding.annotation.is_some() || states_its_type(&binding.value) {
            return;
        }
        // The name follows `let` and `mut`: look before the value starts.
        let before_value = binding.value.span.start.max(binding.span.start);
        if let Some((start, end)) = self.name_at(&binding.name, binding.span.start, before_value) {
            self.push(binding.id, start, end);
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding { name } => {
                if let Some((start, end)) = self.name_at(name, pattern.span.start, pattern.span.end)
                {
                    self.push(pattern.id, start, end);
                }
            }
            PatternKind::Tuple(parts) => {
                for part in parts {
                    self.pattern(part);
                }
            }
            _ => {}
        }
    }
}

impl<'a> Visitor<'a> for Bindings<'_> {
    fn visit_statement(&mut self, statement: &'a Statement) {
        match statement {
            Statement::Binding(binding) => self.binding(binding),
            Statement::ForC(for_c) => self.binding(&for_c.binding),
            Statement::ForEach {
                binding_id,
                binding,
                binding_span,
                ..
            } => {
                if let Some((start, end)) =
                    self.name_at(binding, binding_span.start, binding_span.end)
                {
                    self.push(*binding_id, start, end);
                }
            }
            Statement::Destructure { pattern, .. } => self.pattern(pattern),
            _ => {}
        }
        crate::ast::walk_statement(self, statement);
    }

    fn visit_expression(&mut self, expression: &'a Expression) {
        if let ExpressionKind::Lambda { parameters, .. } = &expression.kind {
            // A parameter the parser made (`.x > 1`) has no text of its own.
            let text = self.module.source.text();
            for parameter in parameters {
                let written = text.get(parameter.span.start as usize..parameter.span.end as usize)
                    == Some(parameter.name.as_str());
                if parameter.ty.is_none() && written {
                    self.push(parameter.id, parameter.span.start, parameter.span.end);
                }
            }
        }
        crate::ast::walk_expression(self, expression);
    }
}

/// Whether `value` states its type where it is written: a record or a
/// variant built, a call with written type arguments, or a literal with a
/// suffix.
fn states_its_type(value: &Expression) -> bool {
    match &value.kind {
        ExpressionKind::Record { .. } | ExpressionKind::Variant { .. } => true,
        ExpressionKind::Turbofish { .. } => true,
        ExpressionKind::Call { callee, .. } => match &callee.kind {
            ExpressionKind::Turbofish { .. } => true,
            // `Option.Some(3)`: a variant, named by its union.
            ExpressionKind::Field { value, name } => {
                starts_upper(name)
                    && matches!(&value.kind, ExpressionKind::Name(owner) if starts_upper(owner))
            }
            _ => false,
        },
        ExpressionKind::Field { value, name } => {
            starts_upper(name)
                && matches!(&value.kind, ExpressionKind::Name(owner) if starts_upper(owner))
        }
        ExpressionKind::Literal(Literal::Integer(text) | Literal::Float(text)) => has_suffix(text),
        _ => false,
    }
}

fn starts_upper(name: &str) -> bool {
    name.chars().next().is_some_and(char::is_uppercase)
}

/// Whether a number literal ends in a width suffix: `5i64`, `0.1f32`.
fn has_suffix(text: &str) -> bool {
    let hex = text.starts_with("0x") || text.starts_with("0X");
    [
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
    ]
    .iter()
    .any(|suffix| text.ends_with(suffix))
        || (!hex && (text.ends_with("f32") || text.ends_with("f64")))
}

/// A type as source would write it: names without their module, and no
/// default allocator argument (`String`, not `core:String<core:Global>`).
fn short_type_text(ty: &TypeExpr) -> String {
    let full = crate::semantic::type_expr_text(ty);
    let mut short = String::with_capacity(full.len());
    let mut word = String::new();
    let flush = |word: &mut String, short: &mut String| {
        // `core:String` → `String`: keep what follows the last `:`.
        let name = word.rsplit(':').next().unwrap_or(word);
        short.push_str(name);
        word.clear();
    };
    for c in full.chars() {
        if c.is_alphanumeric() || c == '_' || c == ':' {
            word.push(c);
        } else {
            flush(&mut word, &mut short);
            short.push(c);
        }
    }
    flush(&mut word, &mut short);
    short.replace(", Global>", ">").replace("<Global>", "")
}
