//! The C runtime's functions, in Rust over the interpreter's memory
//! (04 §11.01.07): the allocator and its budget, the writers, and what a
//! harness build answers from the run's inputs (04 §11.01.06 "Run
//! inputs").

use super::memory::{word, BLOCK_LIMIT};
use super::scalar;
use super::{Machine, Site, Step, Stop};
use crate::ir::IrType;
use crate::runtime as rt;

/// The fields of the prelude's `Arena` record, as the runtime reads them:
/// its newest chunk, the bytes of it in use, its size and the allocations
/// made in it.
const ARENA_CHUNK: u64 = 0;
const ARENA_SIZE: u64 = 16;
const ARENA_COUNT: u64 = 24;

impl<'m> Machine<'m> {
    // ----- the allocator ------------------------------------------------

    /// Whether the budget is full; the first time, it keeps how much was
    /// printed and destroyed.
    pub(super) fn over_budget(&mut self) -> bool {
        let over = !self.uncounted && self.budget.is_some_and(|budget| self.live >= budget);
        if over && self.short_of_memory.is_none() {
            self.short_of_memory = Some((self.printed, self.destroyed));
        }
        over
    }

    fn count_one(&mut self) {
        if !self.uncounted {
            self.live = self.live.wrapping_add(1);
        }
    }

    fn uncount_one(&mut self) {
        if !self.uncounted {
            self.live = self.live.wrapping_sub(1);
        }
    }

    /// Memory for `size` bytes, not counted: a value of no size is at its
    /// alignment.
    fn raw_alloc(&mut self, size: u64, align: u64) -> Option<u64> {
        if size == 0 {
            return Some(align);
        }
        (size < BLOCK_LIMIT).then(|| self.memory.allocate(size))
    }

    /// `struck_alloc`: running out is an abort at `site`.
    pub(super) fn alloc(&mut self, size: u64, align: u64, site: Site<'m>) -> Step<'m, u64> {
        if let Some((memory, reserved)) = self.reserved {
            if reserved == size {
                self.reserved = None;
                return Ok(memory);
            }
        }
        let memory = if self.over_budget() {
            None
        } else {
            self.raw_alloc(size, align)
        };
        let Some(memory) = memory else {
            return Err(self.out_of_memory(site));
        };
        self.count_one();
        Ok(memory)
    }

    /// `struck_reserve`: sets a block aside for the allocation that
    /// follows, or says there is no memory.
    pub(super) fn reserve(&mut self, size: u64, align: u64) -> Step<'m, bool> {
        if self.over_budget() {
            return Ok(false);
        }
        let Some(memory) = self.raw_alloc(size, align) else {
            return Ok(false);
        };
        self.count_one();
        self.reserved = Some((memory, size));
        Ok(true)
    }

    pub(super) fn free(&mut self, memory: u64, size: u64) -> Step<'m, ()> {
        self.uncount_one();
        if size != 0 {
            self.memory.release(memory)?;
        }
        Ok(())
    }

    /// A buffer from `old` slots of `size` bytes to `new`; `None` when
    /// there is no memory, the buffer unchanged.
    pub(super) fn resize(
        &mut self,
        memory: u64,
        old: u64,
        new: u64,
        size: u64,
        align: u64,
    ) -> Step<'m, Option<u64>> {
        let old_bytes = old.wrapping_mul(size);
        let Some(new_bytes) = new.checked_mul(size) else {
            return Ok(None);
        };
        if new == 0 {
            if old != 0 {
                self.free(memory, old_bytes)?;
            }
            return Ok(Some(align));
        }
        if old == 0 {
            let fresh = if self.over_budget() {
                None
            } else {
                self.raw_alloc(new_bytes, align)
            };
            if fresh.is_some() {
                self.count_one();
            }
            return Ok(fresh);
        }
        if new_bytes == 0 || old_bytes == 0 {
            return Ok(if new_bytes == 0 {
                Some(align)
            } else {
                self.raw_alloc(new_bytes, align)
            });
        }
        let Some(moved) = self.raw_alloc(new_bytes, align) else {
            return Ok(None);
        };
        self.memory.copy(moved, memory, old_bytes.min(new_bytes))?;
        self.memory.release(memory)?;
        Ok(Some(moved))
    }

    /// A value in the arena at `arena`, counted until the arena is
    /// destroyed; `None` when there is no memory.
    pub(super) fn arena_alloc(
        &mut self,
        arena: u64,
        size: u64,
        align: u64,
    ) -> Step<'m, Option<u64>> {
        let _ = align;
        if self.over_budget() || size >= BLOCK_LIMIT {
            return Ok(None);
        }
        let memory = self.memory.allocate(size);
        self.memory.set_word(arena + ARENA_CHUNK, memory)?;
        if self.memory.word(arena + ARENA_SIZE)? == 0 {
            self.memory.set_word(arena + ARENA_SIZE, 1)?;
        }
        let count = self.memory.word(arena + ARENA_COUNT)?;
        self.memory.set_word(arena + ARENA_COUNT, count + 1)?;
        self.count_one();
        Ok(Some(memory))
    }

    /// A buffer in an arena: growing copies it to new memory there and
    /// leaves the old, counted once from its first slot.
    pub(super) fn arena_resize(
        &mut self,
        arena: u64,
        memory: u64,
        old: u64,
        new: u64,
        size: u64,
        align: u64,
    ) -> Step<'m, Option<u64>> {
        let Some(new_bytes) = new.checked_mul(size) else {
            return Ok(None);
        };
        if new == 0 {
            return Ok(Some(align));
        }
        if old == 0 {
            return self.arena_alloc(arena, new_bytes, align);
        }
        if new_bytes >= BLOCK_LIMIT {
            return Ok(None);
        }
        let moved = self.memory.allocate(new_bytes);
        self.memory
            .copy(moved, memory, old.wrapping_mul(size).min(new_bytes))?;
        Ok(Some(moved))
    }

    /// `struck_arena_free`: its allocations stop counting.
    pub(super) fn arena_free(&mut self, arena: u64) -> Step<'m, ()> {
        let count = self.memory.word(arena + ARENA_COUNT)?;
        self.live = self.live.wrapping_sub(count);
        Ok(())
    }

    /// A table's memory, whose address is at `columns`, from `old` rows of
    /// capacity to `new`, keeping the first `count` rows of each column;
    /// false when there is no memory.
    pub(super) fn table_resize(
        &mut self,
        columns: u64,
        arena: Option<u64>,
        count: u64,
        old: u64,
        new: u64,
        row: u32,
    ) -> Step<'m, bool> {
        let layout = self.columns(row)?;
        let align = layout.iter().map(|(_, _, align)| *align).max().unwrap_or(1);
        let bytes_of = |capacity: u64| -> Option<u64> {
            let mut offset: u64 = 0;
            for (_, size, align) in &layout {
                offset = offset.checked_add(align - 1)? / align * align;
                offset = offset.checked_add(capacity.checked_mul(*size)?)?;
            }
            Some(offset)
        };
        let (Some(old_bytes), Some(new_bytes)) = (bytes_of(old), bytes_of(new)) else {
            return Ok(false);
        };
        let fresh = if new == 0 {
            Some(align)
        } else if let Some(arena) = arena {
            if old == 0 {
                self.arena_alloc(arena, new_bytes, align)?
            } else if new_bytes >= BLOCK_LIMIT {
                None
            } else {
                Some(self.memory.allocate(new_bytes))
            }
        } else if old == 0 {
            let fresh = if self.over_budget() {
                None
            } else {
                self.raw_alloc(new_bytes, align)
            };
            if fresh.is_some() {
                self.count_one();
            }
            fresh
        } else {
            self.raw_alloc(new_bytes, align)
        };
        let Some(fresh) = fresh else {
            return Ok(false);
        };
        let memory = self.memory.word(columns)?;
        if new != 0 && count != 0 {
            for (column, (_, size, _)) in layout.iter().enumerate() {
                let to = self.column_offset(row, column as u32, new)?;
                let from = self.column_offset(row, column as u32, old)?;
                self.memory.copy(fresh + to, memory + from, count * size)?;
            }
        }
        if arena.is_none() && old != 0 {
            if old_bytes != 0 {
                self.memory.release(memory)?;
            }
            if new == 0 {
                self.uncount_one();
            }
        }
        self.memory.set_word(columns, fresh)?;
        Ok(true)
    }

    // ----- externs ------------------------------------------------------

    /// Calls the extern `index`: a runtime function, run here, or a C
    /// function, which the interpreter can't run.
    pub(super) fn call_extern(&mut self, index: usize, args: Vec<Vec<u8>>) -> Step<'m, Vec<u8>> {
        self.step()?;
        let item = &self.module.externs[index];
        let symbol = item.symbol.as_str();
        let params = &item.signature.params;
        let result = &item.signature.result;
        let number = |at: usize| -> i128 {
            match (params.get(at), args.get(at)) {
                (Some(IrType::Int(kind)), Some(bytes)) => scalar::int(bytes, *kind),
                (Some(IrType::Bool), Some(bytes)) => i128::from(bytes[0] & 1),
                (_, Some(bytes)) => i128::from(word(bytes)),
                _ => 0,
            }
        };
        let text = |this: &mut Self, at: usize| -> Step<'m, String> {
            let fat = args.get(at).map(Vec::as_slice).unwrap_or(&[0; 16]);
            Ok(String::from_utf8_lossy(&this.text(fat)?).into_owned())
        };
        let value: i128 = match symbol {
            "struck_print" => {
                let message = self.text(&args[0])?;
                self.out
                    .extend_from_slice(format!("\u{2}P\u{1}b{}:", message.len()).as_bytes());
                self.out.extend_from_slice(&message);
                self.out.push(3);
                self.printed += 1;
                0
            }
            rt::PANIC_VALUE | "struck_panic_value" => {
                let message = self.text(&args[0])?;
                return Err(Stop::Abort {
                    kind: rt::ABORT_PANIC,
                    site: self.call_site,
                    message,
                    index: 0,
                    length: 0,
                });
            }
            "struck_uncounted" => {
                self.uncounted = number(0) != 0;
                0
            }
            "struck_text_part" => {
                let (data, length) = (self.text(&args[0])?, 0);
                let _ = length;
                let separator = self.text(&args[1])?;
                let at = word(&args[2]);
                let start = self.memory.word(at)? as usize;
                let n = separator.len();
                let end = data.len();
                let mut found = None;
                let mut index = start;
                while index + n <= end {
                    if data[index..index + n] == separator[..] {
                        found = Some(index);
                        break;
                    }
                    index += 1;
                }
                let (next, part) = match found {
                    Some(index) => (index + n, index - start),
                    None => (end + 1, end - start),
                };
                self.memory.set_word(at, next as u64)?;
                part as i128
            }
            "struck_text_line" => {
                let data = self.text(&args[0])?;
                let at = word(&args[1]);
                let start = self.memory.word(at)? as usize;
                let end = data.len();
                let mut part = end - start;
                let mut next = end;
                for index in start..end {
                    if data[index] == b'\n' {
                        next = index + 1;
                        part = if index > start && data[index - 1] == b'\r' {
                            index - 1 - start
                        } else {
                            index - start
                        };
                        break;
                    }
                }
                self.memory.set_word(at, next as u64)?;
                part as i128
            }
            rt::WAIT => {
                // Every other thread has run to its end: a word still at
                // `expected` is a lock no thread will give back.
                let at = self.memory.read(word(&args[0]), 4)?;
                if u32::from_le_bytes([at[0], at[1], at[2], at[3]]) == number(1) as u32 {
                    return Err(Stop::Fault(
                        "waits for a lock another thread holds: the interpreter runs each \
                         thread to its end when it is spawned"
                            .to_owned(),
                    ));
                }
                0
            }
            rt::WAKE | rt::THREAD_JOIN | rt::SLEEP | rt::CONSOLE_FLUSH => 0,
            rt::THREAD_CORES => 1,
            rt::THREAD_START => {
                let (thread, entry, job) = (word(&args[0]), word(&args[1]), word(&args[2]));
                self.memory.set_word(thread + 8, entry)?;
                self.memory.set_word(thread + 16, job)?;
                self.memory.set_word(thread, 1)?;
                // A thread runs to its end when it starts, with state of
                // its own.
                let saved = (
                    self.alloc_site,
                    self.call_site,
                    self.uncounted,
                    self.reserved,
                );
                (
                    self.alloc_site,
                    self.call_site,
                    self.uncounted,
                    self.reserved,
                ) = (Site::Unknown, Site::Unknown, false, None);
                self.call_address(entry, vec![job.to_le_bytes().to_vec()])?;
                (
                    self.alloc_site,
                    self.call_site,
                    self.uncounted,
                    self.reserved,
                ) = saved;
                0
            }
            rt::PARALLEL_FOR => {
                let (body, env, n) = (word(&args[0]), word(&args[1]), word(&args[2]));
                let env = env.to_le_bytes().to_vec();
                if self.reverse_parallel {
                    for at in (0..n).rev() {
                        let range = vec![
                            env.clone(),
                            at.to_le_bytes().to_vec(),
                            (at + 1).to_le_bytes().to_vec(),
                        ];
                        self.call_address(body, range)?;
                    }
                } else if n != 0 {
                    let range = vec![env, 0u64.to_le_bytes().to_vec(), n.to_le_bytes().to_vec()];
                    self.call_address(body, range)?;
                }
                0
            }
            rt::FLOAT_TEXT => {
                let x = scalar::float(&args[1], crate::ir::FloatKind::F64);
                let text = float_text(x, number(2) as u8);
                self.memory.write(word(&args[0]), text.as_bytes())?;
                text.len() as i128
            }
            rt::FIXED_TEXT => {
                let x = scalar::float(&args[1], crate::ir::FloatKind::F64);
                let text = fixed_text(x, number(2) as u64);
                self.memory.write(word(&args[0]), text.as_bytes())?;
                text.len() as i128
            }
            rt::CONSOLE_READ_BYTE => self.inputs.read_byte().map_or(-1, i128::from),
            rt::CONSOLE_BUFFERED => self.inputs.buffered() as i128,
            rt::CONSOLE_WRITE_BYTE => {
                self.out
                    .extend_from_slice(format!("\u{2}O{}\u{3}", number(0) as u8).as_bytes());
                0
            }
            rt::CONSOLE_ERROR => {
                let message = self.text(&args[0])?;
                self.out
                    .extend_from_slice(format!("\u{2}E\u{1}b{}:", message.len()).as_bytes());
                self.out.extend_from_slice(&message);
                self.out.push(3);
                0
            }
            rt::FILE_OPEN => {
                let path = text(self, 0)?;
                i128::from(self.inputs.open_file(&path, number(1) as u32))
            }
            rt::FILE_READ_BYTE => i128::from(self.inputs.read_file_byte(number(0) as i64)),
            rt::FILE_WRITE_BYTE => i128::from(
                self.inputs
                    .write_file_byte(number(0) as i64, number(1) as u8),
            ),
            rt::FILE_SEEK => i128::from(self.inputs.seek_file(number(0) as i64, number(1) as u64)),
            rt::FILE_POSITION => i128::from(self.inputs.file_position(number(0) as i64)),
            rt::FILE_FLUSH | rt::FILE_SYNC => i128::from(self.inputs.sync_file(number(0) as i64)),
            rt::FILE_CLOSE => i128::from(self.inputs.close_file(number(0) as i64)),
            rt::FILE_RENAME => {
                let (source, target) = (text(self, 0)?, text(self, 1)?);
                i128::from(self.inputs.rename_file(&source, &target))
            }
            rt::FILE_REMOVE => {
                let path = text(self, 0)?;
                i128::from(self.inputs.remove_file(&path))
            }
            rt::FILE_LAST_ERROR => i128::from(self.inputs.last_file_error()),
            rt::FILE_SYSTEM => i128::from(self.inputs.system()),
            rt::FILE_KIND => {
                let path = text(self, 0)?;
                i128::from(self.inputs.path_kind(&path, number(1) != 0))
            }
            rt::FILE_SIZE => {
                let path = text(self, 0)?;
                i128::from(self.inputs.file_size(&path))
            }
            rt::FILE_MODIFIED => {
                let path = text(self, 0)?;
                i128::from(self.inputs.file_modified(&path))
            }
            rt::FILE_MAKE_FOLDER => {
                let path = text(self, 0)?;
                i128::from(self.inputs.make_folder(&path))
            }
            rt::FILE_REMOVE_FOLDER => {
                let path = text(self, 0)?;
                i128::from(self.inputs.remove_folder(&path))
            }
            rt::FILE_SET_PERMISSIONS => {
                let path = text(self, 0)?;
                i128::from(self.inputs.set_permissions(&path))
            }
            rt::FILE_LIST => {
                let path = text(self, 0)?;
                i128::from(self.inputs.list_folder(&path))
            }
            rt::FILE_CURRENT => i128::from(self.inputs.current_folder()),
            rt::FILE_CANONICAL => {
                let path = text(self, 0)?;
                i128::from(self.inputs.canonical_path(&path))
            }
            rt::FILE_NAME_LENGTH => match self.inputs.names().get(number(0) as usize) {
                Some(name) => name.len() as i128,
                None => return Err(Stop::Fault(format!("no name {} listed", number(0)))),
            },
            rt::FILE_NAME_BYTE => {
                let (index, at) = (number(0) as usize, number(1) as usize);
                match self.inputs.names().get(index).and_then(|name| name.get(at)) {
                    Some(byte) => i128::from(*byte),
                    None => return Err(Stop::Fault("a name byte past the name".to_owned())),
                }
            }
            rt::ARG_COUNT => self.inputs.arguments().len() as i128 + 1,
            rt::ARG_LENGTH => self.argument(number(0) as usize)?.len() as i128,
            rt::ARG_BYTE => {
                let argument = self.argument(number(0) as usize)?;
                match argument.as_bytes().get(number(1) as usize) {
                    Some(byte) => i128::from(*byte),
                    None => return Err(Stop::Fault(format!("no byte {}", number(1)))),
                }
            }
            rt::VAR_LENGTH => {
                let name = text(self, 0)?;
                self.inputs
                    .variable(&name)
                    .map_or(-1, |value| value.len() as i128)
            }
            rt::VAR_BYTE => {
                let name = text(self, 0)?;
                match self
                    .inputs
                    .variable(&name)
                    .and_then(|value| value.as_bytes().get(number(1) as usize))
                {
                    Some(byte) => i128::from(*byte),
                    None => return Err(Stop::Fault(format!("no variable `{name}` to read"))),
                }
            }
            rt::ENTROPY => i128::from(self.inputs.read_entropy()),
            rt::EXIT => return Err(Stop::Exit(number(0) as i32)),
            rt::CLOCK_MONOTONIC | rt::CLOCK_SYSTEM => i128::from(self.inputs.clock()),
            rt::NET_LOOKUP => {
                let host = text(self, 0)?;
                match self.inputs.resolve(&host) {
                    Ok(()) => 0,
                    Err(_) => 1,
                }
            }
            rt::NET_COUNT => self.inputs.found().len() as i128,
            rt::NET_ADDRESS_LENGTH => match self.inputs.found().get(number(0) as usize) {
                Some(address) => address.len() as i128,
                None => return Err(Stop::Fault(format!("no address {} found", number(0)))),
            },
            rt::NET_ADDRESS_BYTE => {
                let (index, at) = (number(0) as usize, number(1) as usize);
                match self
                    .inputs
                    .found()
                    .get(index)
                    .and_then(|address| address.get(at))
                {
                    Some(byte) => i128::from(*byte),
                    None => return Err(Stop::Fault("a byte past the address".to_owned())),
                }
            }
            rt::PROCESS_BEGIN => {
                let program = text(self, 0)?;
                self.inputs.process_begin(&program);
                0
            }
            rt::PROCESS_ARGUMENT => {
                let argument = text(self, 0)?;
                self.inputs.process_argument(&argument);
                0
            }
            rt::PROCESS_VARIABLE | rt::PROCESS_FOLDER => 0,
            rt::PROCESS_START => i128::from(self.inputs.process_start(number(0) != 0)),
            rt::PROCESS_PIPE => {
                i128::from(self.inputs.process_pipe(number(0) as i64, number(1) as u32))
            }
            rt::PROCESS_PIPE_READ => i128::from(self.inputs.pipe_read(number(0) as i64)),
            rt::PROCESS_PIPE_BUFFERED => self.inputs.pipe_buffered(number(0) as i64) as i128,
            rt::PROCESS_PIPE_WRITE => i128::from(self.inputs.pipe_write(number(0) as i64)),
            rt::PROCESS_PIPE_CLOSE => i128::from(self.inputs.pipe_close(number(0) as i64)),
            rt::PROCESS_PIPE_MOVE => i128::from(self.inputs.pipe_move(number(0) as i64)),
            rt::PROCESS_DRAIN => 0,
            rt::PROCESS_WAIT => i128::from(self.inputs.process_wait(number(0) as i64)),
            rt::PROCESS_KILL => i128::from(self.inputs.process_kill(number(0) as i64)),
            rt::PROCESS_RELEASE => {
                self.inputs.process_release(number(0) as i64);
                0
            }
            rt::PROCESS_EXECUTABLE => {
                let name = self.program_name.clone();
                i128::from(self.inputs.executable(&name))
            }
            _ => {
                if let (Some(value), IrType::Float(kind)) = (math(symbol, params, &args), result) {
                    return Ok(scalar::float_bytes(value, *kind));
                }
                return Err(Stop::Unsupported(format!("function `{symbol}`")));
            }
        };
        Ok(match result {
            IrType::Int(kind) => scalar::int_bytes(value, *kind),
            IrType::Bool => vec![u8::from(value != 0)],
            IrType::Never => {
                return Err(Stop::Fault(format!(
                    "`{symbol}` returned, but never returns"
                )))
            }
            _ => Vec::new(),
        })
    }

    fn argument(&self, index: usize) -> Step<'m, String> {
        if index == 0 {
            return Ok(self.program_name.clone());
        }
        self.inputs
            .arguments()
            .get(index - 1)
            .cloned()
            .ok_or_else(|| Stop::Fault(format!("no argument {index}")))
    }
}

/// A C math function of `<math.h>` (02 §07.06.12), by its name: the `f`
/// forms compute in single precision.
fn math(symbol: &str, params: &[IrType], args: &[Vec<u8>]) -> Option<f64> {
    let kind = match params.first()? {
        IrType::Float(kind) => *kind,
        _ => return None,
    };
    let x = scalar::float(args.first()?, kind);
    let y = args.get(1).map(|arg| scalar::float(arg, kind));
    let single =
        symbol.ends_with('f') && symbol != "fabs" && symbol != "fabsf" || symbol == "fabsf";
    let name = symbol
        .strip_suffix('f')
        .filter(|_| single)
        .unwrap_or(symbol);
    if single {
        let (x, y) = (x as f32, y.map(|y| y as f32));
        let value = match (name, y) {
            ("sqrt", _) => x.sqrt(),
            ("floor", _) => x.floor(),
            ("ceil", _) => x.ceil(),
            ("round", _) => x.round(),
            ("trunc", _) => x.trunc(),
            ("fabs", _) => x.abs(),
            ("pow", Some(y)) => x.powf(y),
            ("exp", _) => x.exp(),
            ("log", _) => x.ln(),
            ("log2", _) => x.log2(),
            ("log10", _) => x.log10(),
            ("sin", _) => x.sin(),
            ("cos", _) => x.cos(),
            ("tan", _) => x.tan(),
            ("asin", _) => x.asin(),
            ("acos", _) => x.acos(),
            ("atan", _) => x.atan(),
            ("atan2", Some(y)) => x.atan2(y),
            ("hypot", Some(y)) => x.hypot(y),
            _ => return None,
        };
        return Some(f64::from(value));
    }
    Some(match (name, y) {
        ("sqrt", _) => x.sqrt(),
        ("floor", _) => x.floor(),
        ("ceil", _) => x.ceil(),
        ("round", _) => x.round(),
        ("trunc", _) => x.trunc(),
        ("fabs", _) => x.abs(),
        ("pow", Some(y)) => x.powf(y),
        ("exp", _) => x.exp(),
        ("log", _) => x.ln(),
        ("log2", _) => x.log2(),
        ("log10", _) => x.log10(),
        ("sin", _) => x.sin(),
        ("cos", _) => x.cos(),
        ("tan", _) => x.tan(),
        ("asin", _) => x.asin(),
        ("acos", _) => x.acos(),
        ("atan", _) => x.atan(),
        ("atan2", Some(y)) => x.atan2(y),
        ("hypot", Some(y)) => x.hypot(y),
        _ => return None,
    })
}

/// A float's digits in scientific form: the significant digits and the
/// decimal exponent of the first, rounded to `precision` digits after it.
fn scientific(x: f64, precision: usize) -> (Vec<u8>, i32) {
    let text = format!("{x:.precision$e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    (digits, exponent.parse().unwrap_or(0))
}

fn reads_back(digits: &[u8], exponent: i32, x: f64, bits: u8) -> bool {
    let mut text = String::new();
    text.push(digits[0] as char);
    text.push('.');
    text.extend(digits[1..].iter().map(|digit| *digit as char));
    text.push_str(&format!("e{exponent}"));
    if bits == 32 {
        text.parse::<f32>().ok() == Some(x as f32)
    } else {
        text.parse::<f64>().ok() == Some(x)
    }
}

/// Moves the last digit one up (`step` 1) or down (-1), carrying; false
/// when the first digit would change the count of digits.
fn step_digits(digits: &mut [u8], step: i32) -> bool {
    for at in (0..digits.len()).rev() {
        let digit = &mut digits[at];
        if step > 0 && *digit < b'9' {
            *digit += 1;
            return true;
        }
        if step < 0 && *digit > b'0' {
            *digit -= 1;
            return at != 0 || *digit != b'0';
        }
        *digit = if step > 0 { b'0' } else { b'9' };
    }
    false
}

/// `struck_float_text`: the shortest digits that read back as `x` of a
/// float of `bits` bits, plain for an exponent from -5 to 16 and
/// `d.ddde<exponent>` outside (02 §07.06).
pub(super) fn float_text(x: f64, bits: u8) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    let mut text = String::new();
    let mut x = x;
    if x.is_sign_negative() {
        text.push('-');
        x = -x;
    }
    if x.is_infinite() {
        text.push_str("inf");
        return text;
    }
    let (mut digits, mut exponent) = scientific(x, 0);
    for precision in 0..17 {
        (digits, exponent) = scientific(x, precision);
        if reads_back(&digits, exponent, x, bits) {
            break;
        }
        let mut found = None;
        for step in [-1, 1] {
            let mut other = digits.clone();
            if step_digits(&mut other, step) && reads_back(&other, exponent, x, bits) {
                found = Some(other);
                break;
            }
        }
        if let Some(other) = found {
            digits = other;
            break;
        }
    }
    while digits.len() > 1 && digits.last() == Some(&b'0') {
        digits.pop();
    }
    let digit = |at: usize| digits[at] as char;
    if !(-5..17).contains(&exponent) {
        text.push(digit(0));
        text.push('.');
        if digits.len() == 1 {
            text.push('0');
        }
        for at in 1..digits.len() {
            text.push(digit(at));
        }
        text.push_str(&format!("e{exponent}"));
        return text;
    }
    if exponent < 0 {
        text.push_str("0.");
        for _ in 0..(-exponent - 1) {
            text.push('0');
        }
        for at in 0..digits.len() {
            text.push(digit(at));
        }
        return text;
    }
    let whole = (exponent + 1) as usize;
    for at in 0..whole {
        text.push(if at < digits.len() { digit(at) } else { '0' });
    }
    text.push('.');
    if digits.len() <= whole {
        text.push('0');
    }
    for at in whole..digits.len() {
        text.push(digit(at));
    }
    text
}

/// `struck_fixed_text`: `x` with `decimals` digits after the point,
/// rounded half to even from its exact value; zeros past 1074.
pub(super) fn fixed_text(x: f64, decimals: u64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    let exact = decimals.min(1074) as usize;
    let mut text = format!("{x:.exact$}");
    for _ in exact as u64..decimals {
        text.push('0');
    }
    text
}
