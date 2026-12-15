//! Threads (03 §10.01), run in the interpreter and natively.

use super::*;

#[test]
fn accepts_a_spawned_thread_and_its_joined_result() {
    returns(
        "let main(): i64 {\
           let n: i64 = 20;\
           let h = Thread.spawn(move () => { return n * 2 + 1; });\
           let k = Thread.spawn(move () => { let mut total: i64 = 0; for (let mut i: i64 = 0; i < 100; i = i + 1) { total = total + i; } return total; });\
           return JoinHandle.join(move h) * 10000 + JoinHandle.join(move k);\
         }",
        "414950",
    );
}

#[test]
fn accepts_a_thread_that_owns_a_vec_and_gives_it_back() {
    returns(
        "let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           let h = Thread.spawn(move () => { let mut w = v; Vec.push(mut w, 2); return w; });\
           let back = JoinHandle.join(move h);\
           return Vec.len(back);\
         }",
        "2",
    );
}

// A lambda given to a `move` parameter that reaches `Thread.spawn` through
// two functions moves its captures (03 §09.02 "Closures that leave their
// scope").
#[test]
fn accepts_a_lambda_spawned_through_two_functions_natively() {
    returns(
        "let start<F: Send + Fn() -> usize>(move f: F): JoinHandle<usize> { return Thread.spawn(move f); }\
         let launch<F: Send + Fn() -> usize>(move f: F): JoinHandle<usize> { return start(move f); }\
         let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           Vec.push(mut v, 2);\
           let h = launch(() => { return Vec.len(v); });\
           return JoinHandle.join(move h);\
         }",
        "2",
    );
}

#[test]
fn accepts_one_abort_report_when_two_threads_abort() {
    aborts(
        // Both threads overflow at one place, so whichever aborts first,
        // the one report reads the same.
        "@effects(panic) let boom(): i32 { let big: i32 = 2147483647; let one: i32 = 1; return big + one; }\
         @effects(alloc, block) let main(): i32 {\
           let h = Thread.spawn(move () => { return boom(); });\
           let k = Thread.spawn(move () => { return boom(); });\
           return JoinHandle.join(move h) + JoinHandle.join(move k);\
         }",
        "overflow at src/main.sr:1:87",
    );
}

#[test]
fn accepts_the_same_interpreter_run_twice() {
    // Two threads add to one counter; the interpreter runs each thread to
    // its end when it is spawned, so their additions come in one order.
    let project = TempProject::with_source(
        "native",
        "let main(): i32 {\
           let counter = Arc.new(AtomicI32.new(0));\
           let a = counter.clone();\
           let b = counter.clone();\
           let h = Thread.spawn(move () => { let mut i = 0; while (i < 50) { let old = a.fetchAdd(1); i = i + 1; } return 0; });\
           let k = Thread.spawn(move () => { let mut i = 0; while (i < 50) { let old = b.fetchAdd(2); i = i + 1; } return 0; });\
           let done = JoinHandle.join(move h) + JoinHandle.join(move k);\
           return counter.load() + done;\
         }",
    );
    let loaded = load_project(project.path()).unwrap();
    let runs = on_large_stack(move || {
        let checked = check_project(loaded);
        let first = run_with(&checked, "main", Limits::default());
        let second = run_with(&checked, "main", Limits::default());
        (
            format!("{:?}", first.outcome),
            format!("{:?}", second.outcome),
        )
    });
    assert_eq!(runs.0, runs.1, "{runs:?}");
    assert!(runs.0.contains("150"), "{runs:?}");
    if let Some((did, _)) = compare_within(&project, None) {
        assert_eq!(did, Did::Returned("150".to_owned()), "{did:?}");
    }
}

/// The programs above that return, built with the thread sanitizer and
/// run: none has a data race, in the program or the runtime.
#[test]
fn accepts_thread_programs_without_data_races() {
    if !clang_available() || !thread_sanitizer_available() {
        eprintln!("skipping: clang has no thread sanitizer here");
        return;
    }
    let programs = [
        "let main(): i64 {\
           let h = Thread.spawn(move () => { let n: i64 = 41; return n; });\
           return JoinHandle.join(move h);\
         }",
        "let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           let h = Thread.spawn(move () => { let mut w = v; Vec.push(mut w, 2); return w; });\
           let k = Thread.spawn(move () => { let mut x: Vec<i32> = Vec.new(); Vec.push(mut x, 3); return x; });\
           let a = JoinHandle.join(move h); let b = JoinHandle.join(move k); return Vec.len(a) + Vec.len(b);\
         }",
        "let main(): i32 {\
           let counter = Arc.new(AtomicI32.new(0));\
           let a = counter.clone();\
           let b = counter.clone();\
           let h = Thread.spawn(move () => { let mut i = 0; while (i < 500) { let old = a.fetchAdd(1); i = i + 1; } return 0; });\
           let k = Thread.spawn(move () => { let mut i = 0; while (i < 500) { let old = b.fetchAdd(2); i = i + 1; } return 0; });\
           let done = JoinHandle.join(move h) + JoinHandle.join(move k);\
           return counter.load() + done;\
         }",
        "let main(): i64 {\
           let zero: i64 = 0;\
           let m = Mutex.new(zero);\
           Thread.scope((s) => {\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); *g = *g + 1; i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); *g = *g + 1; i = i + 1; } });\
           });\
           let g = m.lock();\
           return *g;\
         }",
        "let main(): i64 {\
           let start: i64 = 5;\
           let l = RwLock.new(start);\
           let seen = AtomicI64.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let mut i: i64 = 0; while (i < 200) { let r = l.read(); let old = seen.fetchAdd(*r); i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 200) { let mut w = l.write(); *w = *w + 1; i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 200) { let r = l.read(); let old = seen.fetchAdd(*r); i = i + 1; } });\
           });\
           let r = l.read();\
           return *r;\
         }",
        "let main(): i64 {\
           let mut out: Vec<i64> = Vec.new();\
           let mut k = 0;\
           while (k < 4096) { Vec.push(mut out, 1); k = k + 1; }\
           let step: i64 = 2;\
           parallel for (let i in 0..4096) { out[i] = out[i] + step; }\
           parallel for (let c in Slice.chunksMut(mut out, 100)) { c[0] = 0; }\
           parallel for (let i in 0..4096) { out[i] = out[i] * 2; }\
           return out[1];\
         }",
    ];
    for source in programs {
        let project = TempProject::with_source("native-tsan", source);
        let loaded = load_project(project.path()).unwrap();
        let exe = project.path().join("program");
        let built = on_large_stack({
            let exe = exe.clone();
            move || {
                let checked = check_project(loaded);
                crate::native::build_for(
                    &checked,
                    Some("main"),
                    &BuildOptions {
                        thread_sanitizer: true,
                        ..BuildOptions::default()
                    },
                    &exe,
                )
            }
        });
        built.unwrap_or_else(|error| panic!("the program builds: {error}"));
        let output = std::process::Command::new(&exe).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && !stderr.contains("ThreadSanitizer"),
            "a clean run of {source}: {stderr}"
        );
    }
}

/// Whether clang here builds and runs a program with the thread sanitizer.
fn thread_sanitizer_available() -> bool {
    let dir = TempProject::with_source("tsan-probe", "");
    let (source, exe) = (dir.path().join("probe.c"), dir.path().join("probe"));
    std::fs::write(&source, "int main(void) { return 0; }\n").unwrap();
    let built = std::process::Command::new("clang")
        .args(["-fsanitize=thread", "-o"])
        .arg(&exe)
        .arg(&source)
        .output()
        .is_ok_and(|output| output.status.success());
    built
        && std::process::Command::new(&exe)
            .output()
            .is_ok_and(|output| output.status.success())
}

#[test]
fn accepts_two_scoped_threads_that_read_one_local() {
    returns(
        "let main(): i64 {\
           let n: i64 = 20;\
           let a = AtomicI64.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let old = a.fetchAdd(n); });\
             s.spawn(() => { let old = a.fetchAdd(n + 1); });\
           });\
           return a.load();\
         }",
        "41",
    );
}

#[test]
fn accepts_scoped_threads_that_write_the_two_halves_of_a_split_slice() {
    returns(
        "let main(): i64 {\
           let mut v: Vec<i64> = Vec.new();\
           Vec.push(mut v, 1);\
           Vec.push(mut v, 2);\
           let (lo, hi) = Slice.splitAtMut(mut v, 1);\
           Thread.scope((s) => {\
             s.spawn(() => { lo[0] = 10; });\
             s.spawn(() => { hi[0] = 20; });\
           });\
           return v[0] + v[1];\
         }",
        "30",
    );
}

#[test]
fn accepts_a_local_used_again_after_the_scope() {
    returns(
        "let main(): usize {\
           let mut v: Vec<i64> = Vec.new();\
           Vec.push(mut v, 1);\
           let a = AtomicUsize.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let old = a.fetchAdd(Vec.len(v)); });\
           });\
           Vec.push(mut v, 2);\
           return Vec.len(v) + a.load();\
         }",
        "3",
    );
}

#[test]
fn accepts_a_counter_behind_a_mutex_from_four_threads() {
    returns_project(
        "type Count = { v: i64; }",
        "let main(): i64 {\
           let m = Mutex.new(Count { v: 0; });\
           Thread.scope((s) => {\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); g.v = g.v + 1; i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); g.v = g.v + 1; i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); g.v = g.v + 1; i = i + 1; } });\
             s.spawn(() => { let mut i: i64 = 0; while (i < 1000) { let mut g = m.lock(); g.v = g.v + 1; i = i + 1; } });\
           });\
           let g = m.lock();\
           return g.v;\
         }",
        "4000",
    );
}

#[test]
fn accepts_try_lock_as_none_while_the_lock_is_held() {
    returns(
        "let main(): i64 {\
           let one: i64 = 1;\
           let m = Mutex.new(one);\
           let mut found: i64 = 0;\
           if (found == 0) {\
             let g = m.lock();\
             let t = m.tryLock();\
             if (Option.isNone(t)) { found = found + 10; }\
           }\
           let t = m.tryLock();\
           if (Option.isSome(t)) { found = found + 1; }\
           return found;\
         }",
        "11",
    );
}

#[test]
fn accepts_many_readers_and_one_writer() {
    returns_project(
        "type Count = { v: i64; }",
        "let main(): i64 {\
           let l = RwLock.new(Count { v: 5; });\
           let seen = AtomicI64.new(0);\
           Thread.scope((s) => {\
             s.spawn(() => { let r = l.read(); let old = seen.fetchAdd(r.v); });\
             s.spawn(() => { let r = l.read(); let old = seen.fetchAdd(r.v); });\
             s.spawn(() => { let mut w = l.write(); w.v = w.v + 0; });\
             s.spawn(() => { let r = l.read(); let old = seen.fetchAdd(r.v); });\
           });\
           let a = l.read();\
           let b = l.read();\
           let t = l.tryWrite();\
           let more = Option.isNone(t);\
           if (more) { return seen.load() + a.v + b.v; }\
           return 0;\
         }",
        "25",
    );
}

/// A thread started with a stack size runs recursion that would overflow
/// the platform's default stack (03 §10.01.04). The run is native only:
/// the interpreter keeps its own depth limit.
#[test]
fn accepts_recursion_past_the_default_stack_in_a_thread_with_a_larger_one() {
    if !crate::native::clang_available() {
        return;
    }
    // Each call keeps 1 KiB of locals, so 20,000 calls need about 20 MiB,
    // past Linux's 8 MiB default.
    let project = TempProject::with_source(
        "native-stack-size",
        "let deep(n: usize): usize {\
           let mut a: Array<usize, 128> = Array.filled(0);\
           a[n % 128] = 1;\
           if (n == 0) { return a[0]; }\
           return a[n % 128] + deep(n - 1);\
         }\
         let main(): usize {\
           let h = Thread.spawnWithStack(move () => { return deep(20000); }, 64 * 1024 * 1024);\
           return JoinHandle.join(move h);\
         }",
    );
    let loaded = load_project(project.path()).unwrap();
    let returned = on_large_stack(move || {
        let checked = check_project(loaded);
        let native = crate::native::build_and_run(&checked, "main", "-O0", None).unwrap();
        Did::of_native(&native)
    });
    assert_eq!(
        returned,
        Some(Did::Returned("20001".to_owned())),
        "the thread's stack holds every call {returned:?}"
    );
}

/// `Thread.coreCount()` is 1 in the interpreter and in a harness build,
/// so a run is the same on every machine (04 §11.01.06 "Run inputs").
#[test]
fn accepts_one_core_in_a_harness_run() {
    returns("let main(): usize { return Thread.coreCount(); }", "1");
}

/// A scoped thread with a stack size borrows from the scope's caller.
#[test]
fn accepts_a_scoped_thread_with_a_stack_size() {
    returns(
        "let main(): i64 {\
           let n: i64 = 20;\
           let a = AtomicI64.new(0);\
           Thread.scope((s) => {\
             s.spawnWithStack(() => { let old = a.fetchAdd(n); }, 1024 * 1024);\
             s.spawn(() => { let old = a.fetchAdd(n + 1); });\
           });\
           return a.load();\
         }",
        "41",
    );
}

/// Recursion past a stack's end is reported as an abort (03 §09.05), on
/// the main thread and on a spawned one, at both optimization levels.
#[test]
fn rejects_recursion_past_the_stack_with_a_stack_overflow_report() {
    if !crate::native::clang_available() {
        return;
    }
    let deep = "let deep(n: usize): usize {\
                  let mut a: Array<usize, 128> = Array.filled(0);\
                  a[n % 128] = n;\
                  if (n == 0) { return a[0]; }\
                  return a[(n * 7) % 128] + deep(n - 1);\
                }";
    let mains = [
        "let main(): usize { return deep(1_000_000_000); }",
        "let main(): usize {\
           let h = Thread.spawn(move () => { return deep(1_000_000_000); });\
           return JoinHandle.join(move h);\
         }",
    ];
    for main in mains {
        let project = TempProject::with_source("native-stack-overflow", &format!("{deep}{main}"));
        let loaded = load_project(project.path()).unwrap();
        let runs = on_large_stack(move || {
            let checked = check_project(loaded);
            ["-O0", "-O2"]
                .map(|level| crate::native::build_and_run(&checked, "main", level, None).unwrap())
        });
        for run in runs {
            assert_eq!(
                run.report()
                    .map(|report| report.lines().next().unwrap_or("")),
                Some("stack overflow"),
                "{main}: {run:?}"
            );
        }
    }
}
