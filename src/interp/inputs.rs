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
    /// Files by path, relative to the folder the program runs in, which
    /// is `/run` (04 §11.01.06 "Run inputs"). A folder is each path a
    /// file is below.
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
    /// The programs a run may start, in the order they are taken
    /// (02 §07.06.24).
    pub processes: Vec<ScriptedProcess>,
    /// The system the run is on, as `RawFile.system` gives it
    /// (02 §07.06.23).
    pub system: System,
}

/// A run's system: Linux by default.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum System {
    #[default]
    Linux,
    Macos,
    Windows,
}

/// A program the run's `processes` let a start find: what it is started
/// with, what it writes and how it ends. A start takes the first unused
/// entry whose program and arguments are equal.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ScriptedProcess {
    pub program: String,
    pub arguments: Vec<String>,
    pub stdout: String,
    pub stderr: String,
    /// The exit code, when no `signal` ends the program.
    pub exit: i32,
    /// The signal that ends the program, instead of an exit.
    pub signal: Option<i32>,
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

/// `RawFile.lastError`'s kinds (02 §07.06.21): not found, a folder, and
/// a handle that isn't open, which is the system's `EBADF` (9).
const FILE_NOT_FOUND: i32 = 1;
const FILE_EXISTS: i32 = 3;
const FILE_IS_FOLDER: i32 = 4;
const FILE_BAD_HANDLE: i32 = 1009;
/// `ENOTEMPTY` (39), `EBUSY` (16) and `EINVAL` (22), 1,000 more than the
/// system's number.
const FILE_NOT_EMPTY: i32 = 1039;
const FILE_BUSY: i32 = 1016;
const FILE_INVALID: i32 = 1022;

/// The command the next start takes: what `RawProcess.commandBegin` and
/// the calls after it kept.
#[derive(Debug, Default)]
struct PendingCommand {
    program: String,
    arguments: Vec<String>,
}

/// A started scripted program: how it ends, and its pipes' handles.
#[derive(Debug)]
struct ScriptedChild {
    code: i64,
    pipes: [i64; 3],
}

/// An end of a scripted pipe: the bytes a reader holds, and where it is.
#[derive(Debug)]
struct ScriptedPipe {
    writer: bool,
    bytes: Vec<u8>,
    at: usize,
}

/// `ENOENT` and `EBADF` as `RawFile.lastError` keeps them.
const PROCESS_BAD_HANDLE: i32 = 1009;

/// The folder a run's program works in, by its absolute path.
const RUN_FOLDER: &str = "/run";

/// The key of `path` in the run's files: its parts below the working
/// folder, joined by `/`, with `.` and the empty parts gone and `..`
/// taken away with the part before it. `None` for the empty path and for
/// an absolute path outside `/run`.
fn resolve(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let relative = match path.strip_prefix('/') {
        Some(_) => match path.strip_prefix(RUN_FOLDER) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
            _ => return None,
        },
        None => path,
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Each folder `key` is below, from the outermost.
fn ancestors(key: &str) -> impl Iterator<Item = &str> {
    key.match_indices('/').map(move |(at, _)| &key[..at])
}

/// A file open in the run: its path, its position and whether it writes
/// at the end.
#[derive(Debug)]
struct OpenFile {
    path: String,
    at: usize,
    append: bool,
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
    /// Every file as the run has it now, by path (02 §07.06.21).
    files: BTreeMap<String, Vec<u8>>,
    /// The folders the run has made or was given by a file below them, by
    /// key; the working folder is always there.
    folders: BTreeSet<String>,
    /// When a file or folder was last written, in nanoseconds; the clock's
    /// start for one that never was.
    times: BTreeMap<String, u64>,
    /// The names the last listing, `current` or `canonical` kept, read a
    /// byte at a time.
    names: Vec<Vec<u8>>,
    /// The files open now, by handle.
    open: Vec<Option<OpenFile>>,
    /// The kind of the last failed file operation, as `RawFile.lastError`
    /// gives it.
    last_error: i32,
    /// The addresses of the last lookup, read a byte at a time.
    found: Vec<Vec<u8>>,
    /// The command being built, the scripted entries already taken, the
    /// children started and the pipes open (02 §07.06.24).
    pending: PendingCommand,
    taken: Vec<bool>,
    children: Vec<Option<ScriptedChild>>,
    pipes: Vec<Option<ScriptedPipe>>,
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
        let files: BTreeMap<String, Vec<u8>> = given
            .files
            .iter()
            .map(|(path, text)| (path.clone(), text.clone().into_bytes()))
            .collect();
        let folders = files
            .keys()
            .flat_map(|path| ancestors(path))
            .map(str::to_owned)
            .collect();
        Inputs {
            given,
            stdin,
            files,
            folders,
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

    /// Each file whose bytes differ from what the run was given, or that
    /// it made, with its text, by path.
    pub(crate) fn changed_files(&self) -> Vec<(String, String)> {
        self.files
            .iter()
            .filter(|(path, bytes)| {
                self.given.files.get(*path).map(String::as_bytes) != Some(bytes.as_slice())
            })
            .map(|(path, bytes)| (path.clone(), String::from_utf8_lossy(bytes).into_owned()))
            .collect()
    }

    /// Whether `key` names a folder.
    fn is_folder(&self, key: &str) -> bool {
        key.is_empty() || self.folders.contains(key)
    }

    /// Whether anything is below the folder `key`.
    fn has_children(&self, key: &str) -> bool {
        let prefix = if key.is_empty() {
            String::new()
        } else {
            format!("{key}/")
        };
        self.files.keys().any(|file| file.starts_with(&prefix))
            || self
                .folders
                .iter()
                .any(|folder| !folder.is_empty() && folder.starts_with(&prefix))
    }

    /// The nanosecond the clock's next reading would give, taken without
    /// reading it.
    fn next_time(&self) -> u64 {
        let Clock { start, step } = self.given.clock;
        start.saturating_add(step.saturating_mul(self.clock_reads))
    }

    /// Records that `key` was written now.
    fn touch(&mut self, key: &str) {
        let now = self.next_time();
        self.times.insert(key.to_owned(), now);
    }

    /// Fails with `kind` (`RawFile.lastError`'s numbers).
    fn fail(&mut self, kind: i32) -> i32 {
        self.last_error = kind;
        -1
    }

    /// Opens `path`: 0 read, 1 write (made or emptied), 2 append, 3 read
    /// and write. A handle, or -1.
    pub(crate) fn open_file(&mut self, path: &str, mode: u32) -> i64 {
        let Some(path) = resolve(path) else {
            return i64::from(self.fail(FILE_NOT_FOUND));
        };
        let path = path.as_str();
        if self.is_folder(path) {
            return i64::from(self.fail(FILE_IS_FOLDER));
        }
        let exists = self.files.contains_key(path);
        if !exists && matches!(mode, 0 | 3) {
            return i64::from(self.fail(FILE_NOT_FOUND));
        }
        if !exists {
            let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
            if !self.is_folder(parent) {
                return i64::from(self.fail(FILE_NOT_FOUND));
            }
        }
        if !exists || mode == 1 {
            self.touch(path);
        }
        let file = self.files.entry(path.to_owned()).or_default();
        if mode == 1 {
            file.clear();
        }
        let at = if mode == 2 { file.len() } else { 0 };
        self.open.push(Some(OpenFile {
            path: path.to_owned(),
            at,
            append: mode == 2,
        }));
        i64::try_from(self.open.len() - 1).unwrap_or(-1)
    }

    fn handle(&mut self, handle: i64) -> Option<&mut OpenFile> {
        usize::try_from(handle)
            .ok()
            .and_then(|index| self.open.get_mut(index))
            .and_then(Option::as_mut)
    }

    /// The next byte of the file `handle`: -1 at its end, -2 when it
    /// isn't open.
    pub(crate) fn read_file_byte(&mut self, handle: i64) -> i32 {
        let Some(file) = self.handle(handle) else {
            self.fail(FILE_BAD_HANDLE);
            return -2;
        };
        let (path, at) = (file.path.clone(), file.at);
        match self.files.get(&path).and_then(|bytes| bytes.get(at)) {
            Some(byte) => {
                let byte = i32::from(*byte);
                if let Some(file) = self.handle(handle) {
                    file.at += 1;
                }
                byte
            }
            None => -1,
        }
    }

    /// Writes `byte` at the position of the file `handle`, or at its end
    /// when it appends.
    pub(crate) fn write_file_byte(&mut self, handle: i64, byte: u8) -> i32 {
        let Some(file) = self.handle(handle) else {
            return self.fail(FILE_BAD_HANDLE);
        };
        let (path, at, append) = (file.path.clone(), file.at, file.append);
        self.touch(&path);
        let bytes = self.files.entry(path).or_default();
        let at = if append { bytes.len() } else { at };
        if at < bytes.len() {
            bytes[at] = byte;
        } else {
            bytes.resize(at, 0);
            bytes.push(byte);
        }
        if let Some(file) = self.handle(handle) {
            file.at = at + 1;
        }
        0
    }

    pub(crate) fn seek_file(&mut self, handle: i64, position: u64) -> i32 {
        match self.handle(handle) {
            Some(file) => {
                file.at = usize::try_from(position).unwrap_or(usize::MAX);
                0
            }
            None => self.fail(FILE_BAD_HANDLE),
        }
    }

    pub(crate) fn file_position(&mut self, handle: i64) -> i64 {
        match self.handle(handle) {
            Some(file) => i64::try_from(file.at).unwrap_or(i64::MAX),
            None => i64::from(self.fail(FILE_BAD_HANDLE)),
        }
    }

    /// A flush or a sync: the run's files have nothing to pass on.
    pub(crate) fn sync_file(&mut self, handle: i64) -> i32 {
        match self.handle(handle) {
            Some(_) => 0,
            None => self.fail(FILE_BAD_HANDLE),
        }
    }

    pub(crate) fn close_file(&mut self, handle: i64) -> i32 {
        match usize::try_from(handle)
            .ok()
            .and_then(|index| self.open.get_mut(index))
        {
            Some(slot @ Some(_)) => {
                *slot = None;
                0
            }
            _ => self.fail(FILE_BAD_HANDLE),
        }
    }

    pub(crate) fn rename_file(&mut self, source: &str, target: &str) -> i32 {
        let (Some(source), Some(target)) = (resolve(source), resolve(target)) else {
            return self.fail(FILE_NOT_FOUND);
        };
        if self.is_folder(&source) && !source.is_empty() {
            return self.rename_folder(&source, &target);
        }
        if self.is_folder(&target) {
            return self.fail(FILE_IS_FOLDER);
        }
        if !self.files.contains_key(&source) {
            return self.fail(FILE_NOT_FOUND);
        }
        let parent = target.rsplit_once('/').map_or("", |(parent, _)| parent);
        if !self.is_folder(parent) {
            return self.fail(FILE_NOT_FOUND);
        }
        if let Some(bytes) = self.files.remove(&source) {
            self.files.insert(target.clone(), bytes);
        }
        if let Some(time) = self.times.remove(&source) {
            self.times.insert(target, time);
        }
        0
    }

    /// Renames the folder `source` with all it holds, as `rename` does on
    /// disk: never over a file, a folder that isn't empty, or into itself.
    fn rename_folder(&mut self, source: &str, target: &str) -> i32 {
        let below = |key: &str, folder: &str| {
            key.starts_with(folder) && key[folder.len()..].starts_with('/')
        };
        if target.is_empty() || target == source || below(target, source) {
            return self.fail(FILE_INVALID);
        }
        // `ENOTDIR`, which the runtime reports as not found.
        if self.files.contains_key(target) {
            return self.fail(FILE_NOT_FOUND);
        }
        if self.is_folder(target) {
            let holds = self
                .files
                .keys()
                .chain(&self.folders)
                .any(|key| below(key, target));
            if holds {
                return self.fail(FILE_NOT_EMPTY);
            }
        }
        let parent = target.rsplit_once('/').map_or("", |(parent, _)| parent);
        if !self.is_folder(parent) {
            return self.fail(FILE_NOT_FOUND);
        }
        let moved = |key: &str| format!("{target}{}", &key[source.len()..]);
        let files: Vec<String> = self
            .files
            .keys()
            .filter(|key| below(key, source))
            .cloned()
            .collect();
        for key in files {
            if let Some(bytes) = self.files.remove(&key) {
                self.files.insert(moved(&key), bytes);
            }
            if let Some(time) = self.times.remove(&key) {
                self.times.insert(moved(&key), time);
            }
        }
        let folders: Vec<String> = self
            .folders
            .iter()
            .filter(|key| *key == source || below(key, source))
            .cloned()
            .collect();
        for key in folders {
            self.folders.remove(&key);
            if let Some(time) = self.times.remove(&key) {
                self.times.insert(moved(&key), time);
            }
            self.folders.insert(moved(&key));
        }
        0
    }

    pub(crate) fn remove_file(&mut self, path: &str) -> i32 {
        let Some(path) = resolve(path) else {
            return self.fail(FILE_NOT_FOUND);
        };
        match self.files.remove(&path) {
            Some(_) => {
                self.times.remove(&path);
                0
            }
            None if self.is_folder(&path) => self.fail(FILE_IS_FOLDER),
            None => self.fail(FILE_NOT_FOUND),
        }
    }

    /// What `path` is: 1 a file, 2 a folder; -1 when nothing is there. The
    /// run has no links, so `follow` changes nothing.
    pub(crate) fn path_kind(&mut self, path: &str, _follow: bool) -> i32 {
        match resolve(path) {
            Some(key) if self.files.contains_key(&key) => 1,
            Some(key) if self.is_folder(&key) => 2,
            _ => self.fail(FILE_NOT_FOUND),
        }
    }

    /// The size of a file; -1 when it failed.
    pub(crate) fn file_size(&mut self, path: &str) -> i64 {
        match resolve(path) {
            Some(key) if self.files.contains_key(&key) => {
                i64::try_from(self.files[&key].len()).unwrap_or(i64::MAX)
            }
            Some(key) if self.is_folder(&key) => i64::from(self.fail(FILE_IS_FOLDER)),
            _ => i64::from(self.fail(FILE_NOT_FOUND)),
        }
    }

    /// When a file or folder was last written, in nanoseconds since 1970:
    /// the clock's start for one the run was given and never wrote, the
    /// clock's next reading for one it wrote. The least `i64` when it
    /// failed.
    pub(crate) fn file_modified(&mut self, path: &str) -> i64 {
        match resolve(path) {
            Some(key) if self.files.contains_key(&key) || self.is_folder(&key) => {
                let time = self
                    .times
                    .get(&key)
                    .copied()
                    .unwrap_or(self.given.clock.start);
                i64::try_from(time).unwrap_or(i64::MAX)
            }
            _ => {
                self.fail(FILE_NOT_FOUND);
                i64::MIN
            }
        }
    }

    /// Makes the folder `path`, whose parent is there.
    pub(crate) fn make_folder(&mut self, path: &str) -> i32 {
        let Some(key) = resolve(path) else {
            return self.fail(FILE_NOT_FOUND);
        };
        if self.files.contains_key(&key) || self.is_folder(&key) {
            return self.fail(FILE_EXISTS);
        }
        let parent = key.rsplit_once('/').map_or("", |(parent, _)| parent);
        if !self.is_folder(parent) {
            return self.fail(FILE_NOT_FOUND);
        }
        self.touch(&key);
        self.folders.insert(key);
        0
    }

    /// Removes the folder `path` when nothing is in it.
    pub(crate) fn remove_folder(&mut self, path: &str) -> i32 {
        let Some(key) = resolve(path) else {
            return self.fail(FILE_NOT_FOUND);
        };
        if key.is_empty() {
            return self.fail(FILE_BUSY);
        }
        if !self.is_folder(&key) {
            return self.fail(FILE_NOT_FOUND);
        }
        if self.has_children(&key) {
            return self.fail(FILE_NOT_EMPTY);
        }
        self.folders.remove(&key);
        self.times.remove(&key);
        0
    }

    /// A mode change: the run's files keep none, so it succeeds when
    /// `path` is there.
    pub(crate) fn set_permissions(&mut self, path: &str) -> i32 {
        match resolve(path) {
            Some(key) if self.files.contains_key(&key) || self.is_folder(&key) => 0,
            _ => self.fail(FILE_NOT_FOUND),
        }
    }

    /// Keeps the names in the folder `path`, sorted bytewise, and gives
    /// how many; -1 when `path` isn't a folder.
    pub(crate) fn list_folder(&mut self, path: &str) -> i64 {
        let Some(key) = resolve(path).filter(|key| self.is_folder(key)) else {
            return i64::from(self.fail(FILE_NOT_FOUND));
        };
        let prefix = if key.is_empty() {
            String::new()
        } else {
            format!("{key}/")
        };
        let below = self
            .files
            .keys()
            .map(String::as_str)
            .chain(self.folders.iter().map(String::as_str))
            .filter_map(|below| below.strip_prefix(prefix.as_str()))
            .filter_map(|rest| rest.split('/').next())
            .filter(|name| !name.is_empty())
            .map(|name| name.as_bytes().to_vec())
            .collect::<BTreeSet<_>>();
        self.names = below.into_iter().collect();
        i64::try_from(self.names.len()).unwrap_or(i64::MAX)
    }

    /// Keeps the working folder's absolute path.
    pub(crate) fn current_folder(&mut self) -> i64 {
        self.names = vec![RUN_FOLDER.as_bytes().to_vec()];
        1
    }

    /// Keeps the absolute path of `path`, which must be there; -1 when it
    /// isn't.
    pub(crate) fn canonical_path(&mut self, path: &str) -> i64 {
        match resolve(path) {
            Some(key) if self.files.contains_key(&key) || self.is_folder(&key) => {
                let text = if key.is_empty() {
                    RUN_FOLDER.to_owned()
                } else {
                    format!("{RUN_FOLDER}/{key}")
                };
                self.names = vec![text.into_bytes()];
                1
            }
            _ => i64::from(self.fail(FILE_NOT_FOUND)),
        }
    }

    /// Starts a new command for `program`.
    pub(crate) fn process_begin(&mut self, program: &str) {
        self.pending = PendingCommand {
            program: program.to_owned(),
            arguments: Vec::new(),
        };
    }

    pub(crate) fn process_argument(&mut self, value: &str) {
        self.pending.arguments.push(value.to_owned());
    }

    /// Starts the pending command from the first unused entry of the run's
    /// `processes` with its program and arguments (02 §07.06.24): the
    /// child's id, or -1 with `NotFound` when none matches. A piped start
    /// gives the child three pipes: what it writes is held in its output
    /// and errors, and what is written to its input is dropped.
    pub(crate) fn process_start(&mut self, piped: bool) -> i64 {
        self.taken.resize(self.given.processes.len(), false);
        let found = self
            .given
            .processes
            .iter()
            .enumerate()
            .position(|(at, entry)| {
                !self.taken[at]
                    && entry.program == self.pending.program
                    && entry.arguments == self.pending.arguments
            });
        let Some(at) = found else {
            return i64::from(self.fail(FILE_NOT_FOUND));
        };
        self.taken[at] = true;
        let entry = self.given.processes[at].clone();
        let code = match entry.signal {
            Some(signal) => -i64::from(signal) - 1,
            None => i64::from(entry.exit & 255),
        };
        let mut pipes = [-1; 3];
        if piped {
            let ends = [
                (true, Vec::new()),
                (false, entry.stdout.into_bytes()),
                (false, entry.stderr.into_bytes()),
            ];
            for (pipe, (writer, bytes)) in pipes.iter_mut().zip(ends) {
                self.pipes.push(Some(ScriptedPipe {
                    writer,
                    bytes,
                    at: 0,
                }));
                *pipe = i64::try_from(self.pipes.len() - 1).unwrap_or(-1);
            }
        }
        self.children.push(Some(ScriptedChild { code, pipes }));
        i64::try_from(self.children.len() - 1).unwrap_or(-1)
    }

    /// The handle of a child's `which`th pipe; -1 when there is none.
    pub(crate) fn process_pipe(&self, child: i64, which: u32) -> i64 {
        let child = usize::try_from(child)
            .ok()
            .and_then(|at| self.children.get(at))
            .and_then(Option::as_ref);
        child
            .and_then(|child| child.pipes.get(which as usize))
            .copied()
            .unwrap_or(-1)
    }

    fn pipe_of(&mut self, handle: i64) -> Option<&mut ScriptedPipe> {
        let at = usize::try_from(handle).ok()?;
        self.pipes.get_mut(at)?.as_mut()
    }

    /// A pipe's next byte: -1 at its end and -2 when it is an input.
    pub(crate) fn pipe_read(&mut self, handle: i64) -> i32 {
        match self.pipe_of(handle) {
            Some(pipe) if !pipe.writer => match pipe.bytes.get(pipe.at).copied() {
                Some(byte) => {
                    pipe.at += 1;
                    i32::from(byte)
                }
                None => -1,
            },
            _ => {
                self.fail(PROCESS_BAD_HANDLE);
                -2
            }
        }
    }

    pub(crate) fn pipe_buffered(&mut self, handle: i64) -> usize {
        self.pipe_of(handle)
            .map_or(0, |pipe| pipe.bytes.len() - pipe.at)
    }

    /// A byte written to a child's input is dropped.
    pub(crate) fn pipe_write(&mut self, handle: i64) -> i32 {
        match self.pipe_of(handle) {
            Some(pipe) if pipe.writer => 0,
            _ => self.fail(PROCESS_BAD_HANDLE),
        }
    }

    pub(crate) fn pipe_close(&mut self, handle: i64) -> i32 {
        let Some(slot) = usize::try_from(handle)
            .ok()
            .and_then(|at| self.pipes.get_mut(at))
        else {
            return self.fail(PROCESS_BAD_HANDLE);
        };
        match slot.take() {
            Some(_) => 0,
            None => self.fail(PROCESS_BAD_HANDLE),
        }
    }

    /// Moves a pipe's bytes to a new handle, leaving the old pipe empty.
    pub(crate) fn pipe_move(&mut self, handle: i64) -> i64 {
        let Some(pipe) = self.pipe_of(handle) else {
            return i64::from(self.fail(PROCESS_BAD_HANDLE));
        };
        let moved = ScriptedPipe {
            writer: pipe.writer,
            bytes: std::mem::take(&mut pipe.bytes),
            at: std::mem::take(&mut pipe.at),
        };
        self.pipes.push(Some(moved));
        i64::try_from(self.pipes.len() - 1).unwrap_or(-1)
    }

    /// How a child ends: its exit code, or -1 less the signal; -1 when the
    /// child isn't there. The child is forgotten.
    pub(crate) fn process_wait(&mut self, child: i64) -> i64 {
        match self.take_child(child) {
            Some(child) => child.code,
            None => i64::from(self.fail(PROCESS_BAD_HANDLE)),
        }
    }

    fn take_child(&mut self, child: i64) -> Option<ScriptedChild> {
        let at = usize::try_from(child).ok()?;
        self.children.get_mut(at)?.take()
    }

    /// A kill of a child that is there changes nothing: it ends as its
    /// entry says.
    pub(crate) fn process_kill(&mut self, child: i64) -> i32 {
        let there = usize::try_from(child)
            .ok()
            .and_then(|at| self.children.get(at))
            .is_some_and(Option::is_some);
        if there {
            0
        } else {
            self.fail(PROCESS_BAD_HANDLE)
        }
    }

    pub(crate) fn process_release(&mut self, child: i64) {
        self.take_child(child);
    }

    /// Keeps the program's own path, `/run/<name>`.
    pub(crate) fn executable(&mut self, name: &str) -> i64 {
        self.names = vec![format!("{RUN_FOLDER}/{name}").into_bytes()];
        1
    }

    /// The names the last listing kept.
    pub(crate) fn names(&self) -> &[Vec<u8>] {
        &self.names
    }

    pub(crate) fn last_file_error(&self) -> i32 {
        self.last_error
    }

    /// The system the run is on: 0 Linux, 1 macOS, 2 Windows.
    pub(crate) fn system(&self) -> i32 {
        match self.given.system {
            System::Linux => 0,
            System::Macos => 1,
            System::Windows => 2,
        }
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
