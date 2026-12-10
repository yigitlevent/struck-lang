use crate::source::SourceRange;
use serde::{Deserialize, Serialize};

mod catalog;
mod render;
#[cfg(test)]
mod tests;

pub use catalog::{diagnostic_code_catalog, explain_diagnostic_code};
pub use render::{render_human, render_machine, DiagnosticRenderError};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairCertainty {
    Proven,
    Suggested,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelatedLocation {
    pub message: String,
    pub range: SourceRange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TextEdit {
    pub range: SourceRange,
    pub replacement: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Repair {
    pub label: String,
    pub certainty: RepairCertainty,
    pub edits: Vec<TextEdit>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub rule: String,
    pub primary: SourceRange,
    pub related: Vec<RelatedLocation>,
    pub repairs: Vec<Repair>,
}

/// Keeps only the lexer and parse errors of a file that has any: the rest
/// of its diagnostics come from a recovered tree, where a dropped statement
/// leaves names unresolved, and would bury the one real mistake. Other
/// files keep theirs.
pub fn drop_follow_on_errors(diagnostics: &mut Vec<Diagnostic>) {
    let syntax = |diagnostic: &Diagnostic| {
        diagnostic.severity == Severity::Error
            && (diagnostic.code.starts_with('L') || diagnostic.code.starts_with('P'))
    };
    let broken = diagnostics
        .iter()
        .filter(|diagnostic| syntax(diagnostic))
        .map(|diagnostic| diagnostic.primary.path.clone())
        .collect::<std::collections::BTreeSet<_>>();
    if broken.is_empty() {
        return;
    }
    diagnostics
        .retain(|diagnostic| syntax(diagnostic) || !broken.contains(&diagnostic.primary.path));
}

/// Puts diagnostics in the one order every pass and the driver use.
pub fn sort_diagnostics(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(Diagnostic::order);
}

impl Diagnostic {
    /// The one diagnostic order: by path, start, code, rule, then message.
    #[must_use]
    pub fn order(&self, other: &Self) -> std::cmp::Ordering {
        (
            &self.primary.path,
            self.primary.start_byte,
            &self.code,
            &self.rule,
            &self.message,
        )
            .cmp(&(
                &other.primary.path,
                other.primary.start_byte,
                &other.code,
                &other.rule,
                &other.message,
            ))
    }

    /// An error with the rule the catalog records for `code`.
    pub fn error(code: &str, message: impl Into<String>, primary: SourceRange) -> Self {
        let rule = catalog::rule_of(code);
        debug_assert!(rule.is_some(), "`{code}` is not in the catalog");
        Self {
            code: code.to_owned(),
            severity: Severity::Error,
            message: message.into(),
            rule: rule.unwrap_or_default().to_owned(),
            primary,
            related: Vec::new(),
            repairs: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticCode {
    pub code: &'static str,
    pub summary: &'static str,
    pub rule: &'static str,
    pub cause: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticExplanation {
    pub code: String,
    pub summary: String,
    pub rule: String,
    pub cause: String,
    pub repairs: Vec<Repair>,
}
