//! The stage texts of the passes above the driver, which `struck stage
//! <name> <folder>…` prints and the tests compare with `compiler/`'s (04
//! §11.01.01). `driver::stage` holds the others: no module the driver
//! depends on may be named there.

use std::fmt::Write as _;
use std::path::Path;

use crate::diagnostic::Severity;
use crate::driver::stage::{optimized_text, verified_text, Sections};
use crate::driver::tree_text::quoted;
use crate::driver::CheckedProject;
use crate::lower::{LowerError, Program};

/// The text of a whole check of the project at `root` (04 §11.01.01): the
/// semantic model and the facts `symbol.inspect` gives of each module as
/// JSON, each declared type's layout in Rust's debug form, and every
/// diagnostic in order, one line each. The library's own entries are their
/// line count and checksum.
pub fn check_text(root: &Path) -> String {
    use crate::project::ThreadSite;
    use crate::resolver::{SymbolKey, SymbolKind};
    use crate::semantic;
    use crate::source::SourceRange;
    use crate::typecheck::Type;
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {}\n", error.code(), quoted(&error.to_string())),
    };
    let checked = crate::driver::check_project(project);
    let (resolved, analysis, model) = (&checked.resolved, &checked.analysis, &checked.model);
    let mut sections = Sections::new(resolved);
    let is_core = |module: &str| module == "core" || module == "builtin";
    sections.own_line("schema", model.schema_version.clone());
    sections.own_line("program", format!("{:?}", checked.program_name()));
    for info in &model.modules {
        sections.json_line(false, "modules", info);
    }
    for info in &model.symbols {
        sections.json_line(is_core(&info.symbol.module), "symbols", info);
    }
    for item in &model.extern_items {
        sections.json_line(is_core(&item.module), "extern_items", item);
    }
    for info in &model.types {
        sections.json_line(is_core(&info.r#type.module), "types", info);
    }
    for info in &model.expressions {
        sections.json_line(info.range.path.starts_with('<'), "expressions", info);
    }
    let table = crate::layout::type_table(resolved, &analysis.types);
    for module in &resolved.modules {
        if module.source_path.starts_with("<core>/") {
            continue;
        }
        let within = SourceRange {
            path: module.source_path.clone(),
            start_byte: 0,
            end_byte: module.source.text().len() as u32,
        };
        let types = &analysis.types;
        for info in semantic::closure_facts(types, &table, &analysis.closure_effects, &within) {
            sections.json_line(false, "closures", &info);
        }
        for info in semantic::method_call_facts(types, &within) {
            sections.json_line(false, "method_calls", &info);
        }
        for info in semantic::allocation_facts(types, &within) {
            sections.json_line(false, "allocations", &info);
        }
        for info in semantic::asset_facts(
            types,
            resolved.manifest.as_ref(),
            &checked.project.root,
            &within,
        ) {
            sections.json_line(false, "assets", &info);
        }
        for info in semantic::parallel_loop_facts(&analysis.parallel_loops, &within) {
            sections.json_line(false, "parallel_loops", &info);
        }
        for (field, site) in [("spawns", ThreadSite::Spawn), ("locks", ThreadSite::Lock)] {
            for info in semantic::thread_site_facts(&analysis.thread_sites, &within, site) {
                sections.json_line(false, field, &info);
            }
        }
        for info in semantic::pipeline_facts(&analysis.pipelines, &within) {
            sections.json_line(false, "pipelines", &info);
        }
        for fact in crate::disjoint::index_disjointness(&checked, &within) {
            sections.own_line("index_disjointness", format!("{fact:?}"));
        }
    }
    let plain_records = table
        .records
        .iter()
        .filter(|(_, entry)| entry.parameters.is_empty())
        .map(|(key, _)| key);
    let plain_unions = table
        .unions
        .iter()
        .filter(|(_, entry)| entry.parameters.is_empty())
        .map(|(key, _)| key);
    for key in plain_records.chain(plain_unions) {
        let row = Type::Named(key.clone(), Vec::new());
        let stored = Type::Named(
            SymbolKey {
                module: vec![crate::project::PRELUDE_MODULE.to_owned()],
                name: "Table".to_owned(),
                kind: SymbolKind::Type,
            },
            vec![row.clone()],
        );
        let layout = crate::layout::type_layout(&row, &table);
        sections.line("layout", format!("{key:?} {layout:?}"));
        let layout = crate::layout::type_layout(&stored, &table);
        sections.line("table", format!("{key:?} {layout:?}"));
        let columns = crate::layout::c_table(&row, &table);
        sections.line("c_table", format!("{key:?} {columns:?}"));
    }
    for diagnostic in &analysis.diagnostics {
        sections.own_line("diagnostics", format!("{diagnostic:?}"));
    }
    let mut text = String::new();
    sections.write(&mut text);
    text
}

/// The IR of the project at `root` from its `main`, or from its exports
/// when it has none, then the IR of its tests: each as lowered and after
/// every pass, with what the verifier and the passes say.
pub fn lower_text(root: &Path) -> String {
    let project = match crate::project::load_project(root) {
        Ok(project) => project,
        Err(error) => return format!("error {} {error}\n", error.code()),
    };
    let checked = crate::driver::check_project(project);
    let errors = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    if errors > 0 {
        return format!("errors {errors}\n");
    }
    let has_main = checked
        .resolved
        .modules
        .iter()
        .filter(|module| !module.source_path.starts_with("<core>/"))
        .flat_map(|module| &module.ast.declarations)
        .any(|declaration| {
            matches!(&declaration.kind, crate::ast::DeclarationKind::Function(function)
                if function.name == "main")
        });
    let entry = has_main.then_some("main");
    let mut text = String::new();
    program_text(
        &mut text,
        "program",
        crate::lower::lower_from(&checked, entry),
    );
    let tests = test_keys(&checked);
    if !tests.is_empty() {
        program_text(
            &mut text,
            "tests",
            crate::lower::lower_tests(&checked, &tests),
        );
    }
    text
}

fn test_keys(checked: &CheckedProject) -> Vec<crate::resolver::SymbolKey> {
    let mut keys = Vec::new();
    for module in &checked.resolved.modules {
        if module.module_path.first().map(String::as_str) != Some(crate::project::TEST_MODULE) {
            continue;
        }
        for declaration in &module.ast.declarations {
            let crate::ast::DeclarationKind::Function(function) = &declaration.kind else {
                continue;
            };
            if function.test.is_some() {
                keys.push(crate::resolver::SymbolKey {
                    module: module.module_path.clone(),
                    name: function.name.clone(),
                    kind: crate::resolver::SymbolKind::Function,
                });
            }
        }
    }
    keys
}

fn program_text(text: &mut String, name: &str, lowered: Result<Program, LowerError>) {
    let mut program = match lowered {
        Ok(program) => program,
        Err(error) => {
            writeln!(text, "{name} error {error}").unwrap();
            return;
        }
    };
    writeln!(text, "{name}").unwrap();
    if let Some(entry) = &program.entry {
        writeln!(text, "entry {entry}").unwrap();
    }
    for test in &program.tests {
        writeln!(text, "test {test}").unwrap();
    }
    for (symbol, at) in &program.imports {
        writeln!(
            text,
            "import {symbol} {}:{}..{}",
            at.path, at.start_byte, at.end_byte
        )
        .unwrap();
    }
    for dropped in &program.local_drops {
        let at = &dropped.function;
        write!(
            text,
            "drop {} {}:{}..{} {} {} {:?}",
            dropped.name,
            at.path,
            at.start_byte,
            at.end_byte,
            dropped.generic,
            dropped.called_once,
            dropped.state
        )
        .unwrap();
        for key in &dropped.declarations {
            write!(text, " {}:{}", key.module.0, key.node.0).unwrap();
        }
        text.push('\n');
    }
    text.push_str(&crate::ir::print_module(&program.module));
    if !verified_text(text, &program.module) {
        return;
    }
    optimized_text(text, name, &mut program.module);
}
