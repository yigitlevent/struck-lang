//! A run's inputs (04 §11.01.06 "Run inputs"): the console lines, files,
//! arguments, environment variables, clock, entropy seed and hosts the `io`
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
    /// The resolver: each name's addresses, as text, in the order a
    /// lookup gives them (02 §07.06.19).
    pub hosts: BTreeMap<String, Vec<String>>,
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
}

/// A run's inputs as the run reads and writes them.
#[derive(Debug, Default)]
pub(crate) struct Inputs {
    given: RunInputs,
    /// Standard input: each line and its `\n`, and how much was read.
    stdin: Vec<u8>,
    stdin_at: usize,
    clock_reads: u64,
    entropy_reads: u64,
    changed: BTreeSet<String>,
    /// The addresses of the last lookup, read a byte at a time.
    found: Vec<Vec<u8>>,
}

// The `io` operations that read these are each their own roadmap row;
// until one does, only the tests call them.
#[cfg_attr(not(test), allow(dead_code))]
impl Inputs {
    pub(crate) fn new(given: RunInputs) -> Self {
        let stdin = given
            .lines
            .iter()
            .flat_map(|line| line.bytes().chain(*b"\n"))
            .collect();
        Inputs {
            given,
            stdin,
            ..Inputs::default()
        }
    }

    /// The next byte of standard input; `None` past the last.
    pub(crate) fn read_byte(&mut self) -> Option<u8> {
        let byte = self.stdin.get(self.stdin_at).copied();
        self.stdin_at += usize::from(byte.is_some());
        byte
    }

    /// How many bytes of standard input are left: all of it is there at
    /// once.
    pub(crate) fn buffered(&self) -> usize {
        self.stdin.len() - self.stdin_at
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

    /// The addresses `host` names, each as its bytes (4 for v4, 16 for
    /// v6); `NotFound` when the `hosts` input doesn't name it. A text that
    /// isn't an address is left out, as the C runtime's harness build
    /// leaves it out.
    pub(crate) fn lookup(&self, host: &str) -> Result<Vec<Vec<u8>>, InputError> {
        let texts = self.given.hosts.get(host).ok_or(InputError::NotFound)?;
        Ok(texts
            .iter()
            .filter_map(|text| match text.parse::<std::net::IpAddr>().ok()? {
                std::net::IpAddr::V4(address) => Some(address.octets().to_vec()),
                std::net::IpAddr::V6(address) => Some(address.octets().to_vec()),
            })
            .collect())
    }

    /// Looks `host` up and keeps its addresses for `found`.
    pub(crate) fn resolve(&mut self, host: &str) -> Result<(), InputError> {
        self.found = self.lookup(host)?;
        Ok(())
    }

    /// The addresses the last `resolve` found.
    pub(crate) fn found(&self) -> &[Vec<u8>] {
        &self.found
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
