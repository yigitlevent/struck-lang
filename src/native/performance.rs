//! Performance facts of a native build (04 §11.04): what
//! the program allocates, copies and moves, how it calls, which bounds
//! checks stay, which chains fuse, and what the optimizers did. Sections
//! are kept apart: guaranteed facts come from the checked program and its
//! IR after the IR passes, and are the same for the same input; estimates
//! are the compiler's guesses; optimizer remarks come from `clang` and
//! depend on its version; unavailable data says what the report lacks.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::process::Command;

use crate::driver::CheckedProject;
use crate::ir::{
    AbortKind, AggregateKind, Callee, Function, IrType, Loc, Module, Operand, Place, Root, Rvalue,
    StatementKind, TerminatorKind,
};
use crate::opt::Passes;

use super::{prelude_locator, prepare, write, NativeError, Scratch};

/// One fact: its kind (`allocation`, `copy`, `move`, `static call`,
/// `dynamic call`, `bounds check`, `fusion`, `pass`, `code size`,
/// `inlining`, `vectorization`), the function it is in, where, and what.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub kind: String,
    pub function: String,
    pub at: Option<String>,
    pub detail: String,
}

/// The performance facts of one build of an entry function.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct PerformanceReport {
    pub entry: String,
    pub level: String,
    /// Facts the compiler guarantees for this input and level.
    pub guaranteed: Vec<Fact>,
    /// The compiler's estimates, such as each instantiation's code size.
    pub estimates: Vec<Fact>,
    /// LLVM's inlining and vectorization remarks.
    pub optimizer: Vec<Fact>,
    /// What the report can't say, and why.
    pub unavailable: Vec<String>,
}

/// The performance report of `checked`'s entry function `entry` built at
/// `level` (`-O0`, `-O2`).
pub fn performance(
    checked: &CheckedProject,
    entry: &str,
    level: &str,
) -> Result<PerformanceReport, NativeError> {
    let (program, remarks) = prepare(checked, entry, Passes::for_level(level))?;
    let module = &program.module;
    let locate = prelude_locator(checked, &module.files);
    let at = |loc: Option<Loc>| loc.map(&locate);
    let mut report = PerformanceReport {
        entry: entry.to_owned(),
        level: level.to_owned(),
        ..PerformanceReport::default()
    };
    for function in &module.functions {
        // The bounds checks a loop's copy tests once, before it.
        let tested: HashSet<u32> = remarks
            .iter()
            .filter(|remark| remark.function == function.symbol)
            .flat_map(|remark| remark.proven_checks.iter().copied())
            .collect();
        facts(module, function, &tested, &at, &mut report.guaranteed);
    }
    for pipeline in &checked.analysis.pipelines {
        let chain = format!(
            "{} into `{}`",
            pipeline
                .steps
                .iter()
                .map(|step| format!("`{step}`"))
                .collect::<Vec<_>>()
                .join(", "),
            pipeline.consumer
        );
        let detail = if pipeline.fused {
            format!("{chain} run as one loop, with no intermediate collection")
        } else {
            format!(
                "{chain} run step by step: {}",
                pipeline.reason.as_deref().unwrap_or("not fused")
            )
        };
        report.guaranteed.push(Fact {
            kind: "fusion".to_owned(),
            function: String::new(),
            at: checked
                .project
                .source_map()
                .ok()
                .and_then(|map| map.line_column(&pipeline.range))
                .map(|place| format!("{}:{}:{}", pipeline.range.path, place.line, place.column)),
            detail,
        });
    }
    for parallel in &checked.analysis.parallel_loops {
        report.guaranteed.push(Fact {
            kind: "parallel".to_owned(),
            function: String::new(),
            at: checked
                .project
                .source_map()
                .ok()
                .and_then(|map| map.line_column(&parallel.range))
                .map(|place| format!("{}:{}:{}", parallel.range.path, place.line, place.column)),
            detail: "`parallel for` split into one run of neighbouring iterations per worker, \
                     the first `count % workers` runs one longer; the workers need no scratch \
                     memory, and the first parallel loop of a run starts them (04 §11.02)"
                .to_owned(),
        });
    }
    for remark in &remarks {
        report.guaranteed.push(Fact {
            kind: "pass".to_owned(),
            function: remark.function.clone(),
            at: at(remark.loc),
            detail: format!(
                "{} {}: {}",
                remark.pass,
                if remark.applied { "applied" } else { "missed" },
                source_symbols(&remark.message, '`')
            ),
        });
    }
    for cost in module.instantiations() {
        report.estimates.push(Fact {
            kind: "code size".to_owned(),
            function: cost.symbol.clone(),
            at: None,
            detail: format!(
                "{}: {} IR statements and terminators",
                source_name(&cost.symbol),
                cost.size
            ),
        });
    }
    match llvm_remarks(checked, entry, level) {
        Ok(Some(facts)) => report.optimizer = facts,
        Ok(None) => report.unavailable.push(format!(
            "LLVM remarks: `clang` doesn't optimize at {level}, so it neither inlines nor vectorizes"
        )),
        Err(reason) => report
            .unavailable
            .push(format!("LLVM remarks: {reason}")),
    }
    report
        .unavailable
        .push("measured run times: no benchmark has run".to_owned());
    Ok(report)
}

/// The guaranteed facts of one function, in block order. `tested` holds
/// the abort blocks of the bounds checks tested once before their loop.
fn facts(
    module: &Module,
    function: &Function,
    tested: &HashSet<u32>,
    at: &dyn Fn(Option<Loc>) -> Option<String>,
    out: &mut Vec<Fact>,
) {
    // Where the block being read was inlined, when it was.
    let inlined: Cell<Option<Loc>> = Cell::new(None);
    let fact = |kind: &str, loc: Option<Loc>, detail: String| {
        let (at, detail) = match inlined.get() {
            Some(call) => (
                at(Some(call)),
                match at(loc) {
                    Some(from) => format!("{detail}, inlined from {from}"),
                    None => format!("{detail}, inlined"),
                },
            ),
            None => (at(loc), detail),
        };
        Fact {
            kind: kind.to_owned(),
            function: function.symbol.clone(),
            at,
            detail,
        }
    };
    // A copy or move of a whole local that lives in memory: a `memcpy` of
    // its bytes.
    let moved = |operand: &Operand, loc: Option<Loc>, out: &mut Vec<Fact>| {
        let (kind, place) = match operand {
            Operand::Copy(place) => ("copy", place),
            Operand::Move(place) => ("move", place),
            Operand::Const(_) => return,
        };
        let Some(ty) = local_type(function, place) else {
            return;
        };
        if crate::llvm::is_memory(ty) {
            out.push(fact(kind, loc, format!("a `{}`", source_type(module, ty))));
        }
    };
    for (number, block) in function.blocks.iter().enumerate() {
        inlined.set(block.inlined_at);
        for statement in &block.statements {
            let loc = statement.loc;
            match &statement.kind {
                StatementKind::Assign(_, rvalue) => match rvalue {
                    Rvalue::Aggregate(AggregateKind::Box, operands) => out.push(fact(
                        "allocation",
                        loc,
                        if operands.len() > 1 {
                            "a box in an arena".to_owned()
                        } else {
                            "a box".to_owned()
                        },
                    )),
                    Rvalue::Reserve(ty, _) => out.push(fact(
                        "allocation",
                        loc,
                        format!(
                            "memory set aside for a `{}` (a `try` form)",
                            source_type(module, ty)
                        ),
                    )),
                    Rvalue::Use(operand) => moved(operand, loc, out),
                    Rvalue::Aggregate(_, operands) => {
                        for operand in operands {
                            moved(operand, loc, out);
                        }
                    }
                    _ => {}
                },
                StatementKind::Resize { .. } => out.push(fact(
                    "allocation",
                    loc,
                    "a buffer resize: it allocates, grows or frees".to_owned(),
                )),
                StatementKind::TableResize { .. } => out.push(fact(
                    "allocation",
                    loc,
                    "a table's columns resized: they allocate, grow or free".to_owned(),
                )),
                _ => {}
            }
        }
        let loc = block.terminator.loc;
        match &block.terminator.kind {
            TerminatorKind::Call { callee, args, .. } => {
                for arg in args {
                    moved(arg, loc, out);
                }
                if let Some(name) = match callee {
                    Callee::Direct(symbol) => allocating_prelude_operation(module, symbol),
                    _ => None,
                } {
                    out.push(fact(
                        "allocation",
                        loc,
                        format!("a call to `{name}`, which allocates"),
                    ));
                }
                out.push(match callee {
                    Callee::Direct(symbol) => {
                        fact("static call", loc, format!("`{}`", source_name(symbol)))
                    }
                    Callee::Indirect(_) => {
                        fact("dynamic call", loc, "through a function value".to_owned())
                    }
                    Callee::Dynamic(slot) => fact(
                        "dynamic call",
                        loc,
                        format!("through a `dyn` value's vtable, slot {slot}"),
                    ),
                });
            }
            TerminatorKind::Return(operand) => moved(operand, loc, out),
            TerminatorKind::Abort(AbortKind::Bounds { index, .. }) => out.push(fact(
                "bounds check",
                loc,
                if tested.contains(&(number as u32)) {
                    "tested once before the loop".to_owned()
                } else {
                    match index {
                        Operand::Const(_) => {
                            "kept: the length is only known at run time".to_owned()
                        }
                        _ => "kept: the index is only known at run time".to_owned(),
                    }
                },
            )),
            _ => {}
        }
    }
}

/// `Ty.name` when `symbol` is a prelude operation that allocates (02 §07.06),
/// as `Rc.new` is.
fn allocating_prelude_operation(module: &Module, symbol: &str) -> Option<String> {
    let function = module.functions.iter().find(|f| f.symbol == symbol)?;
    let path = match &function.instance {
        Some(instance) => instance.generic.clone(),
        None => symbol.strip_prefix("_S.")?.to_owned(),
    };
    let name = path.strip_prefix("core.")?;
    crate::project::known::known_qualified(name)
        .filter(|known| known.allocates)
        .map(|_| name.to_owned())
}

/// A function symbol or type name as the source writes it (04 §11.04):
/// without `_S.`, the `core` module or the default `Global` allocator.
fn source_name(name: &str) -> String {
    let name = name.strip_prefix("_S.").unwrap_or(name);
    let name = name.strip_prefix("core.").unwrap_or(name);
    name.replace(", Global>", ">").replace("<Global>", "")
}

/// `text` with each symbol between `quote`s (`` `_S.core.Vec.new<i32>` ``)
/// as the source writes it.
fn source_symbols(text: &str, quote: char) -> String {
    let mut out = String::new();
    for (index, part) in text.split(quote).enumerate() {
        if index > 0 {
            out.push(quote);
        }
        if index % 2 == 1 && part.starts_with("_S.") {
            out.push_str(&source_name(part));
        } else {
            out.push_str(part);
        }
    }
    out
}

/// A type as the source writes it.
fn source_type(module: &Module, ty: &IrType) -> String {
    let each = |types: &[IrType]| {
        types
            .iter()
            .map(|ty| source_type(module, ty))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match ty {
        IrType::Named(index) => match module.types.get(*index as usize) {
            Some(def) => source_name(&def.name),
            None => crate::ir::type_text(module, ty),
        },
        IrType::Dyn(index) => match module.dyns.get(*index as usize) {
            Some(def) => format!("dyn {}", source_name(&def.name)),
            None => crate::ir::type_text(module, ty),
        },
        IrType::Ptr { mutable, target } => format!(
            "&{}{}",
            if *mutable { "mut " } else { "" },
            source_type(module, target)
        ),
        IrType::Array(element, length) => {
            format!("[{}; {length}]", source_type(module, element))
        }
        IrType::Tuple(elements) if elements.len() == 1 => format!("({},)", each(elements)),
        IrType::Tuple(elements) => format!("({})", each(elements)),
        _ => crate::ir::type_text(module, ty),
    }
}

/// The type of `place` when it is a whole local.
fn local_type<'f>(function: &'f Function, place: &Place) -> Option<&'f IrType> {
    match (&place.root, place.projections.is_empty()) {
        (Root::Local(index), true) => function.locals.get(*index as usize).map(|local| &local.ty),
        _ => None,
    }
}

/// LLVM's inlining and vectorization remarks on the program at `level`:
/// `None` at `-O0`, an error when `clang` can't give them.
fn llvm_remarks(
    checked: &CheckedProject,
    entry: &str,
    level: &str,
) -> Result<Option<Vec<Fact>>, String> {
    if level == "-O0" {
        return Ok(None);
    }
    if !super::clang_available() {
        return Err("`clang` is not on PATH".to_owned());
    }
    let ir = super::llvm_ir_at(checked, entry, level).map_err(|error| error.to_string())?;
    let dir = Scratch::new().map_err(|error| error.to_string())?;
    write(&dir.path().join("program.ll"), &ir).map_err(|error| error.to_string())?;
    let output = Command::new("clang")
        .current_dir(dir.path())
        .arg(level)
        .args(["-c", "-w", "-o", "program.o", "program.ll"])
        // A later `-Rpass=` replaces an earlier one, so one pattern each.
        .args([
            "-Rpass=^(inline|loop-vectorize)$",
            "-Rpass-missed=^(inline|loop-vectorize)$",
        ])
        .output()
        .map_err(|error| format!("couldn't run `clang` ({error})"))?;
    if !output.status.success() {
        return Err("`clang` couldn't compile the program".to_owned());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let mut facts = Vec::new();
    for line in text.lines() {
        // `path:line:column: remark: message`, or for LLVM IR input
        // `remark: path:line:column: message`.
        let Some((place, rest)) = (match line.strip_prefix("remark: ") {
            Some(rest) => remark_place(rest),
            None => line.split_once(": remark: "),
        }) else {
            continue;
        };
        let (message, tag) = match rest.rsplit_once(" [-R") {
            Some((message, tag)) => (message, tag),
            None => (rest, ""),
        };
        let kind = if tag.contains("vectorize") {
            "vectorization"
        } else {
            "inlining"
        };
        facts.push(Fact {
            kind: kind.to_owned(),
            function: String::new(),
            at: Some(place.trim_start_matches("./").to_owned()),
            detail: source_symbols(message, '\''),
        });
    }
    Ok(Some(facts))
}

/// Splits `path:line:column: message` after its place.
fn remark_place(text: &str) -> Option<(&str, &str)> {
    let mut end = 0;
    for _ in 0..3 {
        end += text[end..].find(':')? + 1;
    }
    Some((&text[..end - 1], text[end..].trim_start()))
}

impl fmt::Display for PerformanceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Performance of `{}` at {}", self.entry, self.level)?;
        section(f, "Guaranteed", &self.guaranteed)?;
        section(f, "Estimates", &self.estimates)?;
        section(f, "Optimizer remarks", &self.optimizer)?;
        writeln!(f, "\nUnavailable ({})", self.unavailable.len())?;
        for item in &self.unavailable {
            writeln!(f, "  {item}")?;
        }
        Ok(())
    }
}

/// One section of the text: its totals by kind, most first, then its
/// facts by function, in the order the functions first appear.
fn section(f: &mut fmt::Formatter<'_>, title: &str, facts: &[Fact]) -> fmt::Result {
    writeln!(f, "\n{title} ({})", facts.len())?;
    if facts.is_empty() {
        return Ok(());
    }
    let mut totals: Vec<(&str, usize)> = Vec::new();
    let mut groups: Vec<(&str, Vec<&Fact>)> = Vec::new();
    let mut group_of: HashMap<&str, usize> = HashMap::new();
    for fact in facts {
        match totals.iter_mut().find(|(kind, _)| *kind == fact.kind) {
            Some((_, count)) => *count += 1,
            None => totals.push((&fact.kind, 1)),
        }
        let index = *group_of.entry(&fact.function).or_insert_with(|| {
            groups.push((&fact.function, Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(fact);
    }
    totals.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let totals: Vec<String> = totals
        .iter()
        .map(|(kind, count)| format!("{kind} {count}"))
        .collect();
    writeln!(f, "  {}", totals.join(" · "))?;
    for (function, facts) in groups {
        let name = if function.is_empty() {
            "whole program".to_owned()
        } else {
            source_name(function)
        };
        writeln!(f, "  {name} ({})", facts.len())?;
        for fact in facts {
            match &fact.at {
                Some(at) => writeln!(f, "    {}: {} ({at})", fact.kind, fact.detail)?,
                None => writeln!(f, "    {}: {}", fact.kind, fact.detail)?,
            }
        }
    }
    Ok(())
}
