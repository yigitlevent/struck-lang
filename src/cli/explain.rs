//! `struck explain`: SAI `code.explain` for one code, and
//! `symbol.inspect` for one symbol.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::json;

use super::graph::{target_of, Target};
use super::{sai_error, USAGE_ERROR};
use crate::project::PRELUDE_MODULE;
use crate::sai::{CodeExplainResult, Sai, SaiCallError, SymbolInspectResult};
use crate::semantic::{
    type_expr_text, EffectStatus, ParameterModeName, PassingMode, SemanticSymbolKind, TypeArgument,
    TypeExpr,
};

pub(super) fn run(code: &str, as_json: bool) -> ExitCode {
    let root = match std::env::current_dir() {
        Ok(root) => root,
        Err(error) => {
            eprintln!("struck explain: can't read the working directory: {error}");
            return ExitCode::from(USAGE_ERROR);
        }
    };
    let sai = Sai::new(root);
    let shown = if as_json {
        sai.dispatch("code.explain", json!({ "diagnostic_code": code }))
            .map(|result| result.to_string())
    } else {
        explanation(&sai, code)
    };
    match shown {
        Ok(text) => {
            outln!("{text}");
            ExitCode::SUCCESS
        }
        Err(SaiCallError::Operation(error)) if error.sai_code == "diagnostic.not_found" => {
            eprintln!(
                "struck explain: `{code}` isn't a diagnostic code in the catalog; codes look like `O0008`"
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("struck explain: {}", sai_error(&error));
            ExitCode::from(USAGE_ERROR)
        }
    }
}

/// `CODE: summary`, the rule, the cause, then the repairs if any.
pub(super) fn explanation(sai: &Sai, code: &str) -> Result<String, SaiCallError> {
    let value = sai.dispatch("code.explain", json!({ "diagnostic_code": code }))?;
    let result: CodeExplainResult =
        serde_json::from_value(value).map_err(|error| SaiCallError::Internal(error.to_string()))?;
    let mut text = format!(
        "{}: {}\nrule: {}\n\n{}",
        result.code, result.summary, result.rule, result.cause
    );
    if !result.repairs.is_empty() {
        text.push_str("\n\nrepairs:");
        for repair in &result.repairs {
            text.push_str(&format!("\n- {}", repair.label));
        }
    }
    Ok(text)
}

pub(super) fn usage(message: &str) -> ExitCode {
    eprintln!("struck explain: {message}");
    ExitCode::from(USAGE_ERROR)
}

/// `struck explain symbol NAME`: the symbol's signature, effects and
/// constraints, and with `examples` a checked usage example, common
/// mistakes and related symbols (05 §13.04 "Project context").
pub(super) fn symbol(root: Option<PathBuf>, name: &str, examples: bool, as_json: bool) -> ExitCode {
    let root = match super::project_root(root, "explain") {
        Ok(root) => root,
        Err(code) => return code,
    };
    let sai = Sai::newest(root.clone());
    let candidates = match target_of(&sai, &root, name) {
        Ok(Target::Symbol(symbol)) => vec![(symbol.module, symbol.name)],
        Ok(_) => return usage(&format!("`{name}` is not a symbol")),
        Err(reason) => match name.rsplit_once(':') {
            Some((module, bare)) => vec![(module.to_owned(), bare.to_owned())],
            // Not the project's: the prelude's, by its bare name.
            None if reason.starts_with("no symbol") => [PRELUDE_MODULE, "builtin"]
                .iter()
                .map(|module| ((*module).to_owned(), name.to_owned()))
                .collect(),
            None => {
                eprintln!("struck explain: {reason}");
                return ExitCode::from(USAGE_ERROR);
            }
        },
    };
    let kinds = [
        SemanticSymbolKind::Function,
        SemanticSymbolKind::Method,
        SemanticSymbolKind::Value,
        SemanticSymbolKind::Type,
    ];
    for (module, bare) in &candidates {
        for kind in kinds {
            let params = json!({
                "symbol": { "module": module, "name": bare, "kind": kind },
                "examples": examples
            });
            match sai.dispatch("symbol.inspect", params) {
                Ok(value) => {
                    let shown = if as_json {
                        Ok(value.to_string())
                    } else {
                        serde_json::from_value::<SymbolInspectResult>(value)
                            .map(|result| symbol_text(&result, &root))
                            .map_err(|error| error.to_string())
                    };
                    return match shown {
                        Ok(text) => {
                            outln!("{text}");
                            ExitCode::SUCCESS
                        }
                        Err(error) => {
                            eprintln!("struck explain: {error}");
                            ExitCode::FAILURE
                        }
                    };
                }
                Err(SaiCallError::Operation(error))
                    if matches!(
                        error.sai_code.as_str(),
                        "symbol.not_found" | "module.not_found"
                    ) => {}
                Err(error) => {
                    eprintln!("struck explain: {}", sai_error(&error));
                    return ExitCode::from(USAGE_ERROR);
                }
            }
        }
    }
    usage(&format!("no symbol `{name}` in the project or the prelude"))
}

/// `path:line:column` of `range`'s start, or `path` alone when the file
/// can't be read.
fn place(root: &Path, range: &crate::source::SourceRange) -> String {
    let Ok(text) = std::fs::read_to_string(root.join(&range.path)) else {
        return range.path.clone();
    };
    let Some(before) = text.get(..range.start_byte as usize) else {
        return range.path.clone();
    };
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("{}:{line}:{column}", range.path)
}

/// `ty` as source writes it: a prelude type bare, and a trailing
/// `Global` allocator left out (02 §08.02).
fn shown_type(ty: &TypeExpr) -> String {
    fn bare(ty: &TypeExpr) -> TypeExpr {
        let arguments = |arguments: &[TypeArgument]| {
            let mut arguments: Vec<TypeArgument> = arguments
                .iter()
                .map(|argument| match argument {
                    TypeArgument::Type(ty) => TypeArgument::Type(bare(ty)),
                    other => other.clone(),
                })
                .collect();
            if matches!(
                arguments.last(),
                Some(TypeArgument::Type(TypeExpr::Named { module, name, .. }))
                    if module.is_empty() && name == "Global"
            ) && arguments.len() > 1
            {
                arguments.pop();
            }
            arguments
        };
        match ty {
            TypeExpr::Named {
                module,
                name,
                arguments: named,
            } => TypeExpr::Named {
                module: if module == PRELUDE_MODULE {
                    String::new()
                } else {
                    module.clone()
                },
                name: name.clone(),
                arguments: arguments(named),
            },
            TypeExpr::Reference { mutable, target } => TypeExpr::Reference {
                mutable: *mutable,
                target: Box::new(bare(target)),
            },
            TypeExpr::Tuple { elements } => TypeExpr::Tuple {
                elements: elements.iter().map(bare).collect(),
            },
            TypeExpr::Function { parameters, result } => TypeExpr::Function {
                parameters: parameters.iter().map(bare).collect(),
                result: Box::new(bare(result)),
            },
            other => other.clone(),
        }
    }
    type_expr_text(&bare(ty))
}

/// The symbol's facts as text.
fn symbol_text(result: &SymbolInspectResult, root: &Path) -> String {
    let symbol = &result.symbol;
    let mut text = format!("{}:{}", symbol.module, symbol.name);
    if let Some(signature) = &result.signature {
        let parameters: Vec<String> = signature
            .parameters
            .iter()
            .map(|parameter| {
                let mode = match (parameter.mode, parameter.passing) {
                    (Some(ParameterModeName::Mut), _) | (None, PassingMode::MutableBorrow) => {
                        "mut "
                    }
                    (Some(ParameterModeName::Move), _) | (None, PassingMode::Value) => "move ",
                    _ => "",
                };
                // A read parameter's view is its mode, not its type
                // (02 §06.01.06 rule 6).
                let ty = match &parameter.r#type {
                    TypeExpr::Reference { target, .. } => target,
                    ty => ty,
                };
                format!("{mode}{}: {}", parameter.name, shown_type(ty))
            })
            .collect();
        text.push_str(&format!(
            "({}): {}",
            parameters.join(", "),
            shown_type(&signature.result)
        ));
    }
    if result.effects.status == EffectStatus::Known {
        let effects = if result.effects.names.is_empty() {
            "none".to_owned()
        } else {
            result.effects.names.join(", ")
        };
        text.push_str(&format!("\neffects: {effects}"));
        // Where the body gets each effect (03 §09.03.02), in the program's
        // own files.
        let own = result.effects.causes.iter().filter(|cause| {
            cause.range.path != crate::project::PRELUDE_CODE_PATH
                && cause.range.path != crate::project::PRELUDE_PATH
        });
        for cause in own {
            text.push_str(&format!(
                "\n  {}: {} at {}",
                cause.effect,
                cause.what,
                place(root, &cause.range)
            ));
        }
    }
    if !result.constraints.is_empty() {
        text.push_str(&format!("\nconstraints: {}", result.constraints.join(", ")));
    }
    let Some(usage) = &result.usage else {
        return text;
    };
    match (&usage.example, &usage.reason) {
        (Some(example), _) => {
            text.push_str("\n\nexample:");
            for line in example.lines() {
                text.push_str(&format!("\n  {line}"));
            }
        }
        (None, Some(reason)) => text.push_str(&format!("\n\nno example: {reason}")),
        (None, None) => {}
    }
    if !usage.mistakes.is_empty() {
        text.push_str("\n\ncommon mistakes:");
        for mistake in &usage.mistakes {
            text.push_str(&format!(
                "\n  {} {}: {}",
                mistake.code, mistake.rule, mistake.summary
            ));
        }
    }
    if !usage.related.is_empty() {
        text.push_str("\n\nrelated:");
        for related in &usage.related {
            text.push_str(&format!("\n  {}:{}", related.module, related.name));
        }
    }
    text
}
