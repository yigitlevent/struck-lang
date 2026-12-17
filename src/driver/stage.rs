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
        "format" => Some(format_text(source)),
        "ir" => Some(ir_text(source.text())),
        _ => None,
    }
}

/// The IR module `text` holds, as its printer writes it back and after every
/// IR pass, with what the verifier and the passes say.
fn ir_text(text: &str) -> String {
    let mut module = match crate::ir::parse_module(text) {
        Ok(module) => module,
        Err(error) => return format!("error {error}\n"),
    };
    let mut printed = crate::ir::print_module(&module);
    if verified_text(&mut printed, &module) {
        optimized_text(&mut printed, "module", &mut module);
    }
    printed
}

/// Adds `module` after every IR pass, its verifier errors and the passes'
/// remarks, one line each.
pub(crate) fn optimized_text(text: &mut String, name: &str, module: &mut crate::ir::Module) {
    use std::fmt::Write;
    let remarks = crate::opt::optimize(module, &crate::opt::Passes::ALL);
    writeln!(text, "{name} optimized").unwrap();
    text.push_str(&crate::ir::print_module(module));
    verified_text(text, module);
    for remark in &remarks {
        write!(
            text,
            "remark {} {} {}",
            remark.pass, remark.applied, remark.function
        )
        .unwrap();
        if let Some(loc) = remark.loc {
            write!(text, " {}:{}..{}", loc.file, loc.start, loc.end).unwrap();
        }
        for check in &remark.proven_checks {
            write!(text, " bb{check}").unwrap();
        }
        writeln!(text, " {}", remark.message).unwrap();
    }
}

/// Whether `module` verifies; its errors are added to `text`, one line each.
pub(crate) fn verified_text(text: &mut String, module: &crate::ir::Module) -> bool {
    use std::fmt::Write;
    let Err(errors) = crate::ir::verify(module) else {
        return true;
    };
    for error in errors {
        writeln!(text, "verify {:?} {error}", error.kind).unwrap();
    }
    false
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

/// The formatter's output (06 §15.15): `ok` and the formatted text, `syntax`
/// and the errors that stop it, or `mismatch` and why the result was refused.
fn format_text(source: &SourceFile) -> String {
    use crate::format::{format, FormatError};
    match format(source) {
        Ok(formatted) => format!("ok\n{formatted}"),
        Err(FormatError::Syntax(diagnostics)) => {
            let mut text = "syntax\n".to_owned();
            for diagnostic in &diagnostics {
                diagnostic_text(&mut text, diagnostic);
            }
            text
        }
        Err(FormatError::Mismatch(message)) => format!("mismatch {}\n", quoted(&message)),
    }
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

/// The text of the resolver's output for the project at `root`
/// (04 §11.01.01): a section for each module, its tree after the resolver's
/// changes by length and checksum and then what the resolver found in it,
/// a section for what no module holds, and the diagnostics. A prelude
/// module's section is its line count and checksum.
pub fn resolve_text(root: &std::path::Path) -> String {
    use crate::resolver::{resolve_project, NodeKey, ReferenceTarget};
    use crate::source::SourceRange;
    use std::fmt::Write;
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let resolved = resolve_project(&project);
    let count = resolved.modules.len();
    let module_of_path = |path: &str| {
        resolved
            .modules
            .iter()
            .position(|module| module.source_path == path)
            .unwrap_or(count)
    };
    // One section per module, and the last for what no module holds.
    let mut sections = vec![String::new(); count + 1];
    let key = |node: &NodeKey| format!("{}:{}", node.module.0, node.node.0);
    let range = |range: &SourceRange| {
        format!(
            "{} {} {}",
            quoted(&range.path),
            range.start_byte,
            range.end_byte
        )
    };
    let section = |node: &NodeKey| (node.module.0 as usize).min(count);
    for symbol in &resolved.symbols {
        let at = symbol
            .declaration
            .as_ref()
            .map_or(count, |declaration| module_of_path(&declaration.path));
        let declaration = symbol.declaration.as_ref().map_or("-".to_owned(), range);
        writeln!(
            sections[at],
            "symbol {} {} {:?} {:?} {} {declaration}",
            quoted(&symbol.key.module.join(":")),
            quoted(&symbol.key.name),
            symbol.key.kind,
            symbol.namespace,
            symbol.exported
        )
        .unwrap();
    }
    for reference in &resolved.references {
        let target = match &reference.target {
            ReferenceTarget::Global(global) => format!(
                "global {} {} {:?}",
                quoted(&global.module.join(":")),
                quoted(&global.name),
                global.kind
            ),
            ReferenceTarget::Local {
                name,
                declaration,
                node,
            } => format!(
                "local {} {} {}",
                quoted(name),
                range(declaration),
                key(node)
            ),
            ReferenceTarget::GlobalVariant(module, variant) => {
                format!("variant {} {}", quoted(module), quoted(variant))
            }
        };
        writeln!(
            sections[section(&reference.node)],
            "reference {} {} {} {target}",
            quoted(&reference.name),
            range(&reference.range),
            key(&reference.node)
        )
        .unwrap();
    }
    for (lambda, captures) in &resolved.captures {
        for capture in captures {
            writeln!(
                sections[section(lambda)],
                "capture {} {} {:?} {} {} {} {}",
                key(lambda),
                quoted(&capture.name),
                capture.kind,
                range(&capture.range),
                key(&capture.reference),
                key(&capture.declaration),
                capture.owned
            )
            .unwrap();
        }
    }
    for stage in &resolved.open_stages {
        writeln!(sections[section(stage)], "open {}", key(stage)).unwrap();
    }
    for (node, parameter) in &resolved.type_parameters {
        writeln!(
            sections[section(node)],
            "parameter {} {}{}",
            key(node),
            quoted(&parameter.name),
            names_text(&parameter.bounds)
        )
        .unwrap();
    }
    for (written, bound) in &resolved.associated_types {
        writeln!(
            sections[section(written)],
            "associated {} {}",
            key(written),
            key(bound)
        )
        .unwrap();
    }
    for (written, (parameter, name)) in &resolved.projections {
        writeln!(
            sections[section(written)],
            "projection {} {} {}",
            key(written),
            key(parameter),
            quoted(name)
        )
        .unwrap();
    }
    for (written, parameters) in &resolved.associated_type_parameters {
        let list: Vec<String> = parameters.iter().map(key).collect();
        writeln!(
            sections[section(written)],
            "associated parameters {}{}",
            key(written),
            names_text(&list)
        )
        .unwrap();
    }
    for (parameter, bounds) in &resolved.trait_bounds {
        let list: Vec<String> = bounds.iter().map(|bound| bound.id.0.to_string()).collect();
        writeln!(
            sections[section(parameter)],
            "bounds {}{}",
            key(parameter),
            names_text(&list)
        )
        .unwrap();
    }
    for (written, target) in &resolved.self_types {
        writeln!(
            sections[section(written)],
            "self {} {}",
            key(written),
            key(target)
        )
        .unwrap();
    }
    for (function, predicates) in &resolved.where_predicates {
        for predicate in predicates {
            let list: Vec<String> = predicate
                .bounds
                .iter()
                .map(|bound| bound.id.0.to_string())
                .collect();
            writeln!(
                sections[section(function)],
                "where {} {}{}",
                key(function),
                predicate.ty.id.0,
                names_text(&list)
            )
            .unwrap();
        }
    }
    for (body, signature) in &resolved.method_signatures {
        writeln!(
            sections[module_of_path(&body.path)],
            "signature {} {}",
            range(body),
            range(signature)
        )
        .unwrap();
    }
    for local in &resolved.locals {
        writeln!(
            sections[section(&local.node)],
            "binding {} {} {} {}",
            quoted(&local.name),
            range(&local.declaration),
            key(&local.node),
            local.scope_end
        )
        .unwrap();
    }
    let mut text = String::new();
    for (at, module) in resolved.modules.iter().enumerate() {
        let tree = super::tree_text::tree_text(&module.ast);
        writeln!(
            text,
            "module {} {} {}",
            quoted(&module.source_path),
            tree.len(),
            checksum(&tree)
        )
        .unwrap();
        if module.source_path.starts_with("<core>/") {
            writeln!(
                text,
                "lines {} {}",
                sections[at].lines().count(),
                checksum(&sections[at])
            )
            .unwrap();
        } else {
            text.push_str(&sections[at]);
        }
    }
    writeln!(
        text,
        "elsewhere {} {}",
        sections[count].lines().count(),
        checksum(&sections[count])
    )
    .unwrap();
    for diagnostic in &resolved.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    text
}

/// The text of the type checker's output for the project at `root`
/// (04 §11.01.01), after its elaboration of the tree (02 §06.01.06): each
/// module's tree by length and checksum, then each entry of
/// `TypeCheckOutput` as one line, `field` and the entry in Rust's debug
/// form, then the diagnostics. The entries that name none of the
/// project's modules are the same in every project: they are their line
/// count and checksum.
pub fn typecheck_text(root: &std::path::Path) -> String {
    use crate::resolver::resolve_project;
    use std::fmt::Write;
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let mut resolved = resolve_project(&project);
    let mut types = crate::typecheck::check_types(&resolved);
    crate::typecheck::elaborate::elaborate(&mut resolved, &mut types);
    let mut sections = Sections::new(&resolved);
    let mut line = |field: &str, entry: String| sections.line(field, entry);
    macro_rules! by_key {
        ($field:ident) => {
            for (key, value) in &types.$field {
                line(stringify!($field), format!("{key:?} {value:?}"));
            }
        };
    }
    macro_rules! each {
        ($field:ident) => {
            for item in &types.$field {
                line(stringify!($field), format!("{item:?}"));
            }
        };
    }
    line("broken", format!("{:?}", types.broken));
    by_key!(alias_expansions);
    by_key!(symbol_types);
    by_key!(local_types);
    by_key!(method_types);
    for expression in &types.expressions {
        line(
            "expressions",
            format!(
                "{:?} {:?} {:?}",
                expression.node, expression.range, expression.ty
            ),
        );
    }
    by_key!(captures);
    for instantiation in &types.instantiations {
        line("instantiations", format!("{instantiation:?}"));
    }
    by_key!(type_arguments);
    for implementation in &types.implementations {
        line("implementations", format!("{implementation:?}"));
    }
    by_key!(bound_receivers);
    by_key!(method_calls);
    each!(text_receivers);
    by_key!(operator_impls);
    by_key!(pipeline_names);
    by_key!(impl_patterns);
    by_key!(impl_trait_arguments);
    by_key!(allocations);
    by_key!(asset_reads);
    line("copy_types", format!("{:?}", types.copy_types));
    by_key!(union_codes);
    by_key!(declared_shapes);
    each!(fn_bound_arguments);
    each!(thread_arguments);
    for (key, name) in &types.thread_parameters {
        line("thread_parameters", format!("{key:?} {name:?}"));
    }
    each!(text_calls);
    for coercion in &types.dynamic_coercions {
        line("dynamic_coercions", format!("{coercion:?}"));
    }
    each!(view_coercions);
    by_key!(lent_types);
    each!(moved_places);
    each!(moved_parameters);
    by_key!(parameter_modes);
    each!(elaborated);
    by_key!(elaborations);
    by_key!(written_variants);
    by_key!(positional_patterns);
    by_key!(pattern_references);
    by_key!(owned_lets);
    by_key!(let_choices);
    by_key!(stated_moves);
    by_key!(dynamic_traits);
    by_key!(thread_safety);
    by_key!(derived_traits);
    by_key!(sort_keys);
    by_key!(closure_thread_safety);
    for ((node, name), value) in &types.inherited {
        line("inherited", format!("{node:?} {name:?} {value:?}"));
    }
    by_key!(nominal_calls);
    let mut text = String::new();
    for module in &resolved.modules {
        let tree = super::tree_text::tree_text(&module.ast);
        writeln!(
            text,
            "module {} {} {}",
            quoted(&module.source_path),
            tree.len(),
            checksum(&tree)
        )
        .unwrap();
    }
    sections.write(&mut text);
    for diagnostic in &types.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    text
}

/// A stage's entries as lines, split in two: those that name one of the
/// project's modules, by id or by path, and the rest, which are the same in
/// every project and are written as their line count and checksum.
pub(crate) struct Sections {
    own_ids: std::collections::BTreeSet<String>,
    own_paths: std::collections::BTreeSet<String>,
    own: String,
    core: String,
}

impl Sections {
    pub(crate) fn new(resolved: &crate::resolver::ResolvedProject) -> Self {
        let own_modules = || {
            resolved
                .modules
                .iter()
                .filter(|module| !module.source_path.starts_with("<core>/"))
        };
        Self {
            own_ids: own_modules()
                .map(|module| module.id.0.to_string())
                .collect(),
            own_paths: own_modules()
                .map(|module| format!("{:?}", module.module_path))
                .collect(),
            own: String::new(),
            core: String::new(),
        }
    }

    fn names_own(&self, entry: &str) -> bool {
        let ids = entry.match_indices("ModuleId(").any(|(at, marker)| {
            let rest = &entry[at + marker.len()..];
            rest.find(')')
                .is_some_and(|end| self.own_ids.contains(&rest[..end]))
        });
        let paths = entry.match_indices("module: [").any(|(at, _)| {
            let rest = &entry[at + "module: ".len()..];
            rest.find(']')
                .is_some_and(|end| self.own_paths.contains(&rest[..=end]))
        });
        ids || paths
    }

    /// Adds the line `field entry` to its section.
    pub(crate) fn line(&mut self, field: &str, entry: String) {
        use std::fmt::Write;
        let section = if self.names_own(&entry) {
            &mut self.own
        } else {
            &mut self.core
        };
        writeln!(section, "{field} {entry}").unwrap();
    }

    /// Adds the line `field entry` to the project's section.
    pub(crate) fn own_line(&mut self, field: &str, entry: String) {
        use std::fmt::Write;
        writeln!(self.own, "{field} {entry}").unwrap();
    }

    /// Adds the line `field value`, the value as JSON, to the library's
    /// section when `core`, else to the project's.
    pub(crate) fn json_line(&mut self, core: bool, field: &str, value: &impl serde::Serialize) {
        use std::fmt::Write;
        let section = if core { &mut self.core } else { &mut self.own };
        let json = serde_json::to_string(value).expect("the model is written as JSON");
        writeln!(section, "{field} {json}").unwrap();
    }

    /// The project's lines, then the rest as `prelude <lines> <checksum>`.
    pub(crate) fn write(&self, text: &mut String) {
        use std::fmt::Write;
        text.push_str(&self.own);
        writeln!(
            text,
            "prelude {} {}",
            self.core.lines().count(),
            checksum(&self.core)
        )
        .unwrap();
    }
}

/// The text of the ownership pass's output for the project at `root`
/// (04 §11.01.01): each entry of its analysis as one line, `field` and the
/// entry in Rust's debug form, then its diagnostics. The entries that name
/// none of the project's modules are their line count and checksum; the
/// safety facts are the project's alone.
pub fn ownership_text(root: &std::path::Path) -> String {
    use crate::resolver::resolve_project;
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let mut resolved = resolve_project(&project);
    let mut types = crate::typecheck::check_types(&resolved);
    crate::typecheck::elaborate::elaborate(&mut resolved, &mut types);
    let lookups = crate::ownership::Lookups::new(&resolved, &types);
    let safety = crate::ownership::analyze_safety(&lookups);
    let mut sections = Sections::new(&resolved);
    for fact in &safety.facts {
        sections.own_line("facts", format!("{fact:?}"));
    }
    for (key, drops) in &safety.drops {
        sections.line("drops", format!("{key:?} {drops:?}"));
    }
    for drop in &safety.local_drops {
        sections.line("local_drops", format!("{drop:?}"));
    }
    for key in &safety.called_once {
        sections.line("called_once", format!("{key:?}"));
    }
    for parallel in &safety.parallel_loops {
        sections.own_line("parallel_loops", format!("{parallel:?}"));
    }
    for (key, sources) in &safety.result_sources {
        sections.line("result_sources", format!("{key:?} {sources:?}"));
    }
    for fact in &safety.index_disjointness {
        sections.own_line("index_disjointness", format!("{fact:?}"));
    }
    for (key, fields) in &safety.method_fields {
        sections.line("method_fields", format!("{key:?} {fields:?}"));
    }
    let mut text = String::new();
    sections.write(&mut text);
    for diagnostic in &safety.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    text
}

/// The text of the effects pass's output for the project at `root`
/// (04 §11.01.01): each function's effects and their causes, the closures',
/// the chains, the thread and lock calls and the pass's diagnostics.
pub fn effects_text(root: &std::path::Path) -> String {
    use crate::resolver::resolve_project;
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let mut resolved = resolve_project(&project);
    let mut types = crate::typecheck::check_types(&resolved);
    crate::typecheck::elaborate::elaborate(&mut resolved, &mut types);
    let lookups = crate::ownership::Lookups::new(&resolved, &types);
    let safety = crate::ownership::analyze_safety(&lookups);
    let effects = crate::effects::check_effects(&lookups, &safety.drops);
    let mut sections = Sections::new(&resolved);
    for (key, set) in &effects.known {
        sections.line("known", format!("{key:?} {set:?}"));
    }
    for (key, causes) in &effects.causes {
        sections.line("causes", format!("{key:?} {causes:?}"));
    }
    for key in &effects.computed {
        sections.line("computed", format!("{key:?}"));
    }
    for (key, set) in &effects.closures {
        sections.line("closures", format!("{key:?} {set:?}"));
    }
    for pipeline in &effects.pipelines {
        sections.line("pipelines", format!("{pipeline:?}"));
    }
    for site in &effects.thread_sites {
        sections.own_line("thread_sites", format!("{site:?}"));
    }
    let mut text = String::new();
    sections.write(&mut text);
    for diagnostic in &effects.diagnostics {
        diagnostic_text(&mut text, diagnostic);
    }
    text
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
