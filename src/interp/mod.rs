//! The reference interpreter: runs a checked project's
//! syntax tree directly, with the checker's types, to say what a program
//! does. It is test infrastructure, not a product: tests compare its result,
//! its abort report and its destruction order with what they expect, and
//! the native backend's tests compare native code with it.
//!
//! Every local lives in a [`Slot`]. Moving a value out of a place leaves
//! [`Value::Moved`] there, so a scope's end destroys only what it still
//! owns, and a read of a moved value is a fault, not a guess.

mod eval;
pub(crate) mod inputs;
#[cfg(test)]
mod table_property_tests;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;

use crate::ast::{Block, Function, Parameter};
use crate::driver::{CheckedProject, Method, ProgramIndex};
use crate::resolver::{ModuleId, NodeKey, ReferenceTarget, SymbolKey, SymbolKind};
use crate::source::SourceRange;
use crate::typecheck::Type;

/// What running a function did.
#[derive(Debug)]
pub(crate) struct Run {
    pub outcome: Outcome,
    /// What the report hook recorded when the program aborted (03 §09.05):
    /// `overflow at src/main.sr:3:12`, `panic at src/main.sr:5:9: stop`.
    pub report: Option<String>,
    /// Each value with a destructor, rendered when it was destroyed, in
    /// order. An abort destroys nothing more. Only the conformance runs
    /// read it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub destroyed: Vec<String>,
    /// Each `print` message, in call order. An abort
    /// keeps what was printed before it.
    pub printed: Vec<String>,
    /// The bytes written to standard output, as text (02 §07.06.09). Only
    /// the conformance and native runs read it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub output: String,
    /// Each line written to standard error, in order (02 §07.06.09).
    #[cfg_attr(not(test), allow(dead_code))]
    pub errors: Vec<String>,
    /// How much was printed and destroyed when an allocation first found
    /// the budget full, a `try` form's included: from there an optimized
    /// build, which may allocate less (02 §06.03), may go another way. Only
    /// the conformance runs read it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub short_of_memory: Option<(usize, usize)>,
    /// The steps the run had left of `Limits.steps` when it ended.
    pub steps_left: Option<u64>,
    /// Each file the run wrote, with its text, by path (04 §11.01.06 "Run
    /// inputs").
    #[cfg_attr(not(test), allow(dead_code))]
    pub changed_files: Vec<(String, String)>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// The function returned this value, rendered (`Point { x: 1, y: 2 }`).
    Returned(String),
    /// The program aborted. There is no unwinding: nothing more runs.
    Aborted(Abort),
    /// The program called `Process.exit` with this code (02 §07.06.10).
    Exited(i32),
    /// The program uses something the interpreter can't run yet.
    Unsupported(String),
    /// The interpreter found a state the checker should have ruled out,
    /// such as a read of a moved value.
    Fault(String),
    /// The run went past one of its limits (04 §11.01).
    Limit(Limit),
}

/// Which limit a run went past.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Limit {
    /// More steps than `Limits.steps`.
    Steps,
    /// Calls nested deeper than `Limits.depth`.
    Depth,
}

/// Why a program aborted (03 §09.05).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Abort {
    Overflow {
        range: SourceRange,
    },
    DivisionByZero {
        range: SourceRange,
    },
    Panic {
        message: String,
        range: SourceRange,
    },
    /// An allocation past the budget.
    OutOfMemory {
        range: SourceRange,
    },
    /// A false `assert` (05 §13.08): the two sides of its comparison,
    /// rendered, or `None` for a plain condition.
    Assert {
        left: Option<String>,
        right: Option<String>,
        range: SourceRange,
    },
    /// An index or sub-slice past a `Vec`, `Array` or `Slice`'s length
    /// (02 §07.04).
    OutOfBounds {
        index: usize,
        length: usize,
        range: SourceRange,
    },
    /// `Process.exit(code)` (02 §07.06.10): the run ends as an abort does,
    /// destroying nothing, but reports nothing and gives the code.
    Exit {
        code: i32,
        range: SourceRange,
    },
}

/// The operations the standard modules declare on a collection that the
/// interpreter doesn't run: a run that calls one ends
/// `Unsupported`. A test checks that every other one runs.
#[cfg(test)]
pub(crate) const UNSUPPORTED_OPERATIONS: [(&str, &str); 0] = [];

/// What a run may use. Only tests and a fixture's `run` set a budget.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Limits {
    /// The most allocations live at once; one more is out of memory.
    pub budget: Option<usize>,
    /// Runs each `parallel for`'s iterations last to first: a rule that
    /// let a dependence between iterations through shows as a different
    /// result (03 §10.02).
    pub reverse_parallel: bool,
    /// The most steps the run may take: one for each statement, block
    /// and call (04 §11.01).
    pub steps: Option<u64>,
    /// The most calls nested at once.
    pub depth: Option<u32>,
}

/// Runs the function `entry` of the project's code modules with no
/// arguments, within `limits`. The project must have checked without
/// errors.
#[cfg(test)]
pub(crate) fn run_with(checked: &CheckedProject, entry: &str, limits: Limits) -> Run {
    run_with_inputs(checked, entry, limits, &inputs::RunInputs::default())
}

/// [`run_with`], the run given `inputs` (04 §11.01.06 "Run inputs").
#[cfg(test)]
pub(crate) fn run_with_inputs(
    checked: &CheckedProject,
    entry: &str,
    limits: Limits,
    inputs: &inputs::RunInputs,
) -> Run {
    let mut interpreter = Interpreter::new(checked);
    let found = interpreter.entry(entry);
    interpreter.inputs = inputs::Inputs::new(inputs.clone());
    run_found(checked, &mut interpreter, found, entry, limits)
}

/// Runs functions of one checked project with no arguments, one after
/// another: the tests of a check (05 §13.08). The program is indexed once,
/// and the values of globals are kept from one run to the next.
pub(crate) struct Runner<'a> {
    checked: &'a CheckedProject,
    interpreter: Interpreter<'a>,
}

impl<'a> Runner<'a> {
    pub(crate) fn new(checked: &'a CheckedProject) -> Self {
        Runner {
            checked,
            interpreter: Interpreter::new(checked),
        }
    }

    /// Runs the function `symbol` within `limits`.
    pub(crate) fn run(&mut self, symbol: &SymbolKey, limits: Limits) -> Run {
        let found = self.interpreter.index.functions.get(symbol).copied();
        run_found(
            self.checked,
            &mut self.interpreter,
            found,
            &symbol.name,
            limits,
        )
    }
}

fn run_found<'a>(
    checked: &'a CheckedProject,
    interpreter: &mut Interpreter<'a>,
    found: Option<(ModuleId, &'a Function)>,
    name: &str,
    limits: Limits,
) -> Run {
    interpreter.frames.clear();
    interpreter.thread_results.clear();
    interpreter.bindings = None;
    interpreter.caller = None;
    interpreter.live = 0;
    interpreter.short_of_memory = None;
    interpreter.budget = limits.budget;
    interpreter.reverse_parallel = limits.reverse_parallel;
    interpreter.steps_left = limits.steps;
    interpreter.depth = limits.depth;
    let outcome = match found {
        Some((module, function)) => match interpreter.call_function(module, function, Vec::new()) {
            Ok(value) => Outcome::Returned(value.to_string()),
            Err(Flow::Return(value)) => Outcome::Returned(value.to_string()),
            Err(Flow::Abort(Abort::Exit { code, .. })) => Outcome::Exited(code),
            Err(Flow::Abort(abort)) => Outcome::Aborted(abort),
            Err(Flow::Unsupported(what)) => Outcome::Unsupported(what),
            Err(Flow::Fault(what)) => Outcome::Fault(what),
            Err(Flow::Limit(limit)) => Outcome::Limit(limit),
        },
        None => Outcome::Fault(format!("no function `{name}` to run")),
    };
    let report = match &outcome {
        Outcome::Aborted(abort) => Some(report(checked, abort)),
        _ => None,
    };
    Run {
        outcome,
        report,
        destroyed: std::mem::take(&mut interpreter.destroyed),
        printed: std::mem::take(&mut interpreter.printed),
        output: String::from_utf8_lossy(&std::mem::take(&mut interpreter.output)).into_owned(),
        errors: std::mem::take(&mut interpreter.errors),
        short_of_memory: interpreter.short_of_memory,
        steps_left: interpreter.steps_left,
        changed_files: std::mem::take(&mut interpreter.inputs).changed_files(),
    }
}

/// The report hook: says what aborted and where, before the process would
/// stop. It runs no destructors.
fn report(checked: &CheckedProject, abort: &Abort) -> String {
    let (what, range, message) = abort.parts();
    let at = checked
        .project
        .source_map()
        .ok()
        .and_then(|map| map.line_column(range))
        .map_or_else(
            || range.path.clone(),
            |place| format!("{}:{}:{}", range.path, place.line, place.column),
        );
    match message {
        Some(message) => format!("{what} at {at}: {message}"),
        None => format!("{what} at {at}"),
    }
}

impl Abort {
    /// What aborted, without its place: `panic: stop`, `overflow`.
    pub(crate) fn describe(&self) -> String {
        match self.parts() {
            (what, _, Some(message)) => format!("{what}: {message}"),
            (what, _, None) => what.to_owned(),
        }
    }

    /// Where it aborted.
    pub(crate) fn range(&self) -> &SourceRange {
        self.parts().1
    }

    /// Moves the report to `at`.
    pub(crate) fn set_range(&mut self, at: SourceRange) {
        match self {
            Abort::Overflow { range }
            | Abort::DivisionByZero { range }
            | Abort::Panic { range, .. }
            | Abort::OutOfMemory { range }
            | Abort::Assert { range, .. }
            | Abort::OutOfBounds { range, .. }
            | Abort::Exit { range, .. } => *range = at,
        }
    }

    fn parts(&self) -> (&'static str, &SourceRange, Option<String>) {
        match self {
            Abort::Overflow { range } => ("overflow", range, None),
            Abort::DivisionByZero { range } => ("division by zero", range, None),
            Abort::Panic { message, range } => ("panic", range, Some(message.clone())),
            Abort::OutOfMemory { range } => ("out of memory", range, None),
            Abort::Assert { left, right, range } => (
                "assert failed",
                range,
                left.as_ref()
                    .zip(right.as_ref())
                    .map(|(left, right)| format!("left {left}, right {right}")),
            ),
            Abort::OutOfBounds {
                index,
                length,
                range,
            } => (
                "index out of bounds",
                range,
                Some(format!("index {index}, length {length}")),
            ),
            Abort::Exit { code, range } => ("exit", range, Some(code.to_string())),
        }
    }
}

/// A local's storage. Borrowing captures share it with the closure.
pub(crate) type Slot<'a> = Rc<RefCell<Value<'a>>>;

fn slot(value: Value<'_>) -> Slot<'_> {
    Rc::new(RefCell::new(value))
}

/// A place: a slot and the steps under it (`p.inner.x`, `v[2]`, `v[1..3]`).
#[derive(Clone, Debug)]
pub(crate) struct Place<'a> {
    pub slot: Slot<'a>,
    pub path: Vec<Step<'a>>,
}

/// One step from a value to a part of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Step<'a> {
    /// A field of a record, a variant or a tuple: its position in the
    /// value, found once when the place is made.
    Field(usize),
    /// A column of a table, by its field's name: a table's rows hold the
    /// values, so the name is looked up in each row (02 §07.02).
    Column(&'a str),
    /// An element of a `Vec` or an `Array`.
    Index(usize),
    /// The elements `start..end`: a sub-slice, always the last step.
    Slice(usize, usize),
}

impl<'a> Place<'a> {
    /// The field `name` of the record, variant or tuple at this place.
    fn field(&self, name: &str) -> Eval<'a, Place<'a>> {
        let index = eval::with_place(self, |value| {
            let fields = value.fields()?;
            fields.iter().position(|(field, _)| field == name)
        })?;
        match index {
            Some(index) => Ok(self.step(Step::Field(index))),
            None => Err(Flow::Fault(format!("no field `{name}` in a place"))),
        }
    }

    fn step(&self, step: Step<'a>) -> Place<'a> {
        let mut path = self.path.clone();
        path.push(step);
        Place {
            slot: self.slot.clone(),
            path,
        }
    }
}

/// The memory a `Vec` or `String` holds: whether it has a buffer, which is
/// one allocation, and the arena it is in, if any.
#[derive(Clone, Debug, Default)]
pub(crate) struct Buffer {
    pub allocated: bool,
    pub arena: Option<Rc<Cell<usize>>>,
}

/// A table's row identities (02 §07.02): each slot's generation and the row
/// it names, and each row's slot. A table of a row type without `@handles`
/// never issues a handle, so its slots stay empty.
#[derive(Clone, Debug, Default)]
pub(crate) struct Handles {
    /// Each slot's generation, and its row while the slot is in use.
    pub slots: Vec<(u32, Option<usize>)>,
    /// The slots free for reuse; a retired slot is not among them.
    pub free: Vec<usize>,
    /// The slot of each row, in row order: `None` for a row without one.
    pub rows: Vec<Option<usize>>,
}

impl Handles {
    /// Gives the row `row`, appended last, a slot: a free one, or a new
    /// one. Returns the slot and its generation.
    pub fn insert(&mut self, row: usize) -> (usize, u32) {
        let slot = self.free.pop().unwrap_or_else(|| {
            // Generations start at 1: 0 is `Option<Handle>`'s `None`.
            self.slots.push((1, None));
            self.slots.len() - 1
        });
        self.slots[slot].1 = Some(row);
        self.rows.push(Some(slot));
        (slot, self.slots[slot].0)
    }

    /// Records a row appended without a handle.
    pub fn push(&mut self) {
        self.rows.push(None);
    }

    /// The row the handle names, or `None` once it is stale.
    pub fn find(&self, slot: usize, generation: u32) -> Option<usize> {
        match self.slots.get(slot) {
            Some((current, row)) if *current == generation => *row,
            _ => None,
        }
    }

    /// Ends the handle's row, which the table removes with `swapRemove`:
    /// the last row takes its index. Returns the removed row's index, or
    /// `None` for a stale handle.
    #[cfg(test)]
    pub fn remove(&mut self, slot: usize, generation: u32) -> Option<usize> {
        let row = self.find(slot, generation)?;
        self.swap_remove_at(row);
        Some(row)
    }

    /// A row inserted at `at` without a handle: later rows move up.
    pub fn insert_at(&mut self, at: usize) {
        self.rows.insert(at, None);
        self.repoint(at);
    }

    /// Row `at` removed, later rows moving down: its handle goes stale.
    pub fn remove_at(&mut self, at: usize) {
        if let Some(slot) = self.rows.remove(at) {
            self.end(slot);
        }
        self.repoint(at);
    }

    /// Row `at` removed, the last row taking its index: its handle goes
    /// stale, the moved row's stays valid.
    pub fn swap_remove_at(&mut self, at: usize) {
        if let Some(slot) = self.rows.swap_remove(at) {
            self.end(slot);
        }
        // Only the moved row's index changed: O(1), as 02 §07.04 says.
        if let Some(Some(slot)) = self.rows.get(at) {
            self.slots[*slot].1 = Some(at);
        }
    }

    /// The rows reordered: row `i` is the old row `order[i]`.
    pub fn permute(&mut self, order: &[usize]) {
        self.rows = order.iter().map(|&old| self.rows[old]).collect();
        self.repoint(0);
    }

    /// Every row removed: every handle goes stale.
    pub fn clear(&mut self) {
        for slot in std::mem::take(&mut self.rows).into_iter().flatten() {
            self.end(slot);
        }
    }

    /// Ends a slot's row. The generation moves on; a slot whose
    /// generation would overflow is retired, never reused.
    fn end(&mut self, slot: usize) {
        let entry = &mut self.slots[slot];
        entry.1 = None;
        if let Some(next) = entry.0.checked_add(1) {
            entry.0 = next;
            self.free.push(slot);
        }
    }

    /// Points each slot of the rows from `from` on at its row's index.
    fn repoint(&mut self, from: usize) {
        for (row, slot) in self.rows.iter().enumerate().skip(from) {
            if let Some(slot) = slot {
                self.slots[*slot].1 = Some(row);
            }
        }
    }
}

/// An integer type; a `u128` is held as its bits (04 §11.02.06).
pub(crate) type IntType = crate::integer::Width;

impl IntType {
    const I32: IntType = IntType {
        signed: true,
        bits: 32,
    };

    fn of(ty: &Type) -> Option<IntType> {
        match ty {
            Type::Integer { signed, bits } => Some(IntType {
                signed: *signed,
                bits: *bits,
            }),
            Type::Isize => Some(IntType {
                signed: true,
                bits: 64,
            }),
            Type::Usize => Some(IntType {
                signed: false,
                bits: 64,
            }),
            _ => None,
        }
    }
}

/// A closure: its lambda and the slots it captured.
#[derive(Debug)]
pub(crate) struct Closure<'a> {
    pub module: ModuleId,
    pub parameters: &'a [Parameter],
    pub body: &'a Block,
    /// Each captured local's declaring node and slot; a borrowing capture
    /// shares the enclosing slot, a copy or move has its own.
    pub captures: Vec<(NodeKey, Slot<'a>)>,
    /// The slots of `move` captures, which the closure destroys.
    pub owned: Vec<Slot<'a>>,
}

/// A `RawShared` block (02 §06.04): its two counts and its value's slot.
/// Copies of the block share it.
#[derive(Debug)]
pub(crate) struct SharedBlock<'a> {
    pub strong: Cell<usize>,
    pub weak: Cell<usize>,
    pub value: Slot<'a>,
}

#[derive(Clone, Debug)]
pub(crate) enum Value<'a> {
    Unit,
    Bool(bool),
    Int(i128, IntType),
    /// The value and its width; an `f32` is rounded after each operation.
    Float(f64, u8),
    Char(char),
    Str(Rc<str>),
    Record {
        ty: SymbolKey,
        /// In initialization order.
        fields: Vec<(String, Value<'a>)>,
    },
    Variant {
        /// The union.
        ty: SymbolKey,
        variant: String,
        fields: Vec<(String, Value<'a>)>,
    },
    Ref(Place<'a>),
    /// A raw pointer (02 §06.06): the place it was made from. It holds no
    /// loan; `==` compares places, and an address the interpreter didn't
    /// make can't be one.
    Pointer(Place<'a>),
    Function(ModuleId, &'a Function),
    Closure(Rc<Closure<'a>>),
    /// `f($, 1)`: the callee and the arguments, `None` for each `$`.
    Partial(Rc<Value<'a>>, Vec<Option<Value<'a>>>),
    /// A scalar's built-in method (`wrappingAdd`), called with the scalar
    /// first: the callee of `n.wrappingAdd($)`.
    Builtin(String),
    /// An operation the checker types at its call, named as a value: a
    /// number conversion (`i64.from`) or a box constructor (`Box.new`), by
    /// its module and the expression that names it (03 §09.01 rule 7).
    Operation(ModuleId, &'a crate::ast::Expression),
    /// An index-checked prelude operation named as a value (`Vec.remove`):
    /// its body, its type's name, and the place that named it, which its
    /// check names (04 §11.02.11 "Function values").
    Checked {
        module: ModuleId,
        function: &'a Function,
        ty: String,
        range: SourceRange,
    },
    /// A box: its heap cell, and the arena it is in, if any. Only one
    /// owner holds it; a moved box leaves `Moved` behind.
    Box {
        cell: Slot<'a>,
        arena: Option<Rc<Cell<usize>>>,
    },
    /// A `RawShared` block: copied freely, it owns nothing.
    Shared(Rc<SharedBlock<'a>>),
    /// An arena: how many of the live allocations are its own.
    Arena(Rc<Cell<usize>>),
    /// A `Vec` or an `Array`: its elements in index order. An array never
    /// allocates.
    Seq {
        items: Vec<Value<'a>>,
        buffer: Buffer,
    },
    /// A `String`'s bytes, UTF-8 whenever the program reads them as text.
    Text {
        bytes: Vec<u8>,
        buffer: Buffer,
    },
    /// `(a, b)`: its elements, named `0`, `1`, … so a place reaches one
    /// as it reaches a field.
    Tuple(Vec<(String, Value<'a>)>),
    /// A table's handle bookkeeping (02 §07.02), the `handles` field of a
    /// `Table<T>`. The table's `columns` are a `Seq` of its rows, each a
    /// record, in index order: layout is not observable here, so the rows
    /// are kept whole and a column place (`t.f[i]`) is read as the field
    /// of a row (`t[i].f`).
    Handles(Handles),
    /// A `Handle<T>`: a slot of its table and the slot's generation.
    Handle {
        slot: usize,
        generation: u32,
    },
    /// A `Sequence<T>`: shared only while a move is in
    /// flight; whoever consumes it takes its chain.
    Sequence(Rc<eval::sequence::Lazy<'a>>),
    /// What a place holds after its value moved out.
    Moved,
}

impl Value<'_> {
    fn fields_mut(&mut self) -> Option<&mut Vec<(String, Self)>> {
        match self {
            Value::Record { fields, .. } | Value::Variant { fields, .. } | Value::Tuple(fields) => {
                Some(fields)
            }
            _ => None,
        }
    }

    fn fields(&self) -> Option<&[(String, Self)]> {
        match self {
            Value::Record { fields, .. } | Value::Variant { fields, .. } | Value::Tuple(fields) => {
                Some(fields)
            }
            _ => None,
        }
    }

    /// Whether reading the value copies it whatever its static type:
    /// scalars, references and functions never own anything.
    fn is_plain(&self) -> bool {
        matches!(
            self,
            Value::Unit
                | Value::Bool(_)
                | Value::Int(..)
                | Value::Float(..)
                | Value::Char(_)
                | Value::Str(_)
                | Value::Ref(_)
                | Value::Function(..)
                | Value::Builtin(_)
                | Value::Operation(..)
                | Value::Checked { .. }
                | Value::Handle { .. }
        )
    }
}

impl fmt::Display for Value<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn fields(f: &mut fmt::Formatter<'_>, fields: &[(String, Value<'_>)]) -> fmt::Result {
            if fields.is_empty() {
                return Ok(());
            }
            write!(f, " {{ ")?;
            for (index, (name, value)) in fields.iter().enumerate() {
                if index > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{name}: {value}")?;
            }
            write!(f, " }}")
        }
        match self {
            Value::Unit => write!(f, "unit"),
            Value::Bool(value) => write!(f, "{value}"),
            Value::Int(value, ty) => f.write_str(&ty.text(*value)),
            Value::Float(value, 32) => write!(f, "{}", *value as f32),
            Value::Float(value, _) => write!(f, "{value}"),
            Value::Char(value) => write!(f, "{value:?}"),
            Value::Str(value) => write!(f, "{value:?}"),
            text if eval::collections::string_text(text).is_some() => {
                write!(
                    f,
                    "{:?}",
                    eval::collections::string_text(text).unwrap_or_default()
                )
            }
            table if eval::collections::table_rows(table).is_some() => {
                write!(f, "Table [")?;
                let rows = eval::collections::table_rows(table).unwrap_or_default();
                for (index, row) in rows.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{row}")?;
                }
                write!(f, "]")
            }
            // A `Vec` prints its elements, as an array does.
            vec if eval::collections::vec_elements(vec).is_some() => {
                write!(f, "[")?;
                let items = eval::collections::vec_elements(vec).unwrap_or_default();
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Value::Record { ty, fields: list } => {
                write!(f, "{}", ty.name)?;
                fields(f, list)
            }
            Value::Variant {
                ty,
                variant,
                fields: list,
            } => {
                write!(f, "{}.{variant}", ty.name)?;
                fields(f, list)
            }
            Value::Tuple(elements) => {
                write!(f, "(")?;
                for (index, (_, element)) in elements.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{element}")?;
                }
                write!(f, ")")
            }
            Value::Pointer(_) => write!(f, "pointer"),
            Value::Ref(place) => match eval::peek(place) {
                Ok(value) => write!(f, "&{value}"),
                Err(_) => write!(f, "&<invalid>"),
            },
            Value::Function(_, function) => write!(f, "fn {}", function.name),
            Value::Closure(_)
            | Value::Partial(..)
            | Value::Builtin(_)
            | Value::Operation(..)
            | Value::Checked { .. } => {
                write!(f, "closure")
            }
            Value::Box { cell, .. } => write!(f, "Box({})", cell.borrow()),
            Value::Arena(_) => write!(f, "Arena"),
            Value::Shared(block) => write!(f, "Shared({})", block.value.borrow()),
            Value::Seq { items, .. } => {
                write!(f, "[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{item}")?;
                }
                write!(f, "]")
            }
            Value::Text { bytes, .. } => write!(f, "{:?}", String::from_utf8_lossy(bytes)),
            Value::Handles(_) => write!(f, "<handles>"),
            Value::Handle { slot, generation } => write!(f, "Handle({slot}, {generation})"),
            Value::Sequence(_) => write!(f, "<sequence>"),
            Value::Moved => write!(f, "<moved>"),
        }
    }
}

/// How evaluation leaves the normal path.
#[derive(Debug)]
pub(crate) enum Flow<'a> {
    Return(Value<'a>),
    Abort(Abort),
    Unsupported(String),
    Fault(String),
    Limit(Limit),
}

pub(crate) type Eval<'a, T> = Result<T, Flow<'a>>;

/// One function call's locals and scopes.
struct Frame<'a> {
    module: ModuleId,
    /// The type each type parameter in scope stands for in this call
    /// (`M` in `fresh::<Square>()`), for a static call through it.
    subst: Rc<HashMap<NodeKey, Type>>,
    locals: BTreeMap<NodeKey, Slot<'a>>,
    /// The slots each open scope declared, in declaration order.
    scopes: Vec<Vec<Slot<'a>>>,
    /// Temporaries no binding took, destroyed at the end of their statement.
    temporaries: Vec<Slot<'a>>,
}

pub(crate) struct Interpreter<'a> {
    checked: &'a CheckedProject,
    index: ProgramIndex<'a>,
    global_values: BTreeMap<SymbolKey, Slot<'a>>,
    frames: Vec<Frame<'a>>,
    /// Every value whose destructor ran, rendered as `drop` saw it.
    destroyed: Vec<String>,
    /// Every `print` message, in call order.
    printed: Vec<String>,
    /// The bytes written to standard output.
    output: Vec<u8>,
    /// Each line written to standard error.
    errors: Vec<String>,
    /// The allocation budget, and how many allocations are live.
    budget: Option<usize>,
    /// The steps the run may still take, and the deepest it may call.
    steps_left: Option<u64>,
    depth: Option<u32>,
    live: usize,
    /// See [`Run::short_of_memory`].
    short_of_memory: Option<(usize, usize)>,
    /// The call in the program that a prelude body is running for: an
    /// abort inside the body names it (02 §07.04).
    caller: Option<SourceRange>,
    /// Each nested function declared so far, by its declaration: it
    /// captures nothing, so a sibling's call, in another frame, finds it
    /// here.
    nested: BTreeMap<NodeKey, Slot<'a>>,
    /// The type arguments the next call's frame binds, set just before a
    /// call to a generic function.
    bindings: Option<HashMap<NodeKey, Type>>,
    /// Each thread's result until it is joined, by the thread's id
    /// (03 §10.01).
    thread_results: Vec<Option<Value<'a>>>,
    /// See [`Limits::reverse_parallel`].
    reverse_parallel: bool,
    /// What the run's `io` operations read and write; the defaults unless
    /// the run is given inputs (04 §11.01.06 "Run inputs").
    #[cfg_attr(not(test), allow(dead_code))]
    inputs: inputs::Inputs,
    /// The bytes of each asset read so far, by its name (02 §08.02.03).
    assets: BTreeMap<String, Slot<'a>>,
}

impl<'a> Interpreter<'a> {
    fn new(checked: &'a CheckedProject) -> Self {
        Interpreter {
            checked,
            index: ProgramIndex::new(checked),
            global_values: BTreeMap::new(),
            frames: Vec::new(),
            destroyed: Vec::new(),
            printed: Vec::new(),
            output: Vec::new(),
            errors: Vec::new(),
            budget: None,
            steps_left: None,
            depth: None,
            live: 0,
            short_of_memory: None,
            caller: None,
            nested: BTreeMap::new(),
            bindings: None,
            thread_results: Vec::new(),
            reverse_parallel: false,
            inputs: inputs::Inputs::default(),
            assets: BTreeMap::new(),
        }
    }

    /// The code-module function named `name`, for [`run_with`].
    #[cfg(test)]
    fn entry(&self, name: &str) -> Option<(ModuleId, &'a Function)> {
        self.index
            .functions
            .iter()
            .find(|(key, (module, _))| {
                key.name == name
                    && self.checked.resolved.modules[module.0 as usize]
                        .module_path
                        .first()
                        != Some(&crate::project::PRELUDE_MODULE.to_owned())
            })
            .map(|(_, found)| *found)
    }
}
