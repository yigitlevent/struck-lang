//! A run's inputs (04 §11.01.06 "Run inputs"): what the `io` operations read
//! in the reference interpreter, and their defaults.

use super::*;
use crate::interp::inputs::{InputError, Inputs, RunInputs};

#[test]
fn accepts_no_lines_by_default_as_end_of_input() {
    let mut inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.read_line(), Err(InputError::EndOfInput));
}

#[test]
fn accepts_no_files_by_default_as_not_found() {
    let inputs = Inputs::new(RunInputs::default());
    assert_eq!(inputs.read_file("data.txt"), Err(InputError::NotFound));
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
    assert_eq!(inputs.read_line(), Ok("4".to_owned()));
    assert_eq!(inputs.read_line(), Ok("quit".to_owned()));
    assert_eq!(inputs.read_line(), Err(InputError::EndOfInput));
    assert_eq!(
        inputs.read_file("data/orbits.txt"),
        Ok("mercury 0.39\n".to_owned())
    );
    assert_eq!(inputs.arguments(), ["--fast"]);
    assert_eq!(inputs.variable("HOME"), Some("/home/test"));
    assert_eq!([inputs.clock(), inputs.clock()], [5, 15]);
    assert_eq!(inputs.entropy(), 7);
}

// A file written during a run goes into the same map: a later read sees
// it, and the run lists it as changed.
#[test]
fn accepts_a_written_file_read_back_and_listed_as_changed() {
    let mut inputs = Inputs::new(RunInputs::default());
    inputs.write_file("out.txt", "done");
    assert_eq!(inputs.read_file("out.txt"), Ok("done".to_owned()));
    assert_eq!(
        inputs.changed_files(),
        [("out.txt".to_owned(), "done".to_owned())]
    );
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
