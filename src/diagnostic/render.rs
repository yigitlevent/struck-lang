use std::fmt;

use crate::source::{SourceMap, SourceRange};

use super::{Diagnostic, Severity};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiagnosticRenderError {
    MissingSource(String),
    InvalidRange(SourceRange),
}

impl fmt::Display for DiagnosticRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingSource(path) => write!(formatter, "source `{path}` is unavailable"),
            Self::InvalidRange(range) => write!(
                formatter,
                "range {}..{} is invalid for source `{}`",
                range.start_byte, range.end_byte, range.path
            ),
        }
    }
}

impl std::error::Error for DiagnosticRenderError {}

pub fn render_human(
    diagnostic: &Diagnostic,
    sources: &SourceMap,
) -> Result<String, DiagnosticRenderError> {
    fn location(range: &SourceRange, sources: &SourceMap) -> Result<String, DiagnosticRenderError> {
        let source = sources
            .get(&range.path)
            .ok_or_else(|| DiagnosticRenderError::MissingSource(range.path.clone()))?;
        if sources.slice(range).is_none() {
            return Err(DiagnosticRenderError::InvalidRange(range.clone()));
        }
        let position = source
            .line_column(range.start_byte)
            .ok_or_else(|| DiagnosticRenderError::InvalidRange(range.clone()))?;
        Ok(format!(
            "{}:{}:{}",
            range.path, position.line, position.column
        ))
    }

    let primary = location(&diagnostic.primary, sources)?;
    let severity = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note => "note",
    };
    let mut rendered = format!(
        "{primary}: {severity}[{}]: {}",
        diagnostic.code, diagnostic.message
    );
    for related in &diagnostic.related {
        rendered.push_str(&format!(
            "\n  = {}: {}",
            location(&related.range, sources)?,
            related.message
        ));
    }
    Ok(rendered)
}

pub fn render_machine(diagnostic: &Diagnostic) -> Result<String, serde_json::Error> {
    serde_json::to_string(diagnostic)
}
