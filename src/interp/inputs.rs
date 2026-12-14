//! A run's inputs (04 §11.01.06 "Run inputs"): the console lines, files,
//! arguments, environment variables, clock and entropy seed the `io`
//! operations read in the reference interpreter, so an interpreted and a
//! native run of a program that reads give the same result.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

/// What a run is given, in the form of a fixture's `inputs.json`. Each
/// field left out has its default, which makes every read fail or repeat.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct RunInputs {
    /// Console input, one line each, without the line ending.
    pub lines: Vec<String>,
    /// Files by path, relative to the folder the program runs in.
    pub files: BTreeMap<String, String>,
    /// The program's arguments, its own name left out.
    pub arguments: Vec<String>,
    /// The program's environment variables: the only ones it sees.
    pub environment: BTreeMap<String, String>,
    pub clock: Clock,
    /// The seed every entropy read starts from.
    pub entropy: u64,
}

/// A clock that starts at `start` nanoseconds and moves `step` at each
/// read.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Clock {
    pub start: u64,
    pub step: u64,
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            start: 0,
            step: 1_000,
        }
    }
}

/// Why a read failed: the `IoError` variant it gives (02 §08.02).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InputError {
    NotFound,
    EndOfInput,
}

/// A run's inputs as the run reads and writes them.
#[derive(Debug, Default)]
pub(crate) struct Inputs {
    given: RunInputs,
    next_line: usize,
    clock_reads: u64,
    entropy_reads: u64,
    changed: BTreeSet<String>,
}

// The `io` operations that read these are each their own roadmap row;
// until one does, only the tests call them.
#[cfg_attr(not(test), allow(dead_code))]
impl Inputs {
    pub(crate) fn new(given: RunInputs) -> Self {
        Inputs {
            given,
            ..Inputs::default()
        }
    }

    /// The next console line; `EndOfInput` past the last.
    pub(crate) fn read_line(&mut self) -> Result<String, InputError> {
        let line = self.given.lines.get(self.next_line).cloned();
        self.next_line += usize::from(line.is_some());
        line.ok_or(InputError::EndOfInput)
    }

    /// The file at `path`; `NotFound` when there is none.
    pub(crate) fn read_file(&self, path: &str) -> Result<String, InputError> {
        self.given
            .files
            .get(path)
            .cloned()
            .ok_or(InputError::NotFound)
    }

    /// Writes the file at `path`, which a later read sees.
    pub(crate) fn write_file(&mut self, path: &str, text: &str) {
        self.given.files.insert(path.to_owned(), text.to_owned());
        self.changed.insert(path.to_owned());
    }

    /// Each file written during the run, with its text, by path.
    pub(crate) fn changed_files(&self) -> Vec<(String, String)> {
        self.changed
            .iter()
            .filter_map(|path| {
                let text = self.given.files.get(path)?;
                Some((path.clone(), text.clone()))
            })
            .collect()
    }

    pub(crate) fn arguments(&self) -> &[String] {
        &self.given.arguments
    }

    pub(crate) fn variable(&self, name: &str) -> Option<&str> {
        self.given.environment.get(name).map(String::as_str)
    }

    /// The clock's time in nanoseconds; each read moves it one step.
    pub(crate) fn clock(&mut self) -> u64 {
        let Clock { start, step } = self.given.clock;
        let now = start.saturating_add(step.saturating_mul(self.clock_reads));
        self.clock_reads += 1;
        now
    }

    pub(crate) fn entropy(&self) -> u64 {
        self.given.entropy
    }

    /// The next entropy read: the next SplitMix64 output from the seed,
    /// as a harness build of the C runtime gives it.
    pub(crate) fn read_entropy(&mut self) -> u64 {
        self.entropy_reads += 1;
        let mut z = self
            .given
            .entropy
            .wrapping_add(self.entropy_reads.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}
