use super::*;

#[test]
fn accepts_closures_and_their_environments_natively() {
    logs(
        "",
        "let apply<F: Fn(i32) -> i32>(move f: F, x: i32): i32 { return f(x); }\
         let twice<T: Copy>(x: T): (T, T) { let pair = () => { return (x, x); }; return pair(); }\
         let main(): i32 {\
           let base = 10;\
           let add = (n: i32) => { return n + base; };\
           let mut total = 0;\
           let bump = (n: i32) => { total += n; };\
           bump(2);\
           bump(3);\
           let g = Guard { id: 7; };\
           let owns = move (n: i32) => { return g.id + n; };\
           let (a, b) = twice(4);\
           return add(1) + apply(move add, 2) + total + owns(1) + apply((n: i32) => { return n * 3; }, 3) + a + b;\
         }",
        "53",
        &["Guard { id: 7 }"],
    );
}

#[test]
fn accepts_a_tuple_typed_lambda_parameter_and_destructuring_an_owned_for_element_natively() {
    logs(
        "",
        "let main(): i32 {\
           let first = (move p: (Guard, i32)) => { let (g, k) = p; return g.id * 10 + k; };\
           let mut q: Vec<(Guard, i32)> = Vec.new();\
           Vec.push(mut q, (Guard { id: 1; }, 2)); Vec.push(mut q, (Guard { id: 3; }, 4));\
           let mut total = first((Guard { id: 5; }, 6));\
           for (let p in Vec.drain(mut q)) { let (g, k) = p; total = total * 100 + g.id * 10 + k; }\
           return total;\
         }",
        "561234",
        &["Guard { id: 5 }", "Guard { id: 1 }", "Guard { id: 3 }"],
    );
}

#[test]
fn accepts_a_borrowed_lambda_as_a_dyn_fn_natively() {
    returns_project(
        "",
        "let apply(f: dyn Fn(i32) -> i32, x: i32): i32 { return f(x); }
        let main(): i32 {
            let base = 10;
            return apply((x: i32) => { return x * x; }, 4) + apply((x: i32) => { return x + base; }, 1);
        }",
        "27",
    );
}

/// The capture-copy calibration (07 §16.04): a
/// closure's copy capture copies the captured value into its environment,
/// so this times copying an `Array<i64, K>` against one `Box.new` (an
/// allocation and a free), the cost that borrowing or boxing the value
/// instead would bring. The threshold is the smallest size whose copy
/// costs at least that much. Writes the record to `docs/perf/baselines/`:
/// `cargo test --release --lib -- --ignored records_the_capture_copy_costs`.
#[test]
#[ignore = "times copies for a minute; run by hand"]
fn accepts_recording_the_capture_copy_costs() {
    use super::test_helpers::{build_struck, cpu_model, time, today, tool_version};
    assert!(clang_available(), "needs clang");
    let scratch = super::test_helpers::scratch();
    // Each program does `size()` operations; the cost of one is the
    // difference between two sizes, so start-up cancels.
    let (small, large) = (1_000_000usize, 11_000_000usize);
    let copy_program = |elements: usize, operations: usize| {
        format!(
            "let size(): usize {{ return {operations}; }}
            let main(): i64 {{
                let mut source: Array<i64, {elements}> = Array.filled(1);
                let mut ring: Vec<Array<i64, {elements}>> = Vec.new();
                for (let j in 0..16) {{ Vec.push(&mut ring, source); }}
                for (let i in 0..size()) {{
                    source[i % {elements}] = i64.fromLossy(i);
                    ring[i % 16] = source;
                }}
                let mut total: i64 = 0;
                for (let j in 0..16) {{ total = total + ring[j][j % {elements}]; }}
                return total;
            }}"
        )
    };
    let box_program = |operations: usize| {
        format!(
            "let size(): usize {{ return {operations}; }}
            let main(): i64 {{
                let zero: i64 = 0;
                let mut ring: Vec<Box<i64>> = Vec.new();
                for (let j in 0..16) {{ Vec.push(&mut ring, Box.new(zero)); }}
                for (let i in 0..size()) {{ ring[i % 16] = Box.new(i64.fromLossy(i)); }}
                let mut total: i64 = 0;
                for (let j in 0..16) {{ total = total + *ring[j]; }}
                return total;
            }}"
        )
    };
    let per_operation = |name: &str, program: &dyn Fn(usize) -> String| {
        let mut medians = Vec::new();
        for operations in [small, large] {
            let exe = scratch.path().join(format!("{name}-{operations}"));
            build_struck(&program(operations), None, &[], Mode::Release, &exe)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            medians.push(time(&exe).median);
        }
        (medians[1] - medians[0]) * 1_000_000.0 / (large - small) as f64
    };
    let boxed = per_operation("box", &box_program);
    let mut copies = Vec::new();
    for elements in [1usize, 2, 4, 8, 16, 32, 64, 128, 256, 512] {
        let ns = per_operation(&format!("copy{elements}"), &|operations| {
            copy_program(elements, operations)
        });
        eprintln!("copy of {} bytes: {ns:.2} ns", elements * 8);
        copies.push((elements * 8, ns));
    }
    eprintln!("Box.new and its free: {boxed:.2} ns");
    let threshold = copies
        .iter()
        .find(|(_, ns)| *ns >= boxed)
        .map(|(bytes, _)| *bytes);
    eprintln!("threshold: {threshold:?} bytes");
    let date = today();
    let json = serde_json::json!({
        "date": date,
        "compiler": format!("struck {}", env!("CARGO_PKG_VERSION")),
        "target": crate::layout::default_target().triple,
        "cpu": cpu_model(),
        "toolchain": { "clang": tool_version("clang") },
        "settings": "-O2; ns per operation = (median at 11M - median at 1M) / 10M, medians of 10 whole-process runs",
        "box_new_and_free_ns": boxed,
        "copy_ns": copies.iter().map(|(bytes, ns)| serde_json::json!({ "bytes": bytes, "ns": ns })).collect::<Vec<_>>(),
        "threshold_bytes": threshold,
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/perf/baselines");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{date}-x86_64-linux-capture-copy.json")),
        serde_json::to_string_pretty(&json).unwrap() + "\n",
    )
    .unwrap();
}

/// A construct the backend can't compile yet fails with
/// a message that says so and what to do, not plan jargon.
#[test]
fn rejects_an_unsupported_construct_with_an_actionable_message() {
    let error = super::NativeError::Lower(crate::lower::LowerError {
        range: None,
        message: "a `dyn` value by value (not in the native backend yet)".to_owned(),
    });
    let text = error.to_string();
    assert!(
        text.contains("native backend can't compile")
            && text.contains("rewrite")
            && !text.contains("slice"),
        "{text}"
    );
}

/// No backend message names the plan's slices: a user can't act on them.
#[test]
fn rejects_plan_jargon_in_backend_messages() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for folder in ["lower", "llvm", "native"] {
        for entry in std::fs::read_dir(root.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if !path.is_file() || path.file_name().is_some_and(|name| name == "tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (number, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                assert!(
                    !(code.contains('"') && code.contains("later slice")),
                    "{}:{}: {line}",
                    path.display(),
                    number + 1
                );
            }
        }
    }
}

/// An object file of a library, with the runtime but no
/// `main`, that a C program links and calls.
#[test]
fn accepts_an_object_file_that_a_c_program_links() {
    if !clang_available() {
        eprintln!("skipping native runs: clang is not on PATH");
        return;
    }
    let project = TempProject::with_source(
        "native-object",
        "extern \"C\" { export let twice(n: i32): i32; }
        let twice(n: i32): i32 { return n * 2; }",
    );
    let dir = project.path().to_owned();
    let loaded = load_project(&dir).unwrap();
    let object = dir.join("lib.o");
    let built = on_large_stack({
        let object = object.clone();
        move || {
            let checked = check_project(loaded);
            build_for(
                &checked,
                None,
                &BuildOptions {
                    output: Output::Object,
                    ..BuildOptions::default()
                },
                &object,
            )
        }
    });
    built.expect("the object builds");
    std::fs::write(
        dir.join("main.c"),
        "#include <stdio.h>\n#include <stdint.h>\nint32_t twice(int32_t);\n\
         int main(void) { printf(\"%d\\n\", twice(21)); return 0; }\n",
    )
    .unwrap();
    let program = dir.join("program");
    let status = std::process::Command::new("clang")
        .arg(dir.join("main.c"))
        .arg(&object)
        .arg("-lm")
        .arg("-o")
        .arg(&program)
        .status()
        .unwrap();
    assert!(status.success(), "the C program links the object");
    let output = std::process::Command::new(&program).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "42\n",
        "{output:?}"
    );
}

/// The symbols an executable built from `source` defines and imports,
/// as `nm` lists them; `None` without `clang` or `nm`.
fn linked_symbols(source: &str, options: BuildOptions) -> Option<(String, String)> {
    let nm = |args: &[&str], exe: &std::path::Path| {
        std::process::Command::new("nm")
            .args(args)
            .arg(exe)
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    if !clang_available() || nm(&["--version"], std::path::Path::new("")).is_none() {
        eprintln!("skipping native symbols: clang or nm is not on PATH");
        return None;
    }
    let project = TempProject::with_source("native-symbols", source);
    let loaded = load_project(project.path()).unwrap();
    let exe = project.path().join("program");
    let built = on_large_stack({
        let exe = exe.clone();
        move || build_for(&check_project(loaded), Some("main"), &options, &exe)
    });
    built.unwrap_or_else(|error| panic!("the program builds: {error}"));
    Some((nm(&["--defined-only"], &exe)?, nm(&["-u"], &exe)?))
}

/// The link keeps only the runtime functions a program reaches
/// (04 §11.02.01): a program that starts no thread imports no thread
/// library function, in every build mode.
#[test]
fn accepts_a_program_without_threads_linked_without_the_thread_code() {
    for mode in [Mode::Debug, Mode::Release, Mode::Small] {
        let options = BuildOptions {
            standalone: true,
            ..BuildOptions::for_mode(mode)
        };
        let Some((defined, imported)) =
            linked_symbols("let main(): i32 { print(\"hello\"); return 0; }", options)
        else {
            return;
        };
        assert!(
            !imported.contains("pthread_create") && !defined.contains("struck_thread_start"),
            "{mode:?} links the thread code: {imported}"
        );
        assert!(
            !defined.contains("struck_arena_alloc"),
            "{mode:?} links functions it doesn't call: {defined}"
        );
    }
}

/// A program that starts a thread keeps the thread code.
#[test]
fn accepts_a_program_with_a_thread_linked_with_the_thread_code() {
    let Some((defined, imported)) = linked_symbols(
        "let main(): i32 {\
           let handle = Thread.spawn(move () => { return 2; });\
           return JoinHandle.join(move handle);\
         }",
        BuildOptions::default(),
    ) else {
        return;
    };
    assert!(
        imported.contains("pthread_create") && defined.contains("struck_thread_start"),
        "the thread code is linked: {defined}"
    );
}

/// An executable needs an entry function; an object doesn't.
#[test]
fn rejects_an_executable_without_an_entry() {
    let project = TempProject::with_source("native-no-entry", "let helper(): i32 { return 1; }");
    let loaded = load_project(project.path()).unwrap();
    let error = on_large_stack(move || {
        let checked = check_project(loaded);
        build_for(
            &checked,
            None,
            &BuildOptions::default(),
            std::path::Path::new("never"),
        )
    })
    .expect_err("no entry");
    assert!(error.to_string().contains("entry"), "{error}");
}

// Methods named as values run as their direct calls do (03 §09.01).
#[test]
fn accepts_method_values_natively() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/closure/valid/method-values-run");
    let project = TempProject::with_files(
        "native",
        &std::fs::read_to_string(root.join("types/main.srd")).unwrap(),
        &std::fs::read_to_string(root.join("src/main.sr")).unwrap(),
    );
    if let Some((did, _)) = compare_project(&project) {
        assert_eq!(did, Did::Returned("72134".to_owned()), "{did:?}");
    }
}

// A lambda in a record or variant field moves its captures, and runs after
// its function returned (03 §09.02 "Closures that leave their scope").
#[test]
fn accepts_a_lambda_in_a_record_field_called_after_its_function_natively() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "tests/fixtures/conformance/closure/valid/lambda-in-a-record-field-moves-its-captures",
    );
    let project = TempProject::with_files(
        "native",
        &std::fs::read_to_string(root.join("types/main.srd")).unwrap(),
        &std::fs::read_to_string(root.join("src/main.sr")).unwrap(),
    );
    if let Some((did, _)) = compare_project(&project) {
        assert_eq!(did, Did::Returned("12".to_owned()), "{did:?}");
    }
}

// A function value in a field is called through the field (03 §09.01).
#[test]
fn accepts_calling_a_boxed_closure_through_a_field_natively() {
    returns_project(
        "type Job = { run: Box<dyn Fn() -> usize>; }",
        "let twice(j: Job): usize { return (j.run)() + (j.run)(); }\
         let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           let j = Job { run: Box.new(() => { return Vec.len(v); }) };\
           return twice(j) * 10 + (j.run)();\
         }",
        "21",
    );
}

// A generic record holds a closure that holds no view (02 §06.01.01
// rule 5).
#[test]
fn accepts_a_generic_record_holding_a_closure_natively() {
    returns_project(
        "type Holder<F> = { f: F; }",
        "let make(): Holder<Vec<i32>> { return Holder { f: Vec.new() }; }\
         let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 4);\
           let h = Holder { f: (x: usize) => { return x * 10 + Vec.len(v); } };\
           let k = make();\
           return (h.f)(2) + Vec.len(k.f);\
         }",
        "21",
    );
}

#[test]
fn accepts_a_closure_called_once_that_moves_a_capture_out() {
    returns(
        "let main(): usize {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           let mut kept: Vec<i32> = Vec.new();\
           Vec.push(mut kept, 5);\
           let c = move () => { let mut w = v; let k = Vec.len(kept); if (k == 1) { Vec.push(mut w, 2); } return w; };\
           let back = c();\
           return Vec.len(back);\
         }",
        "2",
    );
}

// A returned closure moves the locals it captures (02 §06.01.06 "Modes").
#[test]
fn accepts_a_returned_closure_that_moves_a_local_natively() {
    returns(
        "let make(): Box<dyn Fn() -> usize> {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 4);\
           Vec.push(mut v, 5);\
           return Box.new(() => { return Vec.len(v); });\
         }\
         let main(): usize { let f = make(); return f(); }",
        "2",
    );
}

// 04 §11.02.11 "Function values": an operation the compiler expands where
// it is called, named as a value, is a function holding the expansion.
#[test]
fn accepts_compiler_expanded_operations_as_values_natively() {
    returns_project(
        "table Player { hp: i32; }",
        "let count<F: Fn(str) -> usize>(move f: F, s: str): usize { return f(s); }\
         let size<F: Fn(Slice<i32>) -> usize>(move f: F, s: Slice<i32>): usize { return f(s); }\
         let take<F: Fn(mut Vec<i32>, usize) -> i32>(move f: F, mut v: Vec<i32>): i32 { return f(mut v, 1); }\
         let first<F: Fn(Table<Player>, usize) -> Row<Player>>(move f: F, t: Table<Player>): i32 { let r = f(t, 0); return r.hp; }\
         let main(): usize {\
           let mut v: Vec<i32> = Vec.from([4, 5, 6]);\
           let mut t: Table<Player> = Table.new();\
           Table.push(mut t, Player { hp: 7 });\
           let taken = take(Vec.remove, mut v);\
           return count(String.len, \"abcd\") * 1000 + size(Slice.len, v) * 100 + usize.fromLossy(taken) * 10 + usize.fromLossy(first(Table.row, t));\
         }",
        "4257",
    );
}

// 04 §11.02.11 "Function values": a number conversion, `Box.new` and
// `Array.len` named as values are functions holding their expansion.
#[test]
fn accepts_conversions_box_new_and_array_len_as_values_natively() {
    returns(
        "let ap<F: Fn(i32) -> i64>(move f: F, x: i32): i64 { return f(x); }\
         let bx<F: Fn(i32) -> Box<i32>>(move f: F, x: i32): Box<i32> { return f(x); }\
         let al<F: Fn(Array<i32, 2>) -> usize>(move f: F, a: Array<i32, 2>): usize { return f(a); }\
         let main(): i64 {\
           let boxed = bx(Box.new, 40);\
           let xs: Vec<f64> = Vec.from([1.5, 2.5]);\
           let narrow = Slice.map(xs, f32.fromLossy);\
           let small = Slice.map(Vec.from([7i64, 300i64]), u8.tryFrom);\
           let kept: i64 = if (Option.isSome(small[1])) { 1000 } else { 100 };\
           return ap(i64.from, 3) + i64.from(boxed + 0) + i64.fromLossy(al(Array.len, [1, 2])) + i64.fromLossy(narrow[1]) + kept;\
         }",
        "147",
    );
}

// 04 §11.02.11 "Function values": `Array.filled`, `Vec.from`,
// `Slice.splitAt`, `String.fromUtf8Lossy` and `Row.toOwned` named as
// values.
#[test]
fn accepts_building_operations_as_values_natively() {
    returns_project(
        "table Player { hp: i32; }",
        "let fill<F: Fn(i32) -> Array<i32, 3>>(move f: F): i32 { let a = f(2); return a[0] + a[2]; }\
         let grow<F: Fn(Array<i32, 2>) -> Vec<i32>>(move f: F): usize { let v = f([5, 6]); return Vec.len(v); }\
         let split<F: Fn(Slice<i32>, usize) -> (Slice<i32>, Slice<i32>)>(move f: F, s: Slice<i32>): usize { let (a, b) = f(s, 1); return Slice.len(a) * 10 + Slice.len(b); }\
         let text<F: Fn(Slice<u8>) -> String>(move f: F, b: Slice<u8>): usize { let s = f(b); return String.len(s); }\
         let own<F: Fn(Row<Player>) -> Player>(move f: F, t: Table<Player>): i32 { let p = f(Table.row(t, 0)); return p.hp; }\
         let main(): usize {\
           let v: Vec<i32> = Vec.from([1, 2, 3]);\
           let b: Vec<u8> = Vec.from([104u8, 105u8]);\
           let mut t: Table<Player> = Table.new();\
           Table.push(mut t, Player { hp: 7 });\
           return usize.fromLossy(fill(Array.filled)) * 10000 + grow(Vec.from) * 1000 + split(Slice.splitAt, v) * 10 + text(String.fromUtf8Lossy, b) + usize.fromLossy(own(Row.toOwned, t)) * 100000;\
         }",
        "742122",
    );
}

// 04 §11.02.11 "Function values": the pointer operations other than `of`
// named as values (02 §06.06).
#[test]
fn accepts_pointer_operations_as_values_natively() {
    returns(
        "let step<F: Fn(Pointer<i32>, isize) -> Pointer<i32>>(move f: F, p: Pointer<i32>): Pointer<i32> { return f(p, 1); }\
         let get<F: Fn(Pointer<i32>) -> i32>(move f: F, p: Pointer<i32>): i32 { return f(p); }\
         let put<F: Fn(PointerMut<i32>, i32) -> unit>(move f: F, p: PointerMut<i32>): unit { f(p, 9); }\
         let main(): i32 {\
           let mut xs: Array<i32, 2> = [3, 4];\
           unsafe {\
             let first = Pointer.of(xs[0]);\
             let second = step(Pointer.offset, first);\
             put(PointerMut.write, PointerMut.of(mut xs[0]));\
             return get(Pointer.read, second) * 10 + xs[0];\
           }\
         }",
        "49",
    );
}

// 04 §11.02.11 "Function values": `Arena.new` named as a value.
#[test]
fn accepts_arena_new_as_a_value_natively() {
    returns(
        "let make<F: Fn() -> Arena>(move f: F): i32 { let arena = f(); let b = Box.newIn(5, arena); return b + 1; }\
         let main(): i32 { return make(Arena.new); }",
        "6",
    );
}

// A value's index check aborts at the call through the value, as the
// interpreter's does.
#[test]
fn accepts_an_index_check_of_an_operation_value_natively() {
    aborts(
        "let take<F: Fn(mut Vec<i32>, usize) -> i32>(move f: F, mut v: Vec<i32>): i32 { return f(mut v, 5); }\
         let main(): i32 { let mut v: Vec<i32> = Vec.from([4]); return take(Vec.remove, mut v); }",
        "index out of bounds at src/main.sr:1:168: index 5, length 1",
    );
}

// 02 §06.01.07: a view of a view is a view, so `Slice.map`'s `Fn(View<T>)`
// at `T = str` takes `String.len` and passes each `str` as it is.
#[test]
fn accepts_mapping_strs_with_a_str_function_natively() {
    returns(
        "let main(): i32 {\
           let names: Vec<str> = Vec.from([\"ab\", \"cde\"]);\
           let c = Slice.map(names, String.len);\
           return i32.fromLossy(c[0] + c[1]);\
         }",
        "5",
    );
}
