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

/// A project ready to lower and its entry, `main` when it has one; the text
/// of what stops it otherwise.
fn lowered_input(root: &Path) -> Result<(CheckedProject, Option<&'static str>), String> {
    let project = crate::project::load_project(root)
        .map_err(|error| format!("error {} {error}\n", error.code()))?;
    let checked = crate::driver::check_project(project);
    let errors = checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    if errors > 0 {
        return Err(format!("errors {errors}\n"));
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
    Ok((checked, has_main.then_some("main")))
}

/// The IR of the project at `root` from its `main`, or from its exports
/// when it has none, then the IR of its tests: each as lowered and after
/// every pass, with what the verifier and the passes say.
pub fn lower_text(root: &Path) -> String {
    let (checked, entry) = match lowered_input(root) {
        Ok(input) => input,
        Err(text) => return text,
    };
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

/// The LLVM text of the project at `root` from its `main`, or from its
/// exports when it has none, before and after the IR passes, then that of
/// its tests.
pub fn llvm_text(root: &Path) -> String {
    let (checked, entry) = match lowered_input(root) {
        Ok(input) => input,
        Err(text) => return text,
    };
    let mut text = String::new();
    for (name, optimized) in [("program", false), ("optimized", true)] {
        match crate::native::stage_ir(&checked, entry, optimized) {
            Ok(ir) => write!(text, "{name}\n{ir}").unwrap(),
            Err(error) => writeln!(text, "{name} error {error}").unwrap(),
        }
    }
    let tests = test_keys(&checked);
    if !tests.is_empty() {
        match crate::native::stage_tests_ir(&checked, &tests) {
            Ok(ir) => write!(text, "tests\n{ir}").unwrap(),
            Err(error) => writeln!(text, "tests error {error}").unwrap(),
        }
    }
    text
}

/// What the project at `root`'s `main` does when built at `-O2` and run:
/// its exit status, or the signal that stopped it, and its output.
pub fn native_text(root: &Path) -> String {
    let (checked, entry) = match lowered_input(root) {
        Ok(input) => input,
        Err(text) => return text,
    };
    if entry.is_none() {
        return "no main\n".to_owned();
    }
    let run = match crate::native::build_and_run(&checked, "main", "-O2", None) {
        Ok(run) => run,
        Err(error) => return format!("error {error}\n"),
    };
    let mut text = match run.status {
        Some(code) => format!("status {code}\n"),
        None => "signal\n".to_owned(),
    };
    // A program that prints its own path names its scratch folder, which
    // differs on every run.
    let stdout = if run.stdout.contains("/struck-native-") {
        "(names its scratch folder)"
    } else {
        run.stdout.as_str()
    };
    write!(text, "stdout\n{stdout}\nstderr\n{}\n", run.stderr).unwrap();
    for (path, contents) in &run.changed_files {
        write!(text, "file {path}\n{contents}\n").unwrap();
    }
    text
}

/// What the interpreter does with the project at `root` (04 §11.01.06):
/// its pure tests' V diagnostics and how many it left to `struck test`, its
/// `main` within the check's limits, then each test's result as `struck
/// test` gives it in the interpreter.
pub fn test_text(root: &Path) -> String {
    use crate::interp::{Limit, Limits, Outcome};
    let (mut checked, entry) = match lowered_input(root) {
        Ok(input) => input,
        Err(text) => return text,
    };
    crate::verify::run_pure_tests(&mut checked);
    let mut text = format!("left {}\n", checked.tests_left);
    for diagnostic in &checked.analysis.diagnostics {
        if diagnostic.code.starts_with('V') {
            writeln!(text, "{diagnostic:?}").unwrap();
        }
    }
    if entry.is_some() {
        let limits = Limits {
            steps: Some(crate::verify::STEPS_PER_PROJECT),
            depth: Some(crate::verify::DEPTH),
            ..Limits::default()
        };
        let run = crate::interp::ir::run_main(
            &checked,
            "main",
            limits,
            &crate::interp::inputs::RunInputs::default(),
        );
        text.push_str("main ");
        match &run.outcome {
            Outcome::Returned(value) => writeln!(text, "returned {}", quoted(value)),
            Outcome::Aborted(_) => writeln!(text, "aborted"),
            Outcome::Exited(code) => writeln!(text, "exited {code}"),
            Outcome::Unsupported(why) => writeln!(text, "unsupported {}", quoted(why)),
            Outcome::Fault(why) => writeln!(text, "fault {}", quoted(why)),
            Outcome::Limit(Limit::Steps) => writeln!(text, "limit steps"),
            Outcome::Limit(Limit::Depth) => writeln!(text, "limit depth"),
        }
        .unwrap();
        if let Some(report) = &run.report {
            writeln!(text, "report {}", quoted(report)).unwrap();
        }
        for (label, lines) in [
            ("printed", &run.printed),
            ("destroyed", &run.destroyed),
            ("error", &run.errors),
        ] {
            for line in lines {
                writeln!(text, "{label} {}", quoted(line)).unwrap();
            }
        }
        writeln!(text, "output {}", quoted(&run.output)).unwrap();
        for (path, contents) in &run.changed_files {
            writeln!(text, "file {} {}", quoted(path), quoted(contents)).unwrap();
        }
    }
    let tests = crate::verify::tests(&checked);
    for result in crate::verify::run::run_tests(&checked, &tests) {
        use crate::verify::run::TestOutcome;
        write!(
            text,
            "test {} {}:{} ",
            quoted(&result.name),
            result.path,
            result.line
        )
        .unwrap();
        match &result.outcome {
            TestOutcome::Passed => text.push_str("passed\n"),
            TestOutcome::NotRun { reason } => writeln!(text, "not run {}", quoted(reason)).unwrap(),
            TestOutcome::Failed {
                report,
                left,
                right,
                printed,
                assert,
            } => {
                writeln!(text, "failed {}", quoted(report)).unwrap();
                for (label, side) in [("assert", assert), ("left", left), ("right", right)] {
                    if let Some(side) = side {
                        writeln!(text, "{label} {}", quoted(side)).unwrap();
                    }
                }
                for line in printed {
                    writeln!(text, "printed {}", quoted(line)).unwrap();
                }
            }
        }
    }
    text
}

/// The responses of an SAI session to the transcript at `path`
/// (`sai::transcript`).
pub fn sai_text(path: &Path) -> String {
    crate::sai::transcript::replay(path)
}

pub(crate) fn test_keys(checked: &CheckedProject) -> Vec<crate::resolver::SymbolKey> {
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
