//! The text of each stage's output, which `struck stage <name> <file>…`
//! prints and the tests compare with `compiler/`'s, the compiler written in
//! Struck (04 §11.01.01).

use super::tree_text::{quoted, tree_text};
use crate::diagnostic::Diagnostic;
use crate::lexer::{lex, Keyword, LexOutput, StringPiece, TokenKind};
use crate::parser::{nesting_diagnostics, parse};
use crate::source::SourceFile;

/// The text of the stages up to `stage` on `source`; `None` for a stage with
/// no text.
pub fn stage_text(stage: &str, source: &SourceFile) -> Option<String> {
    match stage {
        "lex" => Some(lex_text(&lex(source))),
        "parse" => Some(parse_text(source)),
        _ => None,
    }
}

/// The text of the lexer's output: a line per token, comment, diagnostic,
/// repair and edit, every range in bytes.
fn lex_text(output: &LexOutput) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for token in &output.tokens {
        let kind = match &token.kind {
            TokenKind::Identifier => "Identifier".to_owned(),
            TokenKind::Keyword(Keyword::Self_) => "Keyword SelfType".to_owned(),
            TokenKind::Keyword(keyword) => format!("Keyword {keyword:?}"),
            TokenKind::IntegerLiteral { suffix, text } => {
                format!("Integer {} {}", optional(suffix), optional(text))
            }
            TokenKind::FloatLiteral { suffix } => format!("Float {}", optional(suffix)),
            TokenKind::StringLiteral(value) => format!("String {}", quoted(value)),
            TokenKind::InterpolatedString(pieces) => {
                let mut kind = "Interpolated".to_owned();
                for piece in pieces {
                    match piece {
                        StringPiece::Text(written) => {
                            write!(kind, " text {}", quoted(written)).unwrap();
                        }
                        StringPiece::Part(span) => {
                            write!(kind, " part {} {}", span.start, span.end).unwrap();
                        }
                    }
                }
                kind
            }
            TokenKind::CharacterLiteral(value) => format!("Character {}", quoted(value)),
            TokenKind::BooleanLiteral(value) => format!("Boolean {value}"),
            TokenKind::Symbol(symbol) => format!("Symbol {symbol:?}"),
            TokenKind::Eof => "Eof".to_owned(),
        };
        writeln!(text, "token {} {} {kind}", token.span.start, token.span.end).unwrap();
    }
    for comment in &output.comments {
        let form = if comment.block { "block" } else { "line" };
        writeln!(
            text,
            "comment {} {} {form}",
            comment.span.start, comment.span.end
        )
        .unwrap();
    }
    for diagnostic in &output.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    text
}

fn optional(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("-")
}

/// The syntax tree (`driver::tree_text`), then the diagnostics the parser
/// gave, the lexer's among them, and then those of the nesting limit.
fn parse_text(source: &SourceFile) -> String {
    let output = parse(source);
    let mut text = tree_text(&output.module);
    for diagnostic in &output.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    for diagnostic in &nesting_diagnostics(&output.module, source) {
        diagnostic_text(&mut text, diagnostic);
    }
    text
}

/// A line for a diagnostic, and for each of its repairs and their edits.
fn diagnostic_text(text: &mut String, diagnostic: &Diagnostic) {
    use crate::diagnostic::RepairCertainty;
    use std::fmt::Write;
    let place = &diagnostic.primary;
    writeln!(
        text,
        "diagnostic {} {} {} {}",
        diagnostic.code,
        place.start_byte,
        place.end_byte,
        quoted(&diagnostic.message)
    )
    .unwrap();
    for repair in &diagnostic.repairs {
        let certainty = match repair.certainty {
            RepairCertainty::Proven => "proven",
            RepairCertainty::Suggested => "suggested",
        };
        writeln!(text, "repair {certainty} {}", quoted(&repair.label)).unwrap();
        for edit in &repair.edits {
            writeln!(
                text,
                "edit {} {} {}",
                edit.range.start_byte,
                edit.range.end_byte,
                quoted(&edit.replacement)
            )
            .unwrap();
        }
    }
}

/// The text of the project loader's output for the project at `root`
/// (04 §11.01.01): its modules, the manifest's diagnostics, the packages of
/// its graph and what reading them found, and the prelude it loads, each
/// prelude text by its length and checksum.
pub fn project_text(root: &std::path::Path) -> String {
    use crate::project::{load_project, prelude_modules, ModuleSource};
    use std::fmt::Write;
    let project = match load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let mut text = String::new();
    let module_line = |text: &mut String, module: &ModuleSource| {
        let kind = match module.kind {
            crate::project::ModuleKind::Code => "code",
            crate::project::ModuleKind::Schema => "schema",
        };
        writeln!(
            text,
            "module {} {kind} {} {} {}",
            quoted(&module.source_path),
            module.module_path.join(":"),
            module.source.text().len(),
            checksum(module.source.text())
        )
        .unwrap();
    };
    for module in &project.modules {
        module_line(&mut text, module);
    }
    match &project.manifest {
        None => text.push_str("manifest none\n"),
        Some(file) => {
            writeln!(text, "manifest {}", checksum(file.text())).unwrap();
            if let Err(diagnostics) = crate::project::manifest::parse_manifest(file.text()) {
                for diagnostic in &diagnostics {
                    diagnostic_text(&mut text, diagnostic);
                }
            }
        }
    }
    let packages = &project.packages;
    for package in &packages.packages {
        writeln!(
            text,
            "package {} {}{}",
            package.name,
            quoted(&crate::project::packages::relative_path(
                &package.folder,
                &project.root
            )),
            names_text(&package.dependencies)
        )
        .unwrap();
        for module in &package.modules {
            module_line(&mut text, module);
        }
    }
    writeln!(text, "direct{}", names_text(&packages.direct)).unwrap();
    writeln!(text, "dev{}", names_text(&packages.direct_dev)).unwrap();
    for locked in &packages.lock.packages {
        let field = |value: &Option<String>| value.as_deref().map_or("-".to_owned(), quoted);
        writeln!(
            text,
            "lock {} {} {} {} {} {} {}{}",
            locked.name,
            field(&locked.path),
            field(&locked.url),
            field(&locked.folder),
            field(&locked.version),
            field(&locked.commit),
            field(&locked.hash),
            names_text(&locked.dependencies)
        )
        .unwrap();
    }
    for diagnostic in &packages.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    for module in prelude_modules(&project) {
        module_line(&mut text, &module);
    }
    text
}

/// Each of `names` after a space.
fn names_text(names: &[String]) -> String {
    names.iter().map(|name| format!(" {name}")).collect()
}

/// The 64-bit FNV-1a hash of `text`'s bytes, in hexadecimal: a prelude
/// text is compared by it, not printed.
fn checksum(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}
