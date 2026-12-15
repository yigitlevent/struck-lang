use super::*;

/// Each IR pass alone, at `-O0`, does what the interpreter does.
pub(super) fn each_pass_alone(project: &TempProject, budget: Option<usize>) {
    each_pass_alone_given(project, budget, &RunInputs::default());
}

/// [`each_pass_alone`], both runs given `inputs`.
fn each_pass_alone_given(project: &TempProject, budget: Option<usize>, inputs: &RunInputs) {
    if !clang_available() {
        return;
    }
    let loaded = load_project(project.path()).unwrap();
    let inputs = inputs.clone();
    on_large_stack(move || each_pass_alone_checked(&check_project(loaded), budget, &inputs));
}

/// [`each_pass_alone_given`] for a project checked already, on a large stack.
fn each_pass_alone_checked(checked: &CheckedProject, budget: Option<usize>, inputs: &RunInputs) {
    let reference = run_with_inputs(
        checked,
        "main",
        Limits {
            budget,
            ..Limits::default()
        },
        inputs,
    );
    let expected = Did::of_run(&reference);
    let mut given = process_inputs(inputs);
    given.program = Some(checked.program_name());
    let alone = [
        Passes {
            fold: true,
            ..Passes::NONE
        },
        Passes {
            dead_code: true,
            ..Passes::NONE
        },
        Passes {
            inline: true,
            ..Passes::NONE
        },
        Passes {
            elide: true,
            ..Passes::NONE
        },
        Passes {
            ranges: true,
            ..Passes::NONE
        },
        Passes {
            loops: true,
            ..Passes::NONE
        },
    ];
    // A pass that leaves the IR as it was builds the program the
    // unoptimized comparison ran already.
    let unoptimized = program_ir(checked, "main", Passes::NONE)
        .map(|(ir, _)| ir)
        .ok();
    for passes in alone {
        let changed = program_ir(checked, "main", passes)
            .map(|(ir, _)| Some(ir) != unoptimized)
            .unwrap_or(true);
        if !changed {
            continue;
        }
        let dir = Scratch::new().unwrap();
        let exe = dir.path().join("program");
        build(checked, "main", "-O0", passes, &Link::default(), &exe)
            .unwrap_or_else(|error| panic!("{passes:?}: {error}"));
        let native = run_given(&exe, budget, None, &given).unwrap();
        let got = Did::of_native(&native).unwrap_or_else(|| {
            panic!("{passes:?}: the program neither returned, aborted nor exited: {native:?}")
        });
        let (printed, destroyed) = (native.printed(), native.destroyed());
        let checked = same_within_memory(
            &Seen {
                did: &expected,
                printed: &reference.printed,
                destroyed: &reference.destroyed,
            },
            &Seen {
                did: &got,
                printed: &printed,
                destroyed: &destroyed,
            },
            reference.short_of_memory.filter(|_| passes.elide),
        );
        if let Err(why) = checked {
            panic!("{passes:?}: {why}; {native:?}");
        }
    }
}

#[test]
fn accepts_a_panic_in_a_nested_call_natively() {
    aborts(
        "let pick(n: i32): i32 { return if (n == 0) { panic(\"no zero\") } else { n }; }\n\
         let main(): i32 { let message = \"unused\"; return pick(3) + pick(0); }",
        "panic at src/main.sr:1:46: no zero",
    );
    aborts(
        "let main(): i32 { let message = \"from a local\"; panic(message); }",
        "panic at src/main.sr:1:49: from a local",
    );
}

#[test]
fn accepts_try_on_options_and_results_natively() {
    logs(
        "",
        "let half(n: i32): Option<i32> { if (n % 2 == 0) { return Option.Some { value: n / 2; }; } return Option.None; }
        let quarter(n: i32): Option<i32> { let g = Guard { id: n; }; let h = half(n) |> try; return half(h); }
        let check(n: i32): Result<i32, Guard> { if (n > 5) { return Result.Err { error: Guard { id: n; }; }; } return Result.Ok { value: n; }; }
        let both(a: i32, b: i32): Result<i32, Guard> { let x = check(a) |> try; let y = check(b) |> try; return Result.Ok { value: x + y; }; }
        let main(): i32 {
            let mut total = 0;
            match (quarter(8)) { Option.Some { value } => { total += value; } Option.None => { total += 100; } };
            match (quarter(6)) { Option.Some { value } => { total += value; } Option.None => { total += 10; } };
            match (quarter(3)) { Option.Some { value } => { total += value; } Option.None => { total += 1000; } };
            match (both(1, 2)) { Result.Ok { value } => { total += value; } Result.Err { error } => { total += error.id; } };
            match (both(9, 2)) { Result.Ok { value } => { total += value; } Result.Err { error } => { total += error.id; } };
            return total;
        }",
        "1024",
        &["Guard { id: 8 }", "Guard { id: 6 }", "Guard { id: 3 }", "Guard { id: 9 }"],
    );
}

#[test]
fn accepts_methods_of_option_and_result_natively() {
    logs(
        "",
        "let half(n: i32): Option<i32> { if (n % 2 == 0) { return Option.Some { value: n / 2; }; } return Option.None; }
        let check(n: i32): Result<i32, Guard> { if (n > 5) { return Result.Err { error: Guard { id: n; }; }; } return Result.Ok { value: n; }; }
        let main(): i32 {
            let four = half(8); let none = half(3);
            let a = (if (Option.isSome(four)) { 1 } else { 0 }) + (if (Option.isNone(none)) { 2 } else { 0 }) + Option.unwrapOr(half(3), 4) * 10 + Option.unwrap(half(6)) * 100;
            let b = Option.unwrapOr(Option.map(half(10), (n: i32) => { return n + 1; }), 0) + Option.unwrapOr(Option.andThen(half(12), half), 0) * 10;
            let two = check(2); let c = if (Result.isOk(two)) { 1000 } else { 0 };
            let d = Result.unwrapOr(check(9), 7) + Option.unwrapOr(Result.ok(check(3)), 0) * 10;
            let e = Option.unwrapOr(Result.err(Result.mapErr(check(8), (move g: Guard) => { return g.id * 2; })), 0);
            let f = match (Option.okOr(half(5), Guard { id: 11; })) { Result.Ok { value } => { value } Result.Err { error } => { error.id } };
            return a + b + c + d + e + f;
        }",
        "1443",
        &["Guard { id: 9 }", "Guard { id: 8 }", "Guard { id: 11 }"],
    );
}

#[test]
fn accepts_a_global_with_a_destructor_that_is_never_destroyed_natively() {
    logs(
        "impl Guard = { let look(this): i32; }",
        "impl Guard = { let look(this) { return this.id; } }\
         let KEEPER = Guard { id: 9; };\
         let main(): i32 { return KEEPER.look() + KEEPER.id; }",
        "18",
        &[],
    );
}

// `print` writes each message in order, and what
// was printed before an abort stays printed.
#[test]
fn accepts_print_natively() {
    returns(
        r#"@effects(io) let main(): i32 {
            print("one");
            let message = "two \u{e9}";
            print(message);
            for (let i in 0..2) { print("loop"); }
            return 3;
        }"#,
        "3",
    );
    aborts(
        r#"@effects(io, panic) let main(): i32 { print("before"); panic("stop"); }"#,
        "panic at src/main.sr:1:56: stop",
    );
}

/// [`compare_within`] with `budget`, checking the result.
fn returns_within(budget: usize, schema: &str, source: &str, value: &str) {
    let project = TempProject::with_files("native", schema, source);
    if let Some((did, _)) = compare_within(&project, Some(budget)) {
        assert_eq!(did, Did::Returned(value.to_owned()), "{did:?}");
    }
}

// Past the budget, `Box.tryNew` and `Box.tryNewIn` give the value
// back in `AllocError`, and `Box.new` and `Box.newIn` abort.
#[test]
fn accepts_try_boxes_past_the_budget_natively() {
    returns_within(
        2,
        "type Bin = { value: i32; }",
        "@effects(alloc) let main(): i32 {\
           let held = Box.new(1);\
           let kept = Box.tryNew(Bin { value: 2; });\
           let lost = Box.tryNew(Bin { value: 7; });\
           let arena = Arena.new();\
           let also = Box.tryNewIn(Bin { value: 30; }, arena);\
           let a: i32 = match (kept) { Ok ok => { ok.value.value * 100 } Err err => { 0 } };\
           let b: i32 = match (lost) { Ok ok => { 0 } Err err => { err.error.value.value } };\
           let c: i32 = match (also) { Ok ok => { 0 } Err err => { err.error.value.value } };\
           return a + b + c;\
         }",
        "237",
    );
    for (budget, source, report) in [
        (
            1,
            "@effects(alloc) let main(): i32 {\
               let first = Box.new(1);\
               let second = Box.new(2);\
               return first + second;\
             }",
            "out of memory at src/main.sr:1:70",
        ),
        (
            1,
            "@effects(alloc) let main(): i32 {\
               let arena = Arena.new();\
               let first = Box.newIn(1, arena);\
               let second = Box.newIn(2, arena);\
               return first + second;\
             }",
            "out of memory at src/main.sr:1:103",
        ),
    ] {
        let project = TempProject::with_source("native", source);
        if let Some((did, _)) = compare_within(&project, Some(budget)) {
            assert_eq!(did, Did::Aborted(report.to_owned()), "{did:?}");
        }
    }
}

// Past the budget, each `try` form of `Vec` and `String` gives
// its value back; a buffer that has its memory still grows.
#[test]
fn accepts_try_collection_operations_past_the_budget_natively() {
    returns_within(
        2,
        "type Item = { value: i32; }",
        "let main(): i32 {\
           let mut v: Vec<Item> = Vec.new();\
           let a: i32 = match (Vec.tryPush(mut v, Item { value: 1; })) { Ok ok => { 1 } Err err => { 0 } };\
           let mut other: Vec<Item> = Vec.new();\
           Vec.push(mut other, Item { value: 3; });\
           let mut w: Vec<Item> = Vec.new();\
           let b: i32 = match (Vec.tryPush(mut w, Item { value: 7; })) { Ok ok => { 0 } Err err => { err.error.value.value } };\
           let c: i32 = match (Vec.tryReserve(mut w, 4)) { Ok ok => { 0 } Err err => { 20 } };\
           let d: i32 = match (Vec.tryReserve(mut w, 0)) { Ok ok => { 300 } Err err => { 0 } };\
           let e: i32 = match (Vec.tryInsert(mut w, 0, Item { value: 9; })) { Ok ok => { 0 } Err err => { err.error.value.value * 1000 } };\
           let mut s = String.new();\
           let g: i32 = match (String.tryPush(mut s, \"x\")) { Ok ok => { 0 } Err err => { 100000 } };\
           let f: i32 = match (Vec.tryExtend(mut w, move other)) { Ok ok => { 0 } Err err => { err.error.value[0].value * 10000 } };\
           let mut grew: i32 = 0;\
           for (let mut k: i32 = 0; k < 20; k = k + 1) {\
             grew = grew + match (Vec.tryPush(mut v, Item { value: k; })) { Ok ok => { 1 } Err err => { 0 } };\
           }\
           return a + b + c + d + e + f + g + grew * 1000000;\
         }",
        "20139328",
    );
}

#[test]
fn accepts_try_from_in_and_out_of_range_natively() {
    returns(
        "let bit(o: Option<u8>): i64 { return match (o) { Some { value: v } => { i64.from(v) + 1 } None => { 0 } }; } \
         let wide(o: Option<i64>): i64 { return match (o) { Some { value: v } => { v / 1000000000000 } None => { -1 } }; } \
         let main(): i64 { \
             let a: i32 = 300; let b: i32 = 200; let c: i32 = -1; let d: u64 = 9223372036854775808; \
             let e: f64 = 255.9; let f: f64 = 256.0; let g: f64 = -0.5; let h: f64 = -1.0; \
             let i: f32 = 3.5; let j: f64 = 9223372036854775808.0; let k: f64 = -9223372036854775808.0; \
             let nan: f64 = 0.0 / 0.0; \
             let small = bit(u8.tryFrom(a)) + bit(u8.tryFrom(b)) * 10 + bit(u8.tryFrom(c)) * 10000 \
                 + bit(u8.tryFrom(e)) * 100000 + bit(u8.tryFrom(f)) + bit(u8.tryFrom(g)) * 1000000 \
                 + bit(u8.tryFrom(h)) + bit(u8.tryFrom(i)) * 10000000 + bit(u8.tryFrom(nan)); \
             let big = wide(i64.tryFrom(d)) + wide(i64.tryFrom(j)) + wide(i64.tryFrom(k)); \
             return small * 1000 + big; \
         }",
        "66592786626",
    );
}

#[test]
fn accepts_print_as_a_value_natively() {
    returns(
        "let main(): i32 { let say = print; say(\"one\"); let again = say; again(\"two\"); return 3; }",
        "3",
    );
}

#[test]
fn accepts_an_index_that_never_finishes_natively() {
    aborts(
        "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); return v[panic(\"no index\")]; }",
        "panic at src/main.sr:1:97: no index",
    );
    aborts(
        "@effects(alloc) let main(): i32 { let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1); let r: View<i32> = v[panic(\"no place\")]; return r; }",
        "panic at src/main.sr:1:109: no place",
    );
}

#[test]
fn accepts_programs_calling_c_and_called_from_c_natively() {
    let project = TempProject::with_files(
        "native",
        "@repr(C) type Point = { x: i32; y: i64; }",
        "extern \"C\" {
            @effects() import let cApply(x: i32): i32;
            @effects() import let cSum(p: Point): i64;
            @effects() import let cBump(mut p: Point): unit;
            @effects() import let cLen(s: str): i32;
            @effects() import let cFlip(b: bool): bool;
            @effects() @link_name(\"c_neg\") import let cNeg(n: i8): i8;
            import let cBase: i32;
            export let twice(n: i32): i32;
            export let seed: i32;
        }
        let seed: i32 = 7;
        let twice(n: i32): i32 { return n * 2; }
        let main(): i64 {
            let mut p = Point { x: 3; y: 4; };
            unsafe {
                let a = cApply(5);
                cBump(mut p);
                let s = cSum(p);
                let len = cLen(\"banana\");
                let flip = cFlip(false);
                let neg = cNeg(-5);
                let base = cBase;
                let mut f: i64 = 0;
                if (flip) { f = 1; }
                return i64.from(a) + s * 100 + i64.from(len) * 100000 + f * 10000000
                    + i64.from(neg) * 100000000 + i64.from(base) * 1000000000;
            }
            return 0;
        }",
    );
    let dir = project.path().to_owned();
    let ran = linked(&project, move |checked| {
        // The C side lays `Point` out itself and checks it against the
        // offsets `layout.inspect` reports.
        let facts = record_facts(checked, "Point");
        let offset = |name: &str| {
            facts
                .fields
                .iter()
                .find(|field| field.name == name)
                .map(|field| field.offset)
                .unwrap()
        };
        let source = format!(
            "#include <stdint.h>\n#include <stddef.h>\n#include <stdbool.h>\n\
             struct Point {{ int32_t x; int64_t y; }};\n\
             _Static_assert(offsetof(struct Point, x) == {x}, \"x\");\n\
             _Static_assert(offsetof(struct Point, y) == {y}, \"y\");\n\
             _Static_assert(sizeof(struct Point) == {size}, \"size\");\n\
             _Static_assert(_Alignof(struct Point) == {align}, \"align\");\n\
             int32_t twice(int32_t);\n\
             extern const int32_t seed;\n\
             int32_t cBase = 1000;\n\
             int32_t cApply(int32_t x) {{ return twice(x) + seed; }}\n\
             int64_t cSum(const struct Point *p) {{ return p->x * 100 + p->y; }}\n\
             void cBump(struct Point *p) {{ p->x += 1; p->y += 2; }}\n\
             int32_t cLen(const char *s, size_t n) {{ int32_t k = 0; for (size_t i = 0; i < n; i++) k += s[i] == 'a'; return k * 10 + (int32_t)n; }}\n\
             bool cFlip(bool b) {{ return !b; }}\n\
             int8_t c_neg(int8_t n) {{ return -n; }}\n",
            x = offset("x"),
            y = offset("y"),
            size = facts.size,
            align = facts.alignment,
        );
        let file = dir.join("bridge.c");
        std::fs::write(&file, source).unwrap();
        Link {
            files: vec![file],
            libraries: Vec::new(),
        }
    });
    if let Some(ran) = ran {
        // 17, 406, 36, true, 5 and 1000, each at its own place.
        let values = ran.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(values, ["1000513640617", "1000513640617"], "{values:?}");
    }
}

#[test]
fn accepts_panic_as_a_value_natively() {
    aborts(
        "let run<F: Fn(str) -> never>(f: F, message: str): i32 { return f(message); }\n\
         let main(): i32 {\n\
           let fail = panic;\n\
           return run(fail, \"boom\");\n\
         }",
        "panic at src/main.sr:1:64: boom",
    );
}

// 03 §09.05 rule 5: a panic inside the standard library is
// reported at the call in the program that reached it.
#[test]
fn accepts_reporting_a_failed_unwrap_at_its_call_natively() {
    aborts(
        "let main(): i32 { let o: Option<i32> = Option.None; return Option.unwrap(o); }",
        "panic at src/main.sr:1:60: called `Option.unwrap` on `None`",
    );
    aborts(
        "let main(): i32 {\n  let o: Option<i32> = Option.None;\n  return Option.expect(o, \"need one\");\n}",
        "panic at src/main.sr:3:10: need one",
    );
}

#[test]
fn accepts_try_on_an_error_built_from_a_variant_natively() {
    returns_project(
            "type ShelfError = | NoSuchBook | TooLong { pages: i32 }",
            "let f(o: Option<i32>): Result<i32, ShelfError> {\
               let v = Option.okOr(o, ShelfError.TooLong { pages: 9 }) |> try;\
               return Result.Ok { value: v + 1 };\
             }\
             let main(): i32 {\
               let bad = match (f(Option.None)) { Result.Ok ok => { 0 } Result.Err err => { 10 } };\
               let good = match (f(Option.Some { value: 2 })) { Result.Ok ok => { ok.value } Result.Err err => { 0 } };\
               return bad + good;\
             }",
        "13",
    );
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    /// Every conformance program that pins a run
    /// and lowers in the current slices verifies and runs natively with the
    /// interpreter's result. A program with a construct of a later slice is
    /// counted, not run.
    #[test]
    fn accepts_every_lowerable_conformance_run_natively() {
        if !clang_available() {
            eprintln!("skipping native runs: clang is not on PATH");
            return;
        }
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let raw = std::fs::read_to_string(root.join("manifest.json")).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let fixtures: Vec<&serde_json::Value> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| fixture.get("run").is_some())
            .collect();
        // Each fixture gives `Ok(id)` when it ran, `Err(reason)` when it needs a
        // construct native code lacks.
        let outcomes = crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
            |fixture| {
                let run = &fixture["run"];
                let budget = run
                    .get("budget")
                    .and_then(serde_json::Value::as_u64)
                    .map(|budget| budget as usize);
                let id = fixture["id"].as_str().unwrap().to_owned();
                let source = fixture["source"].as_str().unwrap();
                let dir = source
                    .strip_prefix("tests/fixtures/conformance/")
                    .and_then(|path| path.strip_suffix("/src/main.sr"))
                    .unwrap();
                let project = TempProject::new("conformance-native");
                project.copy_fixture(&root.join(dir));
                let loaded = load_project(project.path()).unwrap();
                let checked = check_project(loaded);
                let lowers = match llvm_ir(&checked, "main") {
                    Ok(_) => None,
                    Err(NativeError::Lower(error)) => Some(error.message),
                    Err(NativeError::Emit(message)) => Some(message),
                    Err(error) => panic!("{id}: {error}"),
                };
                if let Some(reason) = lowers {
                    return Err(format!("{id}: {reason}"));
                }
                let inputs: RunInputs = std::fs::read_to_string(root.join(dir).join("inputs.json"))
                    .map(|text| {
                        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{id}: {error}"))
                    })
                    .unwrap_or_default();
                // The runner's workers have large stacks: the one check
                // serves both comparisons.
                compare_checked(&checked, budget, &inputs);
                each_pass_alone_checked(&checked, budget, &inputs);
                Ok(id)
            },
        );
        let (ran, later): (Vec<_>, Vec<_>) = outcomes.into_iter().partition(Result::is_ok);
        let ran: Vec<String> = ran.into_iter().flatten().collect();
        let later: Vec<String> = later.into_iter().filter_map(Result::err).collect();
        assert!(
            ran.len() >= 39,
            "the conformance programs must run natively: {ran:?}"
        );
        eprintln!(
            "native conformance runs: {} ran ({}), {} need a later slice:\n{}",
            ran.len(),
            ran.join(", "),
            later.len(),
            later.join("\n")
        );
    }
}
