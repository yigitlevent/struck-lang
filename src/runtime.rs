//! The interface between compiled code and the C runtime
//! (`runtime/struck_rt.c`): the runtime's source, the codes and kind
//! bytes both sides agree on, and the one symbol lowering and a backend
//! share. It depends on no stage, so lowering, each backend and the
//! build can all read it.

/// The C runtime every native program links.
pub const RUNTIME: &str = include_str!("../compiler/assets/runtime/struck_rt.c");

/// The function `panic` used as a value lowers to (a backend records
/// call sites when a module has it).
pub const PANIC_VALUE: &str = "struck.panic.value";

/// The runtime's thread calls (03 §10.01): start a thread that runs
/// `entry(job)` on a stack of a given size (0 for the default), keeping
/// its handle in a thread block's header, wait for it to end, and count
/// the cores (1 in a harness build, 04 §11.01.06 "Run inputs").
pub const THREAD_START: &str = "struck_thread_start";
pub const THREAD_JOIN: &str = "struck_thread_join";
pub const THREAD_CORES: &str = "struck_thread_cores";
/// The process's arguments and variables, a byte at a time, and its end
/// (02 §07.06.10). A variable's length is -1 when there is none.
pub const ARG_COUNT: &str = "struck_arg_count";
pub const ARG_LENGTH: &str = "struck_arg_length";
pub const ARG_BYTE: &str = "struck_arg_byte";
pub const VAR_LENGTH: &str = "struck_var_length";
pub const VAR_BYTE: &str = "struck_var_byte";
pub const EXIT: &str = "struck_exit";
/// The next 64 bits of entropy (02 §07.06.13): the system's in a
/// standalone program, and the next of a seeded sequence in a harness
/// build (04 §11.01.06 "Run inputs").
pub const ENTROPY: &str = "struck_entropy";
/// The clocks (02 §07.06.20): the monotonic and the system clock in
/// nanoseconds, and a sleep. A harness build reads both clocks from
/// `STRUCK_CLOCK` and returns from a sleep at once (04 §11.01.06 "Run
/// inputs").
pub const CLOCK_MONOTONIC: &str = "struck_clock_monotonic";
pub const CLOCK_SYSTEM: &str = "struck_clock_system";
pub const SLEEP: &str = "struck_sleep";
/// The resolver (02 §07.06.19): a lookup's status, then the addresses it
/// found, a byte at a time. A harness build reads the run's `hosts` from
/// `STRUCK_HOSTS` (04 §11.01.06 "Run inputs").
pub const NET_LOOKUP: &str = "struck_net_lookup";
pub const NET_COUNT: &str = "struck_net_count";
pub const NET_ADDRESS_LENGTH: &str = "struck_net_address_length";
pub const NET_ADDRESS_BYTE: &str = "struck_net_address_byte";
/// The console (02 §07.06.09): standard input a byte at a time, how many
/// bytes the runtime holds, standard output a byte at a time and its
/// flush, and a line of standard error. A harness build writes output and
/// error as entries, apart from what `print` writes.
pub const CONSOLE_READ_BYTE: &str = "struck_console_read_byte";
pub const CONSOLE_BUFFERED: &str = "struck_console_buffered";
pub const CONSOLE_WRITE_BYTE: &str = "struck_console_write_byte";
pub const CONSOLE_FLUSH: &str = "struck_console_flush";
pub const CONSOLE_ERROR: &str = "struck_console_error";
/// Files (02 §07.06.21): by handle, a byte at a time through the C
/// library's buffer; each gives a negative status when it fails, and
/// `struck_file_last_error` the kind of that failure.
pub const FILE_OPEN: &str = "struck_file_open";
pub const FILE_READ_BYTE: &str = "struck_file_read_byte";
pub const FILE_WRITE_BYTE: &str = "struck_file_write_byte";
pub const FILE_SEEK: &str = "struck_file_seek";
pub const FILE_POSITION: &str = "struck_file_position";
pub const FILE_FLUSH: &str = "struck_file_flush";
pub const FILE_SYNC: &str = "struck_file_sync";
pub const FILE_CLOSE: &str = "struck_file_close";
pub const FILE_RENAME: &str = "struck_file_rename";
pub const FILE_REMOVE: &str = "struck_file_remove";
pub const FILE_LAST_ERROR: &str = "struck_file_last_error";
/// `struck_file_system`: the system the program runs on, 0 Linux, 1 macOS,
/// 2 Windows (02 §07.06.23).
pub const FILE_SYSTEM: &str = "struck_file_system";
/// Paths and folders (02 §07.06.23): what a path is, its size and time,
/// folders made, removed and given modes, and the names of a folder, of
/// the working folder or of a real path, kept for the thread and read a
/// byte at a time. A harness build runs in a folder of its own holding
/// the run's `files` (04 §11.01.06 "Run inputs").
pub const FILE_KIND: &str = "struck_file_kind";
pub const FILE_SIZE: &str = "struck_file_size";
pub const FILE_MODIFIED: &str = "struck_file_modified";
pub const FILE_MAKE_FOLDER: &str = "struck_file_make_folder";
pub const FILE_REMOVE_FOLDER: &str = "struck_file_remove_folder";
pub const FILE_SET_PERMISSIONS: &str = "struck_file_set_permissions";
pub const FILE_LIST: &str = "struck_file_list";
pub const FILE_CURRENT: &str = "struck_file_current";
pub const FILE_CANONICAL: &str = "struck_file_canonical";
pub const FILE_NAME_LENGTH: &str = "struck_file_name_length";
pub const FILE_NAME_BYTE: &str = "struck_file_name_byte";
/// Child processes (02 §07.06.24): the next command's program, arguments,
/// variables and folder, one call each, its start, the child's pipes a byte
/// at a time, its wait and its end. A harness build answers a start from
/// the run's `processes`, read from `STRUCK_PROCESSES` (04 §11.01.06 "Run
/// inputs"), and starts none.
pub const PROCESS_BEGIN: &str = "struck_process_begin";
pub const PROCESS_ARGUMENT: &str = "struck_process_argument";
pub const PROCESS_VARIABLE: &str = "struck_process_variable";
pub const PROCESS_FOLDER: &str = "struck_process_folder";
pub const PROCESS_START: &str = "struck_process_start";
pub const PROCESS_PIPE: &str = "struck_process_pipe";
pub const PROCESS_PIPE_READ: &str = "struck_process_pipe_read";
pub const PROCESS_PIPE_BUFFERED: &str = "struck_process_pipe_buffered";
pub const PROCESS_PIPE_WRITE: &str = "struck_process_pipe_write";
pub const PROCESS_PIPE_CLOSE: &str = "struck_process_pipe_close";
pub const PROCESS_PIPE_MOVE: &str = "struck_process_pipe_move";
pub const PROCESS_DRAIN: &str = "struck_process_drain";
pub const PROCESS_WAIT: &str = "struck_process_wait";
pub const PROCESS_KILL: &str = "struck_process_kill";
pub const PROCESS_RELEASE: &str = "struck_process_release";
pub const PROCESS_EXECUTABLE: &str = "struck_process_executable";
/// Writes a float's text (02 §07.06) and gives its length in bytes.
pub const FLOAT_TEXT: &str = "struck_float_text";
/// Writes a float's text with a set number of decimals (02 §07.06.14) and
/// gives its length in bytes.
pub const FIXED_TEXT: &str = "struck_fixed_text";
/// Wait while the `u32` at an address is the expected value (it may
/// return early), and wake up to `count` threads waiting on an address.
pub const WAIT: &str = "struck_wait";
pub const WAKE: &str = "struck_wake";
/// Runs a `parallel for`'s body function over `0..n` on the workers
/// (03 §10.02).
pub const PARALLEL_FOR: &str = "struck_parallel_for";

/// The report hook's code for each abort kind; the runtime names them.
pub const ABORT_OVERFLOW: u32 = 0;
pub const ABORT_DIVIDE_BY_ZERO: u32 = 1;
pub const ABORT_BOUNDS: u32 = 2;
pub const ABORT_PANIC: u32 = 3;
pub const ABORT_UNREACHABLE: u32 = 4;
/// `struck_alloc` reports this one itself, when `malloc` fails.
pub const ABORT_OUT_OF_MEMORY: u32 = 5;
/// A panic whose message the runtime writes: the offset is `index`.
pub const ABORT_BOUNDARY: u32 = 6;
/// A false `assert` (05 §13.08); the program writes its sides first, as
/// [`ENTRY_ASSERT_LEFT`] and [`ENTRY_ASSERT_RIGHT`] entries.
pub const ABORT_ASSERT: u32 = 7;

/// What the runtime's writer starts an entry with: a result or a
/// destroyed value (see `runtime/struck_rt.c`).
pub const ENTRY_RESULT: u8 = b'R';
pub const ENTRY_DROP: u8 = b'D';
/// The kind byte of a `print` message's entry.
pub const ENTRY_PRINT: u8 = b'P';
/// The kind byte of a byte written to standard output (02 §07.06.09).
pub const ENTRY_OUTPUT: u8 = b'O';
/// The kind byte of a line written to standard error (02 §07.06.09).
pub const ENTRY_ERROR: u8 = b'E';
/// The kind bytes of a false `assert`'s two sides (05 §13.08).
pub const ENTRY_ASSERT_LEFT: u8 = b'L';
pub const ENTRY_ASSERT_RIGHT: u8 = b'G';

/// The entries of a program's output, each rendered as the interpreter
/// displays values (see `runtime/struck_rt.c` for the stream). A program
/// stopped partway leaves its last entry unfinished; it is dropped.
pub fn entries(bytes: &[u8]) -> Vec<(u8, String)> {
    let mut entries = Vec::new();
    let mut at = 0;
    let mut current: Option<(u8, String)> = None;
    let number = |at: &mut usize, end: u8| -> u64 {
        let start = *at;
        while *at < bytes.len() && bytes[*at] != end {
            *at += 1;
        }
        let value = std::str::from_utf8(&bytes[start..*at])
            .ok()
            .and_then(|digits| digits.parse().ok())
            .unwrap_or_default();
        *at += 1;
        value
    };
    while at < bytes.len() {
        let byte = bytes[at];
        at += 1;
        match byte {
            2 if at < bytes.len() => {
                current = Some((bytes[at], String::new()));
                at += 1;
            }
            3 => entries.extend(current.take()),
            1 if at < bytes.len() => {
                let kind = bytes[at];
                at += 1;
                let text = match kind {
                    b'd' | b'f' => {
                        let digits = if kind == b'd' { 16 } else { 8 };
                        let end = (at + digits).min(bytes.len());
                        let hex = std::str::from_utf8(&bytes[at..end]).unwrap_or_default();
                        at = end;
                        let bits = u64::from_str_radix(hex, 16).unwrap_or_default();
                        if kind == b'd' {
                            format!("{}", f64::from_bits(bits))
                        } else {
                            format!("{}", f32::from_bits(bits as u32))
                        }
                    }
                    b'c' => {
                        let code = number(&mut at, b';');
                        format!("{:?}", char::from_u32(code as u32).unwrap_or('\u{fffd}'))
                    }
                    // A string, quoted as a value or as written ('b').
                    b's' | b'b' => {
                        let length = number(&mut at, b':') as usize;
                        let end = (at + length).min(bytes.len());
                        let text = String::from_utf8_lossy(&bytes[at..end]).into_owned();
                        at = end;
                        if kind == b's' {
                            format!("{text:?}")
                        } else {
                            text
                        }
                    }
                    _ => String::new(),
                };
                if let Some((_, entry)) = &mut current {
                    entry.push_str(&text);
                }
            }
            _ => {
                if let Some((_, entry)) = &mut current {
                    entry.push(byte as char);
                }
            }
        }
    }
    entries
}
