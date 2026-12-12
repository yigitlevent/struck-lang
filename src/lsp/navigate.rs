//! Hover and go to definition, from SAI `symbol.at`.

use super::diagnostics::Texts;
use super::position::Encoding;
use crate::sai::{LocalBinding, SymbolAt, SymbolAtKind};
use crate::semantic::{type_expr_text, TypeExpr};
use crate::source::SourceRange;
use lsp_types::{
    GotoDefinitionResponse, Hover, HoverContents, Location, MarkupContent, MarkupKind,
};

/// The longest declaration a hover shows, in lines.
const MAX_LINES: usize = 30;

/// A parameter as its declaration writes it: its mode, then the type the
/// mode gives a view of (02 §06.01.06).
fn parameter_text(target: &SymbolAt) -> String {
    use crate::semantic::ParameterModeName;
    let mode = match target.mode {
        Some(ParameterModeName::Mut) => "mut ",
        Some(ParameterModeName::Move) => "move ",
        _ => "",
    };
    let written = match (&target.r#type, target.mode) {
        (
            Some(TypeExpr::Reference { target, .. }),
            Some(ParameterModeName::Read | ParameterModeName::Mut),
        ) => Some(target.as_ref()),
        (ty, _) => ty.as_ref(),
    };
    match written {
        Some(ty) => format!("{mode}{}: {}", target.name, type_expr_text(ty)),
        None => format!("{mode}{}", target.name),
    }
}

/// A type's derived traits (01 §05.04.07): "derived: `Clone`, `Eq`,
/// `Show`; no `Ord`: its field `owner` (`String`) has none".
fn derived_text(traits: &[crate::semantic::DerivedTraitInfo]) -> Option<String> {
    let has: Vec<String> = traits
        .iter()
        .filter(|derived| derived.derived)
        .map(|derived| format!("`{}`", derived.r#trait))
        .collect();
    let mut parts = Vec::new();
    if !has.is_empty() {
        parts.push(format!("derived: {}", has.join(", ")));
    }
    for derived in traits {
        if let Some(blocked_by) = &derived.blocked_by {
            parts.push(format!("no `{}`: {blocked_by}", derived.r#trait));
        }
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// What a method's call lends of `this` (02 §06.01.08): `lends: writes
/// `burned`; reads `ships``, or why it lends the whole receiver.
fn receiver_fields_text(fields: Option<&crate::semantic::ReceiverFields>) -> Option<String> {
    let fields = fields?;
    if let Some(whole) = &fields.whole {
        return Some(format!("lends all of `this`: {whole}"));
    }
    let quoted = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !fields.writes.is_empty() {
        parts.push(format!("writes {}", quoted(&fields.writes)));
    }
    if !fields.reads.is_empty() {
        parts.push(format!("reads {}", quoted(&fields.reads)));
    }
    Some(if parts.is_empty() {
        "lends nothing of `this`".to_owned()
    } else {
        format!("lends of `this`: {}", parts.join("; "))
    })
}

/// What hovering `target` shows: its declaration as code, then the
/// comment above the declaration.
pub fn hover(target: &SymbolAt, texts: &mut Texts, encoding: Encoding) -> Hover {
    let declared = target
        .declarations
        .first()
        .and_then(|declaration| Some((declaration, texts.text(&declaration.path)?)));
    let ty = target
        .r#type
        .as_ref()
        .map(|ty| format!(": {}", type_expr_text(ty)));
    let code = match target.kind {
        SymbolAtKind::Local if target.binding == Some(LocalBinding::Parameter) => {
            parameter_text(target)
        }
        SymbolAtKind::Local => format!("let {}{}", target.name, ty.unwrap_or_default()),
        SymbolAtKind::Field => format!("{}{}", target.name, ty.unwrap_or_default()),
        _ if target.derived_signature.is_some() => {
            target.derived_signature.clone().unwrap_or_default()
        }
        _ => declared
            .as_ref()
            .and_then(|(declaration, text)| signature(text, declaration))
            .map(|code| match (target.kind, &target.symbol) {
                (SymbolAtKind::Variant, Some(symbol)) => variant_text(&code, &symbol.name),
                _ => code,
            })
            .unwrap_or_else(|| {
                let name = target
                    .symbol
                    .as_ref()
                    .map_or(target.name.as_str(), |symbol| symbol.name.as_str());
                match &target.r#type {
                    // A function without a declaration: `let i64.fromLossy(usize): i64`.
                    Some(crate::semantic::TypeExpr::Function { parameters, result }) => format!(
                        "let {name}({}): {}",
                        parameters
                            .iter()
                            .map(type_expr_text)
                            .collect::<Vec<_>>()
                            .join(", "),
                        type_expr_text(result)
                    ),
                    _ => format!(
                        "{} {name}{}",
                        kind_word(target.kind),
                        ty.unwrap_or_default()
                    ),
                }
            }),
    };
    // Effects the declaration doesn't spell: computed ones are marked
    // (03 §09.03.01).
    let code = if target.effects.is_empty() || code.contains("@effects") {
        code
    } else if target.effects_computed {
        format!(
            "@effects({}) // computed\n{code}",
            target.effects.join(", ")
        )
    } else {
        format!("@effects({})\n{code}", target.effects.join(", "))
    };
    let mut value = format!("```struck\n{code}\n```");
    if target.binding == Some(LocalBinding::View) {
        value.push_str("\n\na view of its place: using it moves nothing");
    }
    if let Some(fields) = receiver_fields_text(target.receiver_fields.as_ref()) {
        value.push_str("\n\n");
        value.push_str(&fields);
    }
    if let Some(derived) = derived_text(&target.derived_traits) {
        value.push_str("\n\n");
        value.push_str(&derived);
    }
    // The comments right above each declaration: the `.srd` one, then the
    // `.sr` body's, each once.
    let mut comments: Vec<String> = Vec::new();
    for declaration in &target.declarations {
        let comment = texts
            .text(&declaration.path)
            .and_then(|text| comment_above(&text, declaration));
        if let Some(comment) = comment.filter(|comment| !comments.contains(comment)) {
            comments.push(comment);
        }
    }
    for comment in comments {
        value.push_str("\n\n");
        value.push_str(&comment);
    }
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value,
        }),
        range: texts.range(&target.range, encoding).map(|(_, range)| range),
    }
}

/// Where `target` is declared: the `.srd` declaration, then the `.sr`
/// body; `None` when none is in a file (a builtin or prelude symbol).
pub fn definition(
    target: &SymbolAt,
    texts: &mut Texts,
    encoding: Encoding,
) -> Option<GotoDefinitionResponse> {
    let locations = target
        .declarations
        .iter()
        .filter_map(|declaration| texts.range(declaration, encoding))
        .map(|(uri, range)| Location { uri, range })
        .collect::<Vec<_>>();
    (!locations.is_empty()).then_some(GotoDefinitionResponse::Array(locations))
}

/// The declaration's text without a body: a schema declaration whole, a
/// code declaration up to its body's `{`.
fn signature(text: &str, declaration: &SourceRange) -> Option<String> {
    let whole = text.get(declaration.start_byte as usize..declaration.end_byte as usize)?;
    let head = if declaration.path.ends_with(".sr") {
        let mut depth = 0i32;
        let body = whole.char_indices().find(|&(_, c)| {
            match c {
                '(' | '<' | '[' => depth += 1,
                ')' | '>' | ']' => depth -= 1,
                _ => {}
            }
            c == '{' && depth <= 0
        });
        body.map_or(whole, |(at, _)| &whole[..at])
    } else {
        whole
    };
    let lines = head.trim().lines().collect::<Vec<_>>();
    let mut shown = lines[..lines.len().min(MAX_LINES)].join("\n");
    if lines.len() > MAX_LINES {
        shown.push_str("\n…");
    }
    (!shown.is_empty()).then_some(shown)
}

/// A variant's declaration (`| Circle { r: i32 }`) named with its union,
/// `qualified` (`Shape.Circle { r: i32 }`).
fn variant_text(declared: &str, qualified: &str) -> String {
    let written = declared.trim_start().trim_start_matches('|').trim_start();
    let short = qualified.rsplit('.').next().unwrap_or(qualified);
    match written.strip_prefix(short) {
        Some(payload) => format!("{qualified}{payload}"),
        None => qualified.to_owned(),
    }
}

/// The `//` lines right above the declaration, without their markers,
/// past any `@` attribute lines between them; `None` for a declaration
/// that doesn't start its line (a parameter).
fn comment_above(text: &str, declaration: &SourceRange) -> Option<String> {
    let before = text.get(..declaration.start_byte as usize)?;
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    if !before[line_start..].trim().is_empty() {
        return None;
    }
    let mut comment = before[..line_start]
        .lines()
        .rev()
        .map(str::trim)
        .skip_while(|line| line.starts_with('@'))
        .take_while(|line| line.starts_with("//"))
        .map(|line| line.trim_start_matches('/').trim())
        .collect::<Vec<_>>();
    comment.reverse();
    let comment = comment.join("\n");
    (!comment.is_empty()).then_some(comment)
}

fn kind_word(kind: SymbolAtKind) -> &'static str {
    match kind {
        SymbolAtKind::Type => "type",
        SymbolAtKind::Trait => "trait",
        SymbolAtKind::Variant => "variant",
        SymbolAtKind::Function | SymbolAtKind::Method | SymbolAtKind::Value => "let",
        SymbolAtKind::Local => "let",
        SymbolAtKind::Field => "field",
        SymbolAtKind::Test => "test",
    }
}
