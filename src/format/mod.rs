//! The formatter (06 §15.15): one layout for `.sr` and `.srd` files,
//! without options. It prints the file's own tokens in order; the syntax
//! tree decides where lines break and how far they indent.

mod build;
mod code;
mod doc;
mod items;
mod roles;
#[cfg(test)]
mod tests;

use crate::ast::{DeclarationKind, Module};
use crate::diagnostic::{Diagnostic, Severity};
use crate::lexer::{self, LexOutput};
use crate::parser;
use crate::source::SourceFile;

#[derive(Clone, Debug, PartialEq)]
pub enum FormatError {
    /// The file has a lexical or parse error, so it is not formatted.
    Syntax(Vec<Diagnostic>),
    /// The formatted text would not parse to the file's tree or keep its
    /// comments; the file is left alone.
    Mismatch(String),
}

/// The file's text in the canonical layout.
pub fn format(source: &SourceFile) -> Result<String, FormatError> {
    let parsed = parser::parse(source);
    let errors: Vec<Diagnostic> = parsed
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .cloned()
        .collect();
    if !errors.is_empty() {
        return Err(FormatError::Syntax(errors));
    }
    // A redundant `@effects` or `@derive` goes first; the rest is laid out
    // from the text without it, and checked against that text's tree.
    let stripped = without_redundant_attributes(source, &parsed.module);
    let (source, parsed) = match &stripped {
        Some(text) => {
            let file = SourceFile::new(source.path(), text)
                .map_err(|_| FormatError::Mismatch("the file is too large".to_owned()))?;
            let parsed = parser::parse(&file);
            (std::borrow::Cow::Owned(file), parsed)
        }
        None => (std::borrow::Cow::Borrowed(source), parsed),
    };
    let lexed = lexer::lex(&source);
    let text = layout(source.text(), &lexed, &parsed.module);
    verify(&source, &lexed, &parsed.module, &text)?;
    Ok(text)
}

/// The text of a file without its redundant attributes, or `None` when
/// it has none (06 §15.15 rule 3):
/// - in a `.sr` file, the `@effects` its functions with a body state:
///   their effects are computed (03 §09.03.01). A trait's methods,
///   `extern` items and every `.srd` signature keep theirs, and so does a
///   placeholder body, whose stated set is the only one (04 §11.02);
/// - a `@derive` naming only traits a type has from its parts (W0005,
///   01 §05.04.07).
///
/// The space after each removed attribute goes with it, as the W0006 and
/// W0005 repairs remove it.
fn without_redundant_attributes(source: &SourceFile, module: &Module) -> Option<String> {
    let in_source = source.path().ends_with(".sr");
    let text = source.text();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut remove = |span: crate::source::Span| {
        let start = span.start as usize;
        let mut end = span.end as usize;
        while text
            .as_bytes()
            .get(end)
            .is_some_and(u8::is_ascii_whitespace)
        {
            end += 1;
        }
        spans.push((start, end));
    };
    for declaration in &module.declarations {
        match &declaration.kind {
            // A method body states none: its effects are the `.srd`
            // signature's.
            DeclarationKind::Function(function) if in_source => {
                let Some(effects) = &function.effects else {
                    continue;
                };
                if function.body.is_some() && !crate::project::is_placeholder_body(function) {
                    remove(effects.span);
                }
            }
            DeclarationKind::Type(_) => {
                for attribute in &declaration.attributes {
                    if crate::project::known::is_redundant_derive(attribute) {
                        remove(attribute.span);
                    }
                }
            }
            _ => {}
        }
    }
    if spans.is_empty() {
        return None;
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in spans {
        out.push_str(&text[at..start]);
        at = end;
    }
    out.push_str(&text[at..]);
    Some(out)
}

fn layout(text: &str, lexed: &LexOutput, module: &Module) -> String {
    let tokens = &lexed.tokens[..lexed.tokens.len().saturating_sub(1)];
    let roles = roles::roles(tokens, module);
    let mut builder = build::Builder::new(text, tokens, &lexed.comments, roles);
    let docs = builder.module(module);
    let mut out = doc::render(&docs, 0);
    let kept = out.trim_end().len();
    out.truncate(kept);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Checks that `formatted` parses to the tree of the input, with its
/// imports sorted, and keeps every comment.
fn verify(
    source: &SourceFile,
    lexed: &LexOutput,
    module: &Module,
    formatted: &str,
) -> Result<(), FormatError> {
    let output = SourceFile::new(source.path(), formatted)
        .map_err(|_| FormatError::Mismatch("the formatted file is too large".to_owned()))?;
    let reparsed = parser::parse(&output);
    if let Some(error) = reparsed
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err(FormatError::Mismatch(format!(
            "the formatted file does not parse: {}",
            error.message
        )));
    }
    if shape(module) != shape(&reparsed.module) {
        return Err(FormatError::Mismatch(
            "the formatted file parses to another tree".to_owned(),
        ));
    }
    let comments = |text: &str, lexed: &LexOutput| {
        let mut list: Vec<String> = lexed
            .comments
            .iter()
            .map(|comment| {
                text[comment.span.start as usize..comment.span.end as usize]
                    .trim_end()
                    .to_owned()
            })
            .collect();
        list.sort();
        list
    };
    if comments(source.text(), lexed) != comments(formatted, &lexer::lex(&output)) {
        return Err(FormatError::Mismatch(
            "the formatted file lost or changed a comment".to_owned(),
        ));
    }
    Ok(())
}

/// The tree as text without positions or node numbers, its imports first
/// and sorted, as the formatter prints them.
pub(crate) fn shape(module: &Module) -> String {
    let mut module = module.clone();
    let (mut imports, rest): (Vec<_>, Vec<_>) = module
        .declarations
        .into_iter()
        .partition(|declaration| matches!(declaration.kind, DeclarationKind::Import(_)));
    for declaration in &mut imports {
        if let DeclarationKind::Import(import) = &mut declaration.kind {
            import.items.sort_by(|a, b| a.name.cmp(&b.name));
        }
    }
    imports.sort_by(|a, b| match (&a.kind, &b.kind) {
        (DeclarationKind::Import(a), DeclarationKind::Import(b)) => a.module.cmp(&b.module),
        _ => std::cmp::Ordering::Equal,
    });
    imports.extend(rest);
    module.declarations = imports;
    module.node_count = 0;
    without_spacing_in_patterns(&without_positions(&format!("{module:?}")))
}

/// A `for` loop over a tuple pattern names its element by the pattern's
/// text, spacing included; the spacing is the formatter's to change.
fn without_spacing_in_patterns(text: &str) -> String {
    const MARKS: [&str; 2] = ["binding: \"(", "Name(\"("];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let found = MARKS
            .iter()
            .filter_map(|mark| rest.find(mark).map(|at| (at, *mark)))
            .min();
        let Some((at, mark)) = found else {
            break;
        };
        out.push_str(&rest[..at + mark.len()]);
        let after = &rest[at + mark.len()..];
        let close = after.find('"').unwrap_or(after.len());
        let pattern = after[..close]
            .replace("\\n", "")
            .replace("\\r", "")
            .replace("\\t", "");
        out.extend(pattern.chars().filter(|c| !c.is_whitespace()));
        rest = &after[close..];
    }
    out.push_str(rest);
    out
}

/// Debug text with every span, node id and byte offset taken out.
fn without_positions(text: &str) -> String {
    const MARKS: [&str; 3] = ["Span { start: ", "NodeId(", "attribute_start: "];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let found = MARKS
            .iter()
            .filter_map(|mark| rest.find(mark).map(|at| (at, *mark)))
            .min();
        let Some((at, mark)) = found else {
            break;
        };
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let skip = if mark.starts_with("Span") {
            after.find('}').map_or(after.len(), |close| close + 1)
        } else {
            let digits = &after[mark.len()..];
            mark.len()
                + digits
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(digits.len())
        };
        rest = &after[skip..];
    }
    out.push_str(rest);
    out
}
