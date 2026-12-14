//! Threads in the interpreter, which runs each one to its end when it is
//! spawned (03 §10.01).

use super::*;

#[test]
fn rejects_a_lock_another_thread_holds_as_an_interpreter_fault() {
    let run = run_main(
        "type Count = { v: i64; }",
        "let main(): i64 {\
           let m = Mutex.new(Count { v: 0; });\
           let g = m.lock();\
           Thread.scope((s) => {\
             s.spawn(() => { let mut h = m.lock(); h.v = 1; });\
           });\
           return g.v;\
         }",
    );
    match &run.outcome {
        Outcome::Fault(what) => assert!(what.contains("another thread holds"), "{what:?}"),
        other => panic!("expected the interpreter fault, got {other:?}"),
    }
}

#[test]
fn accepts_a_parallel_for_run_last_to_first() {
    let project = TempProject::with_source(
        "interp",
        "let say(i: usize) {\
           if (i == 0) { print(\"0\"); }\
           if (i == 1) { print(\"1\"); }\
           if (i == 2) { print(\"2\"); }\
         }\
         let main(): i64 {\
           parallel for (let i in 0..3) { say(i); }\
           let mut v: Vec<usize> = Vec.new();\
           Vec.push(mut v, 1);\
           Vec.push(mut v, 2);\
           parallel for (let x in Slice.sequence(v)) { let y: usize = x; say(y); }\
           return 0;\
         }",
    );
    let forward = run_project_with(&project, Limits::default());
    assert_eq!(forward.printed, ["0", "1", "2", "1", "2"], "{forward:?}");
    let reversed = run_project_with(
        &project,
        Limits {
            reverse_parallel: true,
            ..Limits::default()
        },
    );
    assert_eq!(reversed.printed, ["2", "1", "0", "2", "1"], "{reversed:?}");
    assert_eq!(
        format!("{:?}", forward.outcome),
        format!("{:?}", reversed.outcome)
    );
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    #[test]
    fn accepts_only_parallel_bodies_whose_result_is_the_same_in_reverse() {
        // Random bodies over two small collections and a scalar: each one the
        // iteration rule accepts gives the same memory run first to last and
        // last to first (03 §10.02).
        const STATEMENTS: [&str; 10] = [
            "a[i] = b[i] + 1;",
            "a[i] = a[i] * 2;",
            "a[i + 1] = 3;",
            "b[i] = a[i + 1];",
            "t = t + 1;",
            "let x = a[i]; b[i] = x + 1;",
            "a[i] = b[i + 1];",
            "let y = b[0]; a[i] = y + a[i];",
            "b[i] = t;",
            "let z = a[i + 1] - b[i + 1];",
        ];
        let mut seed: u64 = 0x5eed;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % bound
        };
        let bodies: Vec<String> = (0..60)
            .map(|_| {
                let count = 1 + next(3);
                // Each in its own block, so two `let x` don't shadow each other.
                (0..count)
                    .map(|_| format!("if (i < 9) {{ {} }}", STATEMENTS[next(STATEMENTS.len())]))
                    .collect()
            })
            .collect();
        // Each body gives whether the iteration rule accepted it.
        let outcomes = crate::test_support::for_each_fixture(
            &bodies,
            |body| body.clone(),
            |body| {
                let source = format!(
                    "let main(): i64 {{\
                       let mut a: Vec<i64> = Vec.new();\
                       let mut b: Vec<i64> = Vec.new();\
                       let mut k: i64 = 0;\
                       while (k < 4) {{ Vec.push(mut a, k + 1); Vec.push(mut b, 10 * k + 5); k = k + 1; }}\
                       let mut t: i64 = 7;\
                       parallel for (let i in 0..3) {{ {body} }}\
                       return t * 100000000 + a[0] * 1000000 + a[1] * 100000 + a[2] * 10000 + a[3] * 1000 + b[0] * 100 + b[1] * 10 + b[2] + b[3];\
                     }}"
                );
                let diagnostics = crate::driver::test_helpers::check_source("", &source);
                if !diagnostics.is_empty() {
                    assert!(
                        diagnostics
                            .iter()
                            .all(|d| d.code == "O0020" || d.code == "O0021"),
                        "only the iteration rule rejects: {diagnostics:?}"
                    );
                    return false;
                }
                let project = TempProject::with_source("interp", &source);
                let forward = run_project_with(&project, Limits::default());
                let reversed = run_project_with(
                    &project,
                    Limits {
                        reverse_parallel: true,
                        ..Limits::default()
                    },
                );
                assert!(
                    matches!(forward.outcome, Outcome::Returned(_)),
                    "{forward:?}"
                );
                assert_eq!(forward.outcome, reversed.outcome);
                true
            },
        );
        let accepted = outcomes.iter().filter(|&&accepted| accepted).count();
        let rejected = outcomes.len() - accepted;
        assert!(
            accepted >= 10 && rejected >= 10,
            "{accepted} accepted, {rejected} rejected"
        );
    }
}
