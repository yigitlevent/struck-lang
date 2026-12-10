//! `signature.help`: the signature of the call a cursor is in, for editors.
//!
//! A call being typed (`add(1, `) seldom parses. The text up to the
//! cursor finds the innermost open `(` and counts the commas before the
//! cursor at its level: that is the argument being written. The call's
//! arguments are then replaced by `()` (or `();` when no `)` closes it):
//! each edit is only parsed, and the one with the fewest syntax errors is
//! checked, as in `scope.names`. The callee comes from the checker's
//! records of that text, as in `symbol.at`; its parameters come from its
//! declaration's text.

use super::at::{word_at, Finder};
use super::helpers::project_error;
use super::*;
use crate::source::SourceRange;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureHelpParams {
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
pub struct SignatureHelpResult {
    /// The call the cursor is in; `null` outside a call's parentheses, or
    /// when the callee is no function or method the checker resolved.
    pub signature: Option<CallSignature>,
    /// The snapshot of the text as checked, with the call's arguments
    /// replaced.
    pub meta: ResultMeta,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CallSignature {
    /// The callee's declaration without its body (`let add(a: i32, b: i32): i32`).
    pub label: String,
    /// The parameters an argument list gives, in order: without `this`
    /// when the call has a receiver (`p.shift(…)`), with it when the
    /// method is named through its type (`Point.shift(&p, …)`).
    pub parameters: Vec<SignatureParameter>,
    /// The index in `parameters` of the argument at the cursor; it may be
    /// past the last one.
    pub active_parameter: u32,
    /// The callee, when it is a project symbol.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<SymbolRef>,
    /// Where the callee is declared, as in `symbol.at`.
    pub declarations: Vec<SourceRange>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignatureParameter {
    /// Byte offsets of the parameter (`b: i32`) in `label`.
    pub start: u32,
    pub end: u32,
}

pub(crate) fn signature_help(
    session: &Session,
    params: SignatureHelpParams,
) -> Result<SignatureHelpResult, SaiCallError> {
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
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let call = open_call(&text, offset);

    let edits = match &call {
        Some(call) => {
            let before = &text[..call.open];
            match close_of(&text, offset) {
                Some(close) => vec![text.clone(), format!("{before}(){}", &text[close + 1..])],
                None => vec![
                    format!("{before}(){}", &text[offset..]),
                    format!("{before}();{}", &text[offset..]),
                ],
            }
        }
        None => vec![text.clone()],
    };
    let mut best: Option<(usize, ModuleSource)> = None;
    for edited in edits {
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
    let checked_text = module.source.text().to_owned();
    let mut attempt = project;
    attempt
        .modules
        .retain(|candidate| candidate.source_path != path);
    attempt.modules.push(module);
    attempt
        .modules
        .sort_by(|left, right| left.source_path.cmp(&right.source_path));
    let (checked, snapshot) = session.check_unrecorded(attempt, None)?;
    let finder = Finder {
        checked: &checked,
        path: &path,
        text: &checked_text,
    };
    let signature = call.and_then(|call| signature_of(&finder, &call));
    Ok(SignatureHelpResult {
        signature,
        meta: ResultMeta {
            truncated: false,
            continuation: None,
            snapshot: session.meta_snapshot(&snapshot),
        },
    })
}

/// The innermost call whose `(` is open at the cursor.
struct OpenCall {
    /// The byte of its `(`.
    open: usize,
    /// The commas at its level before the cursor.
    commas: usize,
}

/// The innermost `(` open at `offset`, read from the file's start past
/// strings and `//` comments; `None` when the innermost open bracket is
/// a `[` or `{`, or no `(` is open.
fn open_call(text: &str, offset: usize) -> Option<OpenCall> {
    let bytes = text.as_bytes();
    // Each open bracket, its byte and the commas at its level.
    let mut open: Vec<(u8, usize, usize)> = Vec::new();
    let mut at = 0;
    while at < offset {
        match bytes[at] {
            b'"' => {
                at += 1;
                while at < offset && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                while at < offset && bytes[at] != b'\n' {
                    at += 1;
                }
            }
            bracket @ (b'(' | b'[' | b'{') => open.push((bracket, at, 0)),
            b')' | b']' | b'}' => {
                open.pop();
            }
            b',' => {
                if let Some(innermost) = open.last_mut() {
                    innermost.2 += 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    // A string or a comment still open at the cursor holds no call.
    if at > offset {
        return None;
    }
    match open.last()? {
        &(b'(', open, commas) => Some(OpenCall { open, commas }),
        _ => None,
    }
}

/// The `)` that closes the call the cursor is in, before the statement
/// it is in ends.
fn close_of(text: &str, offset: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate().skip(offset) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' if depth == 0 => return Some(at),
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b';' if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

fn signature_of(finder: &Finder, call: &OpenCall) -> Option<CallSignature> {
    let (start, end) = word_at(finder.text, call.open)?;
    if end != call.open {
        return None;
    }
    let callee = finder.at(start)?;
    if !matches!(callee.kind, SymbolAtKind::Function | SymbolAtKind::Method) {
        return None;
    }
    let declaration = callee.declarations.first()?;
    let declared = finder
        .checked
        .resolved
        .modules
        .iter()
        .find(|module| module.source_path == declaration.path)?;
    let label = header(declared.source.text(), declaration)?;
    let mut parameters = parameters(&label)?;
    // `p.shift(…)`: the receiver is `this`; `Point.shift(…)` names it.
    let receiver = start > 0
        && finder.text.as_bytes()[start - 1] == b'.'
        && !word_at(finder.text, start - 1)
            .and_then(|(word, _)| finder.at(word))
            .is_some_and(|before| before.kind == SymbolAtKind::Type);
    let takes_this = parameters.first().is_some_and(|first| {
        let written = &label[first.start as usize..first.end as usize];
        written
            .trim_start_matches(['&', ' '])
            .trim_start_matches("mut ")
            .trim()
            == "this"
    });
    if receiver && takes_this {
        parameters.remove(0);
    }
    Some(CallSignature {
        label,
        parameters,
        active_parameter: call.commas as u32,
        symbol: callee.symbol,
        declarations: callee.declarations,
    })
}

/// The declaration's text without its body or its `;`, on one line.
fn header(text: &str, declaration: &SourceRange) -> Option<String> {
    let whole = text.get(declaration.start_byte as usize..declaration.end_byte as usize)?;
    let mut depth = 0i32;
    let body = whole.char_indices().find(|&(_, c)| {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            _ => {}
        }
        (c == '{' || c == ';') && depth <= 0
    });
    let head = body.map_or(whole, |(at, _)| &whole[..at]);
    let label = head.split_whitespace().collect::<Vec<_>>().join(" ");
    // `(a: i32, b: i32 )` from a declaration broken over lines.
    let label = label.replace("( ", "(").replace(" )", ")");
    (!label.is_empty()).then_some(label)
}

/// The parameters in `label`'s first top-level `( … )`, split at its
/// top-level commas.
fn parameters(label: &str) -> Option<Vec<SignatureParameter>> {
    let bytes = label.as_bytes();
    let mut angle = 0i32;
    let open = label.bytes().enumerate().position(|(_, byte)| {
        match byte {
            b'<' => angle += 1,
            b'>' => angle -= 1,
            _ => {}
        }
        byte == b'(' && angle == 0
    })?;
    let mut parameters = Vec::new();
    let mut depth = 0i32;
    let mut from = open + 1;
    for at in open + 1..bytes.len() {
        match bytes[at] {
            // The `>` of a function type's `->` closes nothing.
            b'>' if bytes[at - 1] == b'-' => {}
            b'(' | b'<' | b'[' | b'{' => depth += 1,
            b')' if depth == 0 => {
                push_parameter(label, from, at, &mut parameters);
                return Some(parameters);
            }
            b')' | b'>' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                push_parameter(label, from, at, &mut parameters);
                from = at + 1;
            }
            _ => {}
        }
    }
    None
}

fn push_parameter(label: &str, from: usize, to: usize, parameters: &mut Vec<SignatureParameter>) {
    let written = &label[from..to];
    let start = from + (written.len() - written.trim_start().len());
    let end = to - (written.len() - written.trim_end().len());
    if start < end {
        parameters.push(SignatureParameter {
            start: start as u32,
            end: end as u32,
        });
    }
}
