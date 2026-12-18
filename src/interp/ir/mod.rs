//! The interpreter of the typed IR (04 §11.01.06): runs the module
//! lowering made, statement by statement, over memory of bytes laid out
//! as native code lays it out (04 §11.01.07). What a run writes, its
//! results, destroyed values, prints and output, is the stream the C
//! runtime's writers make, read back as a native run's is; the runtime's
//! functions are Rust functions over the same memory.

mod exec;
mod glue;
mod memory;
mod runtime;
mod scalar;

use std::collections::HashMap;
use std::rc::Rc;

use super::inputs::{Inputs, RunInputs};
use super::{Abort, Limit, Limits, Outcome, Run};
use crate::driver::CheckedProject;
use crate::ir::layout::Layout;
use crate::ir::{Function, IrType, Loc, Module};
use crate::resolver::SymbolKey;
use crate::source::SourceRange;
use memory::Memory;

/// A hash for the interpreter's own caches, keyed by types and addresses
/// no input chooses.
#[derive(Clone, Copy, Default)]
struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }

    fn write_u8(&mut self, n: u8) {
        self.write_u64(u64::from(n));
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

type FxMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Fx>>;

#[cfg(test)]
thread_local! {
    /// How many test programs this thread lowered.
    pub(crate) static LOWERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The program of a project's tests, lowered once: each test runs from
/// it (05 §13.08).
pub(crate) struct TestProgram {
    program: Result<crate::lower::Program, String>,
    map: Option<crate::source::SourceMap>,
    tests: Vec<(SymbolKey, String)>,
}

impl TestProgram {
    /// Lowers `tests` of `checked`, which checked without errors, and the
    /// functions they reach.
    pub(crate) fn new(checked: &CheckedProject, tests: &[SymbolKey]) -> Self {
        #[cfg(test)]
        LOWERED.with(|count| count.set(count.get() + 1));
        let program = crate::lower::lower_tests(checked, tests).map_err(|error| error.to_string());
        let symbols = program
            .as_ref()
            .map(|program| program.tests.clone())
            .unwrap_or_default();
        TestProgram {
            map: checked.project.source_map().ok(),
            tests: tests.iter().cloned().zip(symbols).collect(),
            program,
        }
    }

    /// Runs the test `key` within `limits`.
    pub(crate) fn run(&self, checked: &CheckedProject, key: &SymbolKey, limits: Limits) -> Run {
        let program = match &self.program {
            Ok(program) => program,
            Err(why) => return ended(Outcome::Unsupported(format!("lowering refused it: {why}"))),
        };
        let Some((_, symbol)) = self.tests.iter().find(|(found, _)| found == key) else {
            return ended(Outcome::Fault(format!("no test `{}` to run", key.name)));
        };
        run_lowered(
            checked,
            self.map.as_ref(),
            program,
            symbol,
            limits,
            &RunInputs::default(),
        )
    }
}

/// Runs the function `entry` of the project's code modules with no
/// arguments, within `limits`, given `inputs`. The project must have
/// checked without errors.
#[cfg(test)]
pub(crate) fn run_main(
    checked: &CheckedProject,
    entry: &str,
    limits: Limits,
    inputs: &RunInputs,
) -> Run {
    let program = match crate::lower::lower_from(checked, Some(entry)) {
        Ok(program) => program,
        Err(error) => {
            return ended(Outcome::Unsupported(format!(
                "lowering refused it: {error}"
            )))
        }
    };
    let Some(symbol) = program.entry.clone() else {
        return ended(Outcome::Fault(format!("no function `{entry}` to run")));
    };
    let map = checked.project.source_map().ok();
    run_lowered(checked, map.as_ref(), &program, &symbol, limits, inputs)
}

fn run_lowered(
    checked: &CheckedProject,
    map: Option<&crate::source::SourceMap>,
    program: &crate::lower::Program,
    symbol: &str,
    limits: Limits,
    inputs: &RunInputs,
) -> Run {
    let locate = move |path: &str, start: u32, end: u32| -> String {
        let range = SourceRange {
            path: path.to_owned(),
            start_byte: start,
            end_byte: end,
        };
        match map.and_then(|map| map.line_column(&range)) {
            Some(place) => format!("{path}:{}:{}", place.line, place.column),
            None => path.to_owned(),
        }
    };
    let mut machine = Machine::new(
        &program.module,
        limits,
        Inputs::new(inputs.clone()),
        checked.program_name(),
    );
    let ended = machine.start(symbol);
    machine.finish(ended, &locate)
}

/// A run that ended before it started.
fn ended(outcome: Outcome) -> Run {
    Run {
        outcome,
        report: None,
        destroyed: Vec::new(),
        printed: Vec::new(),
        output: String::new(),
        errors: Vec::new(),
        short_of_memory: None,
        steps_left: None,
        changed_files: Vec::new(),
    }
}

/// Why a run stopped before its entry returned.
pub(super) enum Stop<'m> {
    /// The report hook ran (03 §09.05): an abort kind of `crate::runtime`,
    /// where, and what it says.
    Abort {
        kind: u32,
        site: Site<'m>,
        message: Vec<u8>,
        index: u64,
        length: u64,
    },
    /// `Process.exit(code)`.
    Exit(i32),
    Unsupported(String),
    Fault(String),
    /// The memory the interpreter holds ran out: out of memory at the
    /// allocation site of the time.
    Full,
    Limit(Limit),
}

impl From<memory::Fault> for Stop<'_> {
    fn from(fault: memory::Fault) -> Self {
        match fault {
            memory::Fault::Bad(why) => Stop::Fault(why),
            memory::Fault::Full => Stop::Full,
        }
    }
}

pub(super) type Step<'m, T> = Result<T, Stop<'m>>;

/// A place an abort names: the runtime's `struck_alloc_site` and
/// `struck_call_site` (04 §11.02).
#[derive(Clone, Copy, Debug)]
pub(super) enum Site<'m> {
    /// `?`: the value a thread starts with.
    Unknown,
    /// Null: a destructor names its own place.
    Null,
    /// A source location, or without one the function's symbol.
    At(Option<Loc>, &'m str),
}

/// A function's frame: where its locals start, and in a prelude function
/// the place of the call in the program that ran it.
pub(super) struct Frame<'m> {
    function: &'m Function,
    info: Rc<FnInfo>,
    base: u64,
    site: Option<Site<'m>>,
    inlined_at: Option<Loc>,
}

/// Each local's offset in a frame, the frame's size, and whether the
/// function is written in the prelude.
pub(super) struct FnInfo {
    offsets: Vec<u64>,
    size: u64,
    library: bool,
}

/// The high bits of a function's address: a function of the module, an
/// extern, and the drop slot of a vtable whose type drops nothing.
const FUNCTION: u64 = 0xF000_0000_0000_0000;
const EXTERN: u64 = 0xE000_0000_0000_0000;
const NO_DROP: u64 = 0xD000_0000_0000_0000;

pub(super) struct Machine<'m> {
    module: &'m Module,
    memory: Memory,
    /// What the writers wrote, as the C runtime writes it.
    out: Vec<u8>,
    printed: usize,
    destroyed: usize,
    functions: HashMap<&'m str, usize>,
    externs: HashMap<&'m str, usize>,
    infos: Vec<Option<Rc<FnInfo>>>,
    layouts: FxMap<IrType, Rc<Layout>>,
    drops: FxMap<IrType, bool>,
    /// Each place of a local's fields, by its address in the module: its
    /// offset in the frame, its type and its size.
    places: FxMap<usize, (u64, IrType, u64)>,
    globals: HashMap<&'m str, (u64, &'m IrType)>,
    texts: HashMap<&'m str, u64>,
    vtables: Vec<u64>,
    panic_value: bool,
    program_name: String,
    // A thread's own state, which a thread started puts aside.
    alloc_site: Site<'m>,
    call_site: Site<'m>,
    uncounted: bool,
    reserved: Option<(u64, u64)>,
    // The run's limits.
    live: u64,
    budget: Option<u64>,
    short_of_memory: Option<(usize, usize)>,
    steps_left: Option<u64>,
    depth: u32,
    depth_limit: Option<u32>,
    reverse_parallel: bool,
    inputs: Inputs,
}

impl<'m> Machine<'m> {
    fn new(module: &'m Module, limits: Limits, inputs: Inputs, program_name: String) -> Self {
        let panic_value = module
            .functions
            .iter()
            .any(|function| function.symbol == crate::runtime::PANIC_VALUE)
            || module
                .externs
                .iter()
                .any(|item| item.symbol == crate::runtime::PANIC_VALUE);
        Machine {
            module,
            memory: Memory::default(),
            out: Vec::new(),
            printed: 0,
            destroyed: 0,
            functions: module
                .functions
                .iter()
                .enumerate()
                .map(|(index, function)| (function.symbol.as_str(), index))
                .collect(),
            externs: module
                .externs
                .iter()
                .enumerate()
                .map(|(index, item)| (item.symbol.as_str(), index))
                .collect(),
            infos: vec![None; module.functions.len()],
            layouts: FxMap::default(),
            drops: FxMap::default(),
            places: FxMap::default(),
            globals: HashMap::new(),
            texts: HashMap::new(),
            vtables: Vec::new(),
            panic_value,
            program_name,
            alloc_site: Site::Unknown,
            call_site: Site::Unknown,
            uncounted: false,
            reserved: None,
            live: 0,
            budget: limits.budget.map(|budget| budget as u64),
            short_of_memory: None,
            steps_left: limits.steps,
            depth: 0,
            depth_limit: limits.depth,
            reverse_parallel: limits.reverse_parallel,
            inputs,
        }
    }

    /// `struck_entry`: lays out the globals and vtables, runs the entry
    /// and writes its result.
    fn start(&mut self, entry: &str) -> Step<'m, ()> {
        self.lay_out_statics()?;
        let index = *self
            .functions
            .get(entry)
            .ok_or_else(|| Stop::Fault(format!("no entry function `{entry}`")))?;
        let function = &self.module.functions[index];
        if function.params != 0 {
            return Err(Stop::Fault(format!(
                "the entry function `{entry}` takes parameters"
            )));
        }
        let result = self.call_function(index, Vec::new())?;
        if function.result == IrType::Never {
            return Err(Stop::Fault(format!(
                "`{entry}` returned, but never returns"
            )));
        }
        let layout = self.layout(&function.result)?;
        let slot = self.memory.allocate(layout.size);
        self.memory.write(slot, &result)?;
        self.begin(crate::runtime::ENTRY_RESULT);
        self.show(&function.result, slot)?;
        self.end();
        Ok(())
    }

    /// The globals' memory and values, and each vtable: its methods'
    /// addresses, its drop slot, then its type's size and alignment.
    fn lay_out_statics(&mut self) -> Step<'m, ()> {
        for global in &self.module.globals {
            if global.linkage == crate::ir::Linkage::Import {
                continue;
            }
            let bytes = match &global.init {
                Some(constant) => self.constant(constant)?,
                None => vec![0; self.layout(&global.ty)?.size as usize],
            };
            let address = self.memory.allocate(bytes.len() as u64);
            self.memory.write(address, &bytes)?;
            self.globals
                .insert(global.symbol.as_str(), (address, &global.ty));
        }
        for vtable in &self.module.vtables {
            let mut bytes = Vec::new();
            for method in &vtable.methods {
                bytes.extend(self.function_address(method)?.to_le_bytes());
            }
            let drop = match &vtable.drop {
                Some(symbol) => self.function_address(symbol)?,
                None => NO_DROP,
            };
            let layout = self.layout(&vtable.ty)?;
            bytes.extend(drop.to_le_bytes());
            bytes.extend(layout.size.to_le_bytes());
            bytes.extend(layout.align.to_le_bytes());
            let address = self.memory.allocate(bytes.len() as u64);
            self.memory.write(address, &bytes)?;
            self.vtables.push(address);
        }
        Ok(())
    }

    fn function_address(&self, symbol: &str) -> Step<'m, u64> {
        if let Some(index) = self.functions.get(symbol) {
            return Ok(FUNCTION | *index as u64);
        }
        if let Some(index) = self.externs.get(symbol) {
            return Ok(EXTERN | *index as u64);
        }
        Err(Stop::Fault(format!("no function `{symbol}`")))
    }

    /// The run as the tests read it: the entries the writers wrote, then
    /// how it ended.
    fn finish(self, ended: Step<'m, ()>, locate: &dyn Fn(&str, u32, u32) -> String) -> Run {
        let ended = match ended {
            Err(Stop::Full) => Err(self.out_of_memory(self.alloc_site)),
            ended => ended,
        };
        let entries = crate::runtime::entries(&self.out);
        let all = |kind: u8| -> Vec<String> {
            entries
                .iter()
                .filter(|(found, _)| *found == kind)
                .map(|(_, text)| text.clone())
                .collect()
        };
        let output_bytes: Vec<u8> = all(crate::runtime::ENTRY_OUTPUT)
            .iter()
            .filter_map(|digits| digits.parse().ok())
            .collect();
        let mut report = None;
        let outcome = match ended {
            Ok(()) => {
                Outcome::Returned(all(crate::runtime::ENTRY_RESULT).pop().unwrap_or_default())
            }
            Err(Stop::Exit(code)) => Outcome::Exited(code),
            Err(Stop::Unsupported(why)) => Outcome::Unsupported(why),
            Err(Stop::Fault(why)) => Outcome::Fault(why),
            Err(Stop::Full) => Outcome::Fault("out of memory".to_owned()),
            Err(Stop::Limit(limit)) => Outcome::Limit(limit),
            Err(Stop::Abort {
                kind,
                site,
                message,
                index,
                length,
            }) => {
                let (at, range) = self.site_text(site, locate);
                let message = String::from_utf8_lossy(&message).into_owned();
                let side = |kind: u8| all(kind).into_iter().next();
                let what = match kind {
                    crate::runtime::ABORT_OVERFLOW => "overflow",
                    crate::runtime::ABORT_DIVIDE_BY_ZERO => "division by zero",
                    crate::runtime::ABORT_BOUNDS => "index out of bounds",
                    crate::runtime::ABORT_UNREACHABLE => "unreachable",
                    crate::runtime::ABORT_OUT_OF_MEMORY => "out of memory",
                    crate::runtime::ABORT_ASSERT => "assert failed",
                    _ => "panic",
                };
                let detail = match kind {
                    crate::runtime::ABORT_PANIC => format!(": {message}"),
                    crate::runtime::ABORT_BOUNDARY => {
                        format!(": byte {index} is not on a character boundary")
                    }
                    crate::runtime::ABORT_BOUNDS => format!(": index {index}, length {length}"),
                    crate::runtime::ABORT_ASSERT => side(crate::runtime::ENTRY_ASSERT_LEFT)
                        .zip(side(crate::runtime::ENTRY_ASSERT_RIGHT))
                        .map(|(left, right)| format!(": left {left}, right {right}"))
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                report = Some(format!("{what} at {at}{detail}"));
                Outcome::Aborted(match kind {
                    crate::runtime::ABORT_OVERFLOW => Abort::Overflow { range },
                    crate::runtime::ABORT_DIVIDE_BY_ZERO => Abort::DivisionByZero { range },
                    crate::runtime::ABORT_BOUNDS => Abort::OutOfBounds {
                        index: index as usize,
                        length: length as usize,
                        range,
                    },
                    crate::runtime::ABORT_UNREACHABLE => Abort::Unreachable { range },
                    crate::runtime::ABORT_OUT_OF_MEMORY => Abort::OutOfMemory { range },
                    crate::runtime::ABORT_ASSERT => Abort::Assert {
                        left: side(crate::runtime::ENTRY_ASSERT_LEFT),
                        right: side(crate::runtime::ENTRY_ASSERT_RIGHT),
                        range,
                    },
                    crate::runtime::ABORT_BOUNDARY => Abort::Panic {
                        message: format!("byte {index} is not on a character boundary"),
                        range,
                    },
                    _ => Abort::Panic { message, range },
                })
            }
        };
        Run {
            outcome,
            report,
            destroyed: all(crate::runtime::ENTRY_DROP),
            printed: all(crate::runtime::ENTRY_PRINT),
            output: String::from_utf8_lossy(&output_bytes).into_owned(),
            errors: all(crate::runtime::ENTRY_ERROR),
            short_of_memory: self.short_of_memory,
            steps_left: self.steps_left,
            changed_files: self.inputs.changed_files(),
        }
    }

    /// The text an abort report names a site by, and its source range.
    fn site_text(
        &self,
        site: Site<'m>,
        locate: &dyn Fn(&str, u32, u32) -> String,
    ) -> (String, SourceRange) {
        let range = |path: &str, start: u32, end: u32| SourceRange {
            path: path.to_owned(),
            start_byte: start,
            end_byte: end,
        };
        match site {
            Site::Unknown | Site::Null => ("?".to_owned(), range("?", 0, 0)),
            Site::At(Some(loc), _) => {
                let path = self
                    .module
                    .files
                    .get(loc.file as usize)
                    .cloned()
                    .unwrap_or_default();
                (
                    locate(&path, loc.start, loc.end),
                    range(&path, loc.start, loc.end),
                )
            }
            Site::At(None, symbol) => (symbol.to_owned(), range(symbol, 0, 0)),
        }
    }

    /// Counts one step of the run's budget of steps.
    fn step(&mut self) -> Step<'m, ()> {
        match &mut self.steps_left {
            Some(0) => Err(Stop::Limit(Limit::Steps)),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    pub(super) fn layout(&mut self, ty: &IrType) -> Step<'m, Rc<Layout>> {
        if let Some(layout) = self.layouts.get(ty) {
            return Ok(layout.clone());
        }
        let layout = Rc::new(crate::ir::layout::layout(self.module, ty).map_err(Stop::Fault)?);
        self.layouts.insert(ty.clone(), layout.clone());
        Ok(layout)
    }

    pub(super) fn needs_drop(&mut self, ty: &IrType) -> bool {
        if let Some(found) = self.drops.get(ty) {
            return *found;
        }
        let found = self.module.needs_drop(ty);
        self.drops.insert(ty.clone(), found);
        found
    }

    /// Writes the start of an entry of `kind`.
    pub(super) fn begin(&mut self, kind: u8) {
        if kind == crate::runtime::ENTRY_DROP {
            self.destroyed += 1;
        }
        self.out.push(2);
        self.out.push(kind);
    }

    pub(super) fn end(&mut self) {
        self.out.push(3);
    }
}
