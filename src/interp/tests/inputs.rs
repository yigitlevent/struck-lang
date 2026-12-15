//! A run's inputs (04 §11.01.06 "Run inputs"): what the `io` operations read
//! in the reference interpreter, and their defaults.

use super::*;
use crate::interp::inputs::{InputError, Inputs, RunInputs};

#[test]
fn accepts_no_lines_by_default_as_end_of_input() {
    let mut inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.read_byte(), None);
}

#[test]
fn accepts_no_files_by_default_as_not_found() {
    let mut inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.open_file("data.txt", 0), -1);
    assert_eq!(inputs.last_file_error(), 1, "not found");
}

/// Reads the whole file `path` through a handle.
fn read_whole(inputs: &mut Inputs, path: &str) -> Option<String> {
    let handle = inputs.open_file(path, 0);
    if handle < 0 {
        return None;
    }
    let bytes: Vec<u8> =
        std::iter::from_fn(|| u8::try_from(inputs.read_file_byte(handle)).ok()).collect();
    inputs.close_file(handle);
    String::from_utf8(bytes).ok()
}

#[test]
fn accepts_no_arguments_and_no_variables_by_default() {
    let inputs = Inputs::new(RunInputs::default());
    assert!(inputs.arguments().is_empty(), "{:?}", inputs.arguments());
    assert_eq!(inputs.variable("HOME"), None);
}

#[test]
fn accepts_a_clock_from_zero_moving_a_microsecond_a_read_by_default() {
    let mut inputs = Inputs::new(RunInputs::default());
    let reads = [inputs.clock(), inputs.clock(), inputs.clock()];
    assert_eq!(reads, [0, 1_000, 2_000]);
}

#[test]
fn accepts_entropy_seed_zero_by_default() {
    let inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.entropy(), 0);
}

// Each entropy read is the next SplitMix64 output from the seed, as the C
// runtime's harness build computes it (04 §11.01.06 "Run inputs").
#[test]
fn accepts_entropy_reads_as_splitmix_outputs_of_the_seed() {
    let mut inputs = Inputs::new(RunInputs::default());
    let reads = [inputs.read_entropy(), inputs.read_entropy()];
    assert_eq!(
        reads,
        [0xE220_A839_7B1D_CDAF, 0x6E78_9E6A_A1B9_65F4],
        "{reads:x?}"
    );
}

#[test]
fn accepts_given_inputs_read_in_order() {
    let given: RunInputs = serde_json::from_value(serde_json::json!({
        "lines": ["4", "quit"],
        "files": { "data/orbits.txt": "mercury 0.39\n" },
        "arguments": ["--fast"],
        "environment": { "HOME": "/home/test" },
        "clock": { "start": 5, "step": 10 },
        "entropy": 7
    }))
    .unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.buffered(), 7, "each line and its newline");
    let stdin: Vec<u8> = std::iter::from_fn(|| inputs.read_byte()).collect();
    assert_eq!(stdin, b"4\nquit\n");
    assert_eq!(
        read_whole(&mut inputs, "data/orbits.txt").as_deref(),
        Some("mercury 0.39\n")
    );
    assert_eq!(inputs.open_file("data", 0), -1, "a folder");
    assert_eq!(inputs.last_file_error(), 4);
    assert_eq!(inputs.arguments(), ["--fast"]);
    assert_eq!(inputs.variable("HOME"), Some("/home/test"));
    assert_eq!([inputs.clock(), inputs.clock()], [5, 15]);
    assert_eq!(inputs.entropy(), 7);
}

// A file written during a run goes into the same map: a later read sees
// it, and the run lists it as changed.
#[test]
fn accepts_a_written_file_read_back_and_listed_as_changed() {
    let given: RunInputs =
        serde_json::from_value(serde_json::json!({ "files": { "kept.txt": "same" } })).unwrap();
    let mut inputs = Inputs::new(given);
    let handle = inputs.open_file("out.txt", 1);
    for byte in b"done" {
        assert_eq!(inputs.write_file_byte(handle, *byte), 0);
    }
    assert_eq!(inputs.close_file(handle), 0);
    let kept = inputs.open_file("kept.txt", 2);
    inputs.close_file(kept);
    assert_eq!(read_whole(&mut inputs, "out.txt").as_deref(), Some("done"));
    assert_eq!(
        inputs.changed_files(),
        [("out.txt".to_owned(), "done".to_owned())],
        "a file opened but left as it was is not changed"
    );
}

/// The names the last listing kept, as text.
fn kept_names(inputs: &Inputs) -> Vec<String> {
    inputs
        .names()
        .iter()
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}

// A folder is a path a file is below, or one the run made: it lists its
// names sorted by bytes, and a path under `/run` is the relative one.
#[test]
fn accepts_folders_listed_sorted_and_reached_through_the_working_folder() {
    let given: RunInputs = serde_json::from_value(
        serde_json::json!({ "files": { "tree/b.txt": "b", "tree/a/c.txt": "c" } }),
    )
    .unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.make_folder("tree/z"), 0);
    assert_eq!(inputs.list_folder("/run/tree/./a/.."), 3);
    assert_eq!(kept_names(&inputs), ["a", "b.txt", "z"]);
    assert_eq!(inputs.path_kind("tree/a", true), 2);
    assert_eq!(inputs.path_kind("tree/b.txt", false), 1);
    assert_eq!(inputs.path_kind("/elsewhere/tree", true), -1);
    assert_eq!(inputs.last_file_error(), 1, "outside `/run` is not found");
    assert_eq!(inputs.list_folder("tree/b.txt"), -1);
    assert_eq!(inputs.make_folder("tree/z"), -1);
    assert_eq!(inputs.last_file_error(), 3, "already exists");
    assert_eq!(inputs.make_folder("tree/missing/deeper"), -1);
    assert_eq!(inputs.last_file_error(), 1, "no parent");
}

// A folder with something in it can't be removed: `Directory.remove`
// empties it first; a folder stays when its files are removed.
#[test]
fn accepts_a_folder_removed_only_when_empty_and_kept_when_its_files_go() {
    let given: RunInputs =
        serde_json::from_value(serde_json::json!({ "files": { "tree/b.txt": "b" } })).unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.remove_folder("tree"), -1);
    assert_eq!(inputs.last_file_error(), 1039, "not empty");
    assert_eq!(inputs.remove_file("tree"), -1);
    assert_eq!(inputs.last_file_error(), 4, "a folder");
    assert_eq!(inputs.remove_file("tree/b.txt"), 0);
    assert_eq!(inputs.path_kind("tree", true), 2);
    assert_eq!(inputs.remove_folder("tree"), 0);
    assert_eq!(inputs.path_kind("tree", true), -1);
}

#[test]
fn accepts_the_working_folder_and_real_paths_below_run() {
    let given: RunInputs =
        serde_json::from_value(serde_json::json!({ "files": { "tree/b.txt": "b" } })).unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.current_folder(), 1);
    assert_eq!(kept_names(&inputs), ["/run"]);
    assert_eq!(inputs.canonical_path("tree/../tree/b.txt"), 1);
    assert_eq!(kept_names(&inputs), ["/run/tree/b.txt"]);
    assert_eq!(inputs.canonical_path("tree/nothing"), -1);
    assert_eq!(inputs.last_file_error(), 1);
    assert_eq!(inputs.canonical_path(""), -1, "the empty path is not found");
}

// A file's time is the clock's start until the run writes it, then what
// the clock's next reading would be, taken without reading it.
#[test]
fn accepts_modification_times_from_the_clock_without_reading_it() {
    let given: RunInputs = serde_json::from_value(serde_json::json!({
        "files": { "old.txt": "x" },
        "clock": { "start": 5000, "step": 100 }
    }))
    .unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.file_modified("old.txt"), 5000);
    assert_eq!(inputs.clock(), 5000);
    assert_eq!(inputs.clock(), 5100);
    let handle = inputs.open_file("new.txt", 1);
    inputs.close_file(handle);
    assert_eq!(inputs.file_modified("new.txt"), 5200);
    assert_eq!(inputs.clock(), 5200, "the reading was not taken");
    assert_eq!(inputs.file_modified("nothing"), i64::MIN);
    assert_eq!(inputs.rename_file("new.txt", "moved.txt"), 0);
    assert_eq!(inputs.file_modified("moved.txt"), 5200);
}

#[test]
fn accepts_sizes_and_modes_of_files_and_refuses_a_folder_size() {
    let given: RunInputs =
        serde_json::from_value(serde_json::json!({ "files": { "tree/b.txt": "four" } })).unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.file_size("tree/b.txt"), 4);
    assert_eq!(inputs.file_size("tree"), -1);
    assert_eq!(inputs.last_file_error(), 4, "a folder");
    assert_eq!(inputs.set_permissions("tree/b.txt"), 0);
    assert_eq!(inputs.set_permissions("nothing"), -1);
}

#[test]
fn rejects_an_unknown_field_in_run_inputs() {
    let parsed = serde_json::from_value::<RunInputs>(serde_json::json!({ "stdin": ["x"] }));
    let error = parsed
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(error.contains("unknown field `stdin`"), "{error:?}");
}

// Every run uses the inputs it is given, and a run without them the
// defaults: `main` runs the same either way when it reads nothing.
#[test]
fn accepts_a_run_given_inputs() {
    let project = TempProject::with_source("interp-inputs", "let main(): i32 { return 3; }");
    let loaded = load_project(project.path()).unwrap();
    let run = on_large_stack(move || {
        let checked = check_project(loaded);
        let given = RunInputs {
            lines: vec!["1".to_owned()],
            ..RunInputs::default()
        };
        run_with_inputs(&checked, "main", Limits::default(), &given)
    });
    assert_eq!(run.outcome, Outcome::Returned("3".to_owned()));
    assert!(run.changed_files.is_empty(), "{:?}", run.changed_files);
}

#[test]
fn accepts_no_hosts_by_default_as_not_found() {
    let inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.lookup("example.test"), Err(InputError::NotFound));
}

// A name's addresses come in the order the `hosts` input lists them, each
// as its bytes: 4 for v4, 16 for v6 (04 §11.01.06 "Run inputs").
#[test]
fn accepts_a_host_from_the_hosts_input_in_its_order() {
    let given: RunInputs =
        serde_json::from_str(r#"{ "hosts": { "example.test": ["192.0.2.1", "::1"] } }"#)
            .expect("inputs");
    let inputs = Inputs::new(given);
    let mut loopback = vec![0u8; 16];
    loopback[15] = 1;
    assert_eq!(
        inputs.lookup("example.test"),
        Ok(vec![vec![192, 0, 2, 1], loopback])
    );
}

// A folder is renamed with what it holds, as `rename` does on disk; a
// folder can't take the place of a file or of a folder that isn't empty.
#[test]
fn accepts_a_folder_renamed_with_what_it_holds() {
    let given: RunInputs = serde_json::from_value(serde_json::json!({
        "files": { "tree/a/x.txt": "x", "tree/b.txt": "b", "full/y.txt": "y" }
    }))
    .unwrap();
    let mut inputs = Inputs::new(given);
    assert_eq!(inputs.make_folder("tree/empty"), 0);
    assert_eq!(inputs.rename_file("tree", "full/y.txt"), -1);
    assert_eq!(inputs.last_file_error(), 1, "a folder over a file");
    assert_eq!(inputs.rename_file("tree", "full"), -1);
    assert_eq!(
        inputs.last_file_error(),
        1039,
        "over a folder that isn't empty"
    );
    assert_eq!(inputs.rename_file("tree", "tree/a/inside"), -1);
    assert_eq!(inputs.last_file_error(), 1022, "into itself");
    assert_eq!(inputs.rename_file("tree", "moved"), 0);
    assert_eq!(inputs.path_kind("tree", true), -1);
    assert_eq!(inputs.path_kind("moved/a", true), 2);
    assert_eq!(inputs.path_kind("moved/a/x.txt", true), 1);
    assert_eq!(inputs.path_kind("moved/empty", true), 2);
    assert_eq!(inputs.list_folder("moved"), 3);
    assert_eq!(kept_names(&inputs), ["a", "b.txt", "empty"]);
}

/// Starts the command `program` with `arguments` the way the runtime's
/// calls do, and gives the child's id.
fn start_child(inputs: &mut Inputs, program: &str, arguments: &[&str], piped: bool) -> i64 {
    inputs.process_begin(program);
    for argument in arguments {
        inputs.process_argument(argument);
    }
    inputs.process_start(piped)
}

/// Everything a scripted pipe holds.
fn read_pipe(inputs: &mut Inputs, handle: i64) -> String {
    let bytes: Vec<u8> =
        std::iter::from_fn(|| u8::try_from(inputs.pipe_read(handle)).ok()).collect();
    String::from_utf8(bytes).expect("text")
}

#[test]
fn accepts_no_processes_by_default_as_not_found() {
    let mut inputs = Inputs::new(RunInputs::default());
    assert_eq!(start_child(&mut inputs, "echo", &["hi"], true), -1);
    assert_eq!(inputs.last_file_error(), 1, "not found");
}

// A start takes the first unused entry with its program and arguments, and
// gives its output, its error and how it ends (04 §11.01.06 "Run inputs").
#[test]
fn accepts_a_scripted_program_started_with_its_output_error_and_exit() {
    let given: RunInputs = serde_json::from_str(
        r#"{ "processes": [
            { "program": "echo", "arguments": ["hi"], "stdout": "hi\n", "stderr": "warn\n", "exit": 3 }
        ] }"#,
    )
    .expect("inputs");
    let mut inputs = Inputs::new(given);
    let child = start_child(&mut inputs, "echo", &["hi"], true);
    assert!(child >= 0, "{child}");
    let (output, errors) = (inputs.process_pipe(child, 1), inputs.process_pipe(child, 2));
    assert_eq!(read_pipe(&mut inputs, output), "hi\n");
    assert_eq!(read_pipe(&mut inputs, errors), "warn\n");
    assert_eq!(inputs.pipe_read(output), -1, "the end");
    assert_eq!(inputs.process_wait(child), 3);
}

#[test]
fn accepts_a_signal_that_ends_a_scripted_program_as_minus_one_less() {
    let given: RunInputs = serde_json::from_str(
        r#"{ "processes": [{ "program": "sleep", "arguments": ["10"], "signal": 9 }] }"#,
    )
    .expect("inputs");
    let mut inputs = Inputs::new(given);
    let child = start_child(&mut inputs, "sleep", &["10"], false);
    assert_eq!(
        inputs.process_pipe(child, 1),
        -1,
        "a start with the console has no pipes"
    );
    assert_eq!(inputs.process_kill(child), 0, "a kill changes nothing");
    assert_eq!(inputs.process_wait(child), -10);
}

// Entries are taken in order: two starts of the same program and arguments
// take two entries, and a third finds none.
#[test]
fn accepts_each_scripted_entry_taken_once_in_order() {
    let given: RunInputs = serde_json::from_str(
        r#"{ "processes": [
            { "program": "echo", "arguments": ["a"], "stdout": "first" },
            { "program": "echo", "arguments": ["b"], "stdout": "other" },
            { "program": "echo", "arguments": ["a"], "stdout": "second" }
        ] }"#,
    )
    .expect("inputs");
    let mut inputs = Inputs::new(given);
    let first = start_child(&mut inputs, "echo", &["a"], true);
    let second = start_child(&mut inputs, "echo", &["a"], true);
    assert_eq!(start_child(&mut inputs, "echo", &["a"], true), -1);
    assert_eq!(
        start_child(&mut inputs, "echo", &[], true),
        -1,
        "other arguments"
    );
    let (one, two) = (
        inputs.process_pipe(first, 1),
        inputs.process_pipe(second, 1),
    );
    assert_eq!(read_pipe(&mut inputs, one), "first");
    assert_eq!(read_pipe(&mut inputs, two), "second");
}

// What the program writes to a scripted child's input is dropped, and the
// output can't be written to.
#[test]
fn accepts_bytes_written_to_a_scripted_input_dropped() {
    let given: RunInputs =
        serde_json::from_str(r#"{ "processes": [{ "program": "cat" }] }"#).expect("inputs");
    let mut inputs = Inputs::new(given);
    let child = start_child(&mut inputs, "cat", &[], true);
    let (input, output) = (inputs.process_pipe(child, 0), inputs.process_pipe(child, 1));
    assert_eq!(inputs.pipe_write(input), 0);
    assert_eq!(inputs.pipe_read(input), -2, "an input can't be read");
    assert_eq!(inputs.pipe_write(output), -1, "an output can't be written");
    assert_eq!(inputs.pipe_close(input), 0);
    assert_eq!(inputs.pipe_read(output), -1, "no output");
    assert_eq!(inputs.process_wait(child), 0);
    assert_eq!(inputs.process_wait(child), -1, "a child is waited for once");
}

#[test]
fn accepts_the_programs_own_path_below_run() {
    let mut inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.executable("orbits"), 1);
    assert_eq!(kept_names(&inputs), ["/run/orbits"]);
}

#[test]
fn rejects_an_unknown_field_in_a_scripted_process() {
    let parsed = serde_json::from_value::<RunInputs>(
        serde_json::json!({ "processes": [{ "program": "echo", "output": "x" }] }),
    );
    let error = parsed
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(error.contains("unknown field `output`"), "{error:?}");
}
