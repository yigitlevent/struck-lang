//! The reference interpreter (04 §11.01.06): runs the typed IR lowering
//! makes from a checked project, to say what a program does. `struck
//! check` runs the pure tests in it and `struck test` every test; tests
//! compare its result, abort report and destruction order with what they
//! expect, and the native backend's tests compare native code with it.

pub(crate) mod inputs;
pub(crate) mod ir;
#[cfg(test)]
mod table_property_tests;
#[cfg(test)]
mod tests;

use crate::driver::CheckedProject;
use crate::resolver::SymbolKey;
use crate::source::SourceRange;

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
    /// An `unreachable` reached, or a match that matched nothing.
    Unreachable {
        range: SourceRange,
    },
}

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
    ir::run_main(checked, entry, limits, inputs)
}

/// Runs the tests of one checked project, one after another (05 §13.08),
/// from their program, lowered once.
pub(crate) struct Runner<'a> {
    checked: &'a CheckedProject,
    tests: &'a ir::TestProgram,
}

impl<'a> Runner<'a> {
    pub(crate) fn new(checked: &'a CheckedProject, tests: &'a ir::TestProgram) -> Self {
        Runner { checked, tests }
    }

    /// Runs the test `symbol` within `limits`.
    pub(crate) fn run(&mut self, symbol: &SymbolKey, limits: Limits) -> Run {
        self.tests.run(self.checked, symbol, limits)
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
            Abort::Unreachable { range } => ("unreachable", range, None),
        }
    }
}
