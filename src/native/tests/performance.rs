use super::*;

// ----- Performance facts --------------------------------------

/// A program with an allocation, copies and moves of a record, a call
/// through a function value and a `dyn` value, an index whose bounds check
/// stays, and a fused chain.
const PERFORMANCE_SCHEMA: &str = "type Pair = { a: i64; b: i64; c: i64; }\
     @dyn trait Shape = { let area(this): i32; }\
     type Square = { side: i32; }\
     impl Square = { when Shape; }";
const PERFORMANCE_SOURCE: &str =
    "impl Square = { when Shape { let area(this) { return this.side * this.side; } } }\n\
     let twice(x: i32): i32 { return x * 2; }\n\
     let swap(move p: Pair): Pair { return Pair { a: p.b; b: p.a; c: p.c; }; }\n\
     @effects(alloc) let main(): i32 {\n\
       let b = Box.new(5);\n\
       let p = Pair { a: 1; b: 2; c: 3; };\n\
       let q = swap(move p);\n\
       let f = twice;\n\
       let square = Square { side: 3; };\n\
       let shape: View<dyn Shape> = square;\n\
       let mut v: Vec<i32> = Vec.new();\n\
       Vec.push(mut v, 4);\n\
       let i: usize = Vec.len(v) - 1;\n\
       let at = v[i];\n\
       let total: i32 = v |> Vec.map(move $, (x: i32) => { return x + 1; }) |> Vec.sum();\n\
       return b + f(at) + shape.area() + i32.fromLossy(q.c) + total;\n\
     }";

fn performance_project() -> TempProject {
    TempProject::with_files("native", PERFORMANCE_SCHEMA, PERFORMANCE_SOURCE)
}

fn performance_of(project: &TempProject, level: &str) -> crate::native::PerformanceReport {
    let loaded = load_project(project.path()).unwrap();
    let level = level.to_owned();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let errors: Vec<_> = checked
            .analysis
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "the program must check: {errors:?}");
        crate::native::performance(&checked, "main", &level).unwrap()
    })
}

#[test]
fn accepts_a_performance_report_with_each_kind_of_fact() {
    let report = performance_of(&performance_project(), "-O0");
    let has = |kind: &str, detail: &str| {
        report
            .guaranteed
            .iter()
            .any(|fact| fact.kind == kind && fact.detail.contains(detail))
    };
    assert!(has("allocation", "a box"), "{report}");
    assert!(has("allocation", "buffer"), "{report}");
    assert!(has("move", "Pair"), "{report}");
    assert!(has("static call", "`main.swap`"), "{report}");
    assert!(has("dynamic call", "function value"), "{report}");
    assert!(has("dynamic call", "`dyn`"), "{report}");
    assert!(has("bounds check", "run time"), "{report}");
    assert!(has("fusion", "`Vec.sum`"), "{report}");
    assert!(
        report
            .guaranteed
            .iter()
            .filter(|fact| fact.kind == "bounds check")
            .all(|fact| fact.at.is_some()),
        "{report}"
    );
    assert!(
        report
            .unavailable
            .iter()
            .any(|item| item.contains("measured")),
        "{report}"
    );
    let text = report.to_string();
    for section in [
        "Guaranteed",
        "Estimates",
        "Optimizer remarks",
        "Unavailable",
    ] {
        assert!(text.contains(section), "{text}");
    }
}

#[test]
fn accepts_the_passes_remarks_and_code_sizes_in_the_report() {
    let report = performance_of(
        &TempProject::with_source(
            "native",
            "let id<T>(move x: T): T { return x; }\nlet main(): i32 { return id(2) * 3 + 1; }",
        ),
        "-O2",
    );
    assert!(
        report.guaranteed.iter().any(|fact| fact.kind == "pass"),
        "{report}"
    );
    assert!(
        report
            .estimates
            .iter()
            .any(|fact| fact.kind == "code size" && fact.detail.contains("main.id<i32>")),
        "{report}"
    );
    if clang_available() {
        assert!(
            !report.unavailable.iter().any(|item| item.contains("LLVM")),
            "{report}"
        );
    }
}

#[test]
fn accepts_the_same_semantic_report_from_two_builds() {
    let project = performance_project();
    for level in ["-O0", "-O2"] {
        let first = performance_of(&project, level);
        let second = performance_of(&project, level);
        assert_eq!(first.guaranteed, second.guaranteed, "{level}");
        assert_eq!(first.estimates, second.estimates, "{level}");
        assert_eq!(first.unavailable, second.unavailable, "{level}");
    }
}

/// Every benchmark with a Rust twin, and the sizes its timed runs use
/// (07 §16.01). Each Rust twin takes its sizes the
/// same way, so both sides fold the same constants.
const BENCHMARKS: [Benchmark; 12] = [
    Benchmark {
        name: "numeric-kernels",
        sizes: &[("size", 2_000_000), ("steps", 40)],
    },
    Benchmark {
        name: "table-iteration",
        sizes: &[("size", 500_000), ("steps", 400)],
    },
    Benchmark {
        name: "pipelines-and-allocation",
        sizes: &[("size", 16_000_000)],
    },
    Benchmark {
        name: "dispatch",
        sizes: &[("size", 20_000_000)],
    },
    Benchmark {
        name: "layout-and-memory",
        sizes: &[("size", 2_000_000), ("steps", 40)],
    },
    Benchmark {
        name: "simd-vectorization",
        sizes: &[("size", 1_000_000), ("steps", 200)],
    },
    Benchmark {
        name: "ffi-overhead",
        sizes: &[("size", 100_000_000)],
    },
    Benchmark {
        name: "mixed-shapes",
        sizes: &[("size", 3_000_000), ("steps", 40)],
    },
    Benchmark {
        name: "grouped-shapes",
        sizes: &[("size", 3_000_000), ("steps", 40)],
    },
    Benchmark {
        name: "table-shapes",
        sizes: &[("size", 3_000_000), ("steps", 40)],
    },
    Benchmark {
        name: "sorted-lookup",
        sizes: &[("size", 1_000_000), ("steps", 4_000_000)],
    },
    Benchmark {
        name: "maps",
        sizes: &[("size", 1_000_000), ("steps", 2_000_000)],
    },
];

fn rustc_available() -> bool {
    tool_available("rustc")
}

#[test]
fn accepts_size_rewrites_of_struck_and_rust_programs() {
    use super::test_helpers::with_sizes;
    let struck = with_sizes(
        "let size(): usize { return 64; }\nlet steps(): usize { return 16; }",
        &[("size", 9000), ("steps", 3)],
        false,
    );
    assert_eq!(
        struck,
        "let size(): usize { return 9000; }\nlet steps(): usize { return 3; }"
    );
    let rust = with_sizes(
        "fn size() -> usize { 64 }\nfn main() {}",
        &[("size", 7)],
        true,
    );
    assert_eq!(rust, "fn size() -> usize { 7 }\nfn main() {}");
}

/// The baseline run (07): builds every benchmark at its timed sizes on
/// both sides, checks the checksums agree, times them and writes the
/// results to `docs/perf/baselines/`. Run it on a quiet machine:
/// `cargo test --release --lib -- --ignored records_the_benchmark_baselines`.
#[test]
#[ignore = "times the benchmarks for minutes; run by hand"]
fn accepts_recording_the_benchmark_baselines() {
    use super::test_helpers::{cpu_model, today, tool_version, RUNS};
    assert!(
        clang_available() && rustc_available(),
        "needs clang and rustc"
    );
    let scratch = super::test_helpers::scratch();
    let results: Vec<_> = BENCHMARKS
        .iter()
        .map(|benchmark| measure(benchmark, scratch.path()))
        .collect();
    let date = today();
    let json = serde_json::json!({
        "date": date,
        "compiler": format!("struck {}", env!("CARGO_PKG_VERSION")),
        "target": crate::layout::default_target().triple,
        "cpu": cpu_model(),
        "toolchain": { "clang": tool_version("clang"), "rustc": tool_version("rustc") },
        "settings": {
            "struck": "-O2 (the IR passes, then clang -O2)",
            "rust": "rustc -C opt-level=3 --edition 2021",
            "runs": RUNS,
            "measure": "whole-process wall time after one warm-up run; median, fastest and slowest of the runs",
        },
        "benchmarks": results.iter().map(|m| serde_json::json!({
            "name": m.name,
            "inputs": m.sizes.iter().map(|(name, value)| (name.clone(), serde_json::json!(value))).collect::<serde_json::Map<_, _>>(),
            "checksum": m.checksum,
            "struck_ms": { "median": m.struck.median, "fastest": m.struck.fastest, "slowest": m.struck.slowest },
            "rust_ms": { "median": m.rust.median, "fastest": m.rust.fastest, "slowest": m.rust.slowest },
            "ratio": m.struck.median / m.rust.median,
        })).collect::<Vec<_>>(),
    });
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/perf/baselines");
    std::fs::create_dir_all(&dir).unwrap();
    // A record is never overwritten: a second run on one date is `-2`.
    let path = (1..)
        .map(|run| match run {
            1 => dir.join(format!("{date}-x86_64-linux.json")),
            _ => dir.join(format!("{date}-{run}-x86_64-linux.json")),
        })
        .find(|path| !path.exists())
        .unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(&json).unwrap() + "\n").unwrap();
    // A short summary beside it, for reading.
    let mut summary = format!(
        "# Struck-versus-Rust baseline, {date}\n\n\
         `{}` on {}; {}, {}. Struck at `-O2` (the IR passes, then clang -O2), Rust with \
         `rustc -C opt-level=3`. Whole-process wall time, median of {RUNS} runs after one \
         warm-up, with the fastest and slowest; the full record is the JSON file beside \
         this one.\n\n\
         | Benchmark | Inputs | Struck ms | Rust ms | Struck / Rust |\n\
         | --- | --- | --- | --- | --- |\n",
        crate::layout::default_target().triple,
        cpu_model(),
        tool_version("clang"),
        tool_version("rustc"),
    );
    for m in &results {
        let inputs: Vec<String> = m
            .sizes
            .iter()
            .map(|(name, value)| format!("{name} {value}"))
            .collect();
        summary.push_str(&format!(
            "| {} | {} | {:.1} ({:.1}–{:.1}) | {:.1} ({:.1}–{:.1}) | {:.2} |\n",
            m.name,
            inputs.join(", "),
            m.struck.median,
            m.struck.fastest,
            m.struck.slowest,
            m.rust.median,
            m.rust.fastest,
            m.rust.slowest,
            m.struck.median / m.rust.median
        ));
    }
    std::fs::write(path.with_extension("md"), summary).unwrap();
    for m in &results {
        eprintln!(
            "{}: Struck {:.1} ms ({:.1}–{:.1}), Rust {:.1} ms ({:.1}–{:.1}), ratio {:.2}",
            m.name,
            m.struck.median,
            m.struck.fastest,
            m.struck.slowest,
            m.rust.median,
            m.rust.fastest,
            m.rust.slowest,
            m.struck.median / m.rust.median
        );
    }
    eprintln!("wrote {}", path.display());
}

/// Checks, for each `(line, expected)`, whether LLVM's vectorizer
/// vectorized the loop of benchmark `name` on that line.
fn assert_vectorized(name: &str, expected: &[(u32, bool)]) {
    if !clang_available() {
        eprintln!("skipping the vectorizer remarks: clang is not on PATH");
        return;
    }
    let root = super::test_helpers::benchmark_root().join(name);
    let project = TempProject::new(name);
    for entry in ["src/main.sr", "types/main.srd"] {
        if let Ok(text) = std::fs::read_to_string(root.join(entry)) {
            project.write(entry, &text);
        }
    }
    assert_project_vectorized(&project, expected);
}

/// Checks, for each `(line, expected)`, whether LLVM's vectorizer
/// vectorized the loop of `project` on that line.
fn assert_project_vectorized(project: &TempProject, expected: &[(u32, bool)]) {
    let report = performance_of(project, "-O2");
    let remarks: Vec<_> = report
        .optimizer
        .iter()
        .filter(|fact| fact.kind.contains("vector"))
        .collect();
    assert!(
        remarks.iter().any(|fact| fact.at.is_some()),
        "the vectorizer reports on the loops: {:?}",
        report.optimizer
    );
    let vectorized = |line: u32| {
        remarks.iter().any(|fact| {
            fact.at
                .as_deref()
                .is_some_and(|at| at.starts_with(&format!("src/main.sr:{line}:")))
                && fact.detail.starts_with("vectorized loop")
        })
    };
    for &(line, expected) in expected {
        assert_eq!(vectorized(line), expected, "line {line}: {remarks:?}");
    }
}

/// Which loops of the SIMD benchmark LLVM vectorizes (07 "Struck-versus-Rust
/// suite"; the result goes in the baseline's record).
#[test]
fn accepts_the_vectorizer_remarks_of_the_simd_benchmark() {
    // Line 13 fills the vectors and calls `Vec.push`. Line 21, `y = 3x + y`,
    // has two overflow checks, and line 27, the dot product, a running
    // sum's: their loops' copies keep them (04 §11.04, 07 §16.01 "Not vectorized").
    assert_vectorized(
        "simd-vectorization",
        &[(13, false), (21, false), (27, false)],
    );
}

/// A loop with one overflow check vectorizes: its copy records whether the
/// check failed and aborts after it (04 §11.04).
#[test]
fn accepts_a_vectorized_loop_with_one_overflow_check() {
    if !clang_available() {
        eprintln!("skipping the vectorizer remarks: clang is not on PATH");
        return;
    }
    let project = TempProject::with_source(
        "one_check",
        "@effects(alloc) let main(): i32 {\n\
         let mut x: Vec<i32> = Vec.new();\n\
         let mut y: Vec<i32> = Vec.new();\n\
         for (let k in 0..64) { Vec.push(mut x, 1); Vec.push(mut y, 2); }\n\
         for (let i in 0..Vec.len(y)) { y[i] = x[i] + y[i]; }\n\
         return y[0];\n\
         }\n",
    );
    assert_project_vectorized(&project, &[(5, true)]);
}

/// The table benchmark's update loops vectorize: their column addresses
/// are read once, before them (04 §11.04).
#[test]
fn accepts_the_vectorizer_remarks_of_the_table_benchmark() {
    // Line 20 is the `rowsMut` loop, 25 the column loop; 34 and 40 sum in
    // `f64`, which LLVM keeps in order, as it does for Rust's twin.
    assert_vectorized(
        "table-iteration",
        &[(20, true), (25, true), (34, false), (40, false)],
    );
}

#[test]
fn accepts_a_push_on_a_table_of_a_union_as_one_allocation_site_per_sub_table() {
    let project = TempProject::with_files(
        "native",
        "table Shape | Circle { radius: i32; } | Square { side: i32; } | Dot;",
        "@effects(alloc) let main(): i32 {\
           let mut shapes: Table<Shape> = Table.new();\
           Table.push(mut shapes, Shape.Square { side: 4; });\
           return i32.fromLossy(Table.len(shapes));\
         }",
    );
    let report = performance_of(&project, "-O0");
    let mut sites: Vec<&str> = report
        .guaranteed
        .iter()
        .filter(|fact| fact.kind == "allocation" && fact.detail.contains("columns resized"))
        .map(|fact| fact.function.as_str())
        .collect();
    sites.sort_unstable();
    sites.dedup();
    assert_eq!(
        sites.len(),
        3,
        "one resize per sub-table's push {sites:?}\n{report}"
    );
    for variant in ["Circle", "Square", "Dot"] {
        assert!(
            sites.iter().any(|site| site.contains(variant)),
            "a site in the push of `{variant}` {sites:?}"
        );
    }
}

#[test]
fn accepts_the_performance_report_of_a_removed_allocation() {
    let project = TempProject::with_files(
        "native",
        "type Guard = { id: i32; }\
         @dyn trait Shape = { let area(this): i32; }\
         impl Guard = { when Shape; }",
        "impl Guard = { when Shape { let area(this) { return this.id; } } }\
         let total(s: dyn Shape): i32 { return s.area(); }\
         @effects(alloc) let main(): i32 {\
           let shape: Box<dyn Shape> = Box.new(Guard { id: 5; });\
           let plain = Box.new(Guard { id: 6; });\
           return total(shape) * 10 + plain.id;\
         }",
    );
    let boxes = |report: &crate::native::PerformanceReport| {
        report
            .guaranteed
            .iter()
            .filter(|fact| fact.kind == "allocation" && fact.detail == "a box")
            .count()
    };
    let elide = |report: &crate::native::PerformanceReport, applied: &str, why: &str| {
        report.guaranteed.iter().any(|fact| {
            fact.kind == "pass"
                && fact.detail.starts_with(&format!("elide {applied}"))
                && fact.detail.contains(why)
                && fact.at.is_some()
        })
    };
    let unoptimized = performance_of(&project, "-O0");
    let optimized = performance_of(&project, "-O2");
    assert_eq!(
        boxes(&optimized) + 1,
        boxes(&unoptimized),
        "one box fewer\n{optimized}"
    );
    assert!(
        elide(&optimized, "applied", "became a local"),
        "{optimized}"
    );
    assert!(elide(&optimized, "missed", "`dyn` value"), "{optimized}");
    assert!(
        !unoptimized
            .guaranteed
            .iter()
            .any(|fact| fact.detail.starts_with("elide")),
        "-O0 removes nothing\n{unoptimized}"
    );
}

#[test]
fn accepts_rc_new_and_arc_new_as_allocations_in_the_report() {
    let report = performance_of(
        &TempProject::with_source(
            "native",
            "@effects(alloc) let main(): usize {\
               let r = Rc.new(1);\
               let a = Arc.new(2);\
               return Rc.strongCount(r) + Arc.strongCount(a);\
             }",
        ),
        "-O0",
    );
    for name in ["`Rc.new`", "`Arc.new`"] {
        assert!(
            report
                .guaranteed
                .iter()
                .any(|fact| fact.kind == "allocation"
                    && fact.detail.contains(name)
                    && fact.function == "_S.main.main"),
            "the call in `main` allocates through {name}: {report}"
        );
    }
}

/// The bounds checks of a facts section on `line` of `src/main.sr`.
fn bounds_checks_on(
    report: &crate::native::PerformanceReport,
    line: u32,
) -> Vec<&crate::native::Fact> {
    report
        .guaranteed
        .iter()
        .filter(|fact| {
            fact.kind == "bounds check"
                && fact
                    .at
                    .as_deref()
                    .is_some_and(|at| at.starts_with(&format!("src/main.sr:{line}:")))
        })
        .collect()
}

/// The column loop of the table benchmark tests its six bounds checks once,
/// before it (04 §11.04 "Performance report").
#[test]
fn accepts_the_column_loop_bounds_checks_as_tested_once() {
    let name = "table-iteration";
    let root = super::test_helpers::benchmark_root().join(name);
    let project = TempProject::new(name);
    for entry in ["src/main.sr", "types/main.srd"] {
        project.write(entry, &std::fs::read_to_string(root.join(entry)).unwrap());
    }
    let report = performance_of(&project, "-O2");
    // Lines 26 and 27 are the column loop's body.
    let checks: Vec<_> = [26, 27]
        .into_iter()
        .flat_map(|line| bounds_checks_on(&report, line))
        .collect();
    assert_eq!(checks.len(), 6, "{report}");
    assert!(
        checks
            .iter()
            .all(|fact| fact.detail == "tested once before the loop"),
        "{report}"
    );
}

#[test]
fn accepts_a_bounds_check_with_an_index_known_only_at_run_time_as_kept() {
    let project = TempProject::with_source(
        "native",
        "@effects(alloc) let main(): i32 {\n\
           let mut y: Vec<i32> = Vec.new();\n\
           Vec.push(mut y, 1);\n\
           Vec.push(mut y, 2);\n\
           let mut total: i32 = 0;\n\
           for (let i in 0..Vec.len(y)) {\n\
             total = total + y[Vec.len(y) - 1 - i];\n\
           }\n\
           return total;\n\
         }",
    );
    let report = performance_of(&project, "-O2");
    let checks = bounds_checks_on(&report, 7);
    assert_eq!(checks.len(), 1, "{report}");
    assert!(checks[0].detail.starts_with("kept:"), "{report}");
}

// Facts name types and functions as the source writes them (04 §11.04).
#[test]
fn accepts_source_names_in_the_performance_facts() {
    let report = performance_of(&performance_project(), "-O0");
    let details: Vec<&str> = report
        .guaranteed
        .iter()
        .map(|fact| fact.detail.as_str())
        .collect();
    assert!(
        details
            .iter()
            .all(|detail| !detail.contains("%\"") && !detail.contains("_S.")),
        "{report}"
    );
    assert!(details.contains(&"`main.swap`"), "{report}");
    assert!(details.contains(&"a `main.Pair`"), "{report}");
    assert!(
        details.iter().all(|detail| !detail.contains("Global")),
        "{report}"
    );
}

// A site that inlining copied stands at the call that copied it, and says
// where the code came from (04 §11.04).
#[test]
fn accepts_an_inlined_site_at_the_call_that_inlined_it() {
    let report = performance_of(
        &TempProject::with_files(
            "native",
            "type Pair = { a: i64; b: i64; c: i64; }",
            "let make(n: i64): Pair {\n\
               let p = Pair { a: n; b: n; c: n; };\n\
               return p;\n\
             }\n\
             let main(): i32 {\n\
               let q = make(3);\n\
               return i32.fromLossy(q.c);\n\
             }",
        ),
        "-O2",
    );
    assert!(
        report
            .guaranteed
            .iter()
            .any(|fact| fact.function == "_S.main.main"
                && fact.at.as_deref() == Some("src/main.sr:6:9")
                && fact.detail.contains("inlined from src/main.sr:")),
        "{report}"
    );
    assert!(
        report
            .guaranteed
            .iter()
            .all(|fact| fact.at.as_deref() != Some("<core>/prelude.sr")),
        "{report}"
    );
}

// The text opens each section with its totals by kind, then lists the
// facts by function (04 §11.04).
#[test]
fn accepts_a_performance_text_grouped_by_function_with_totals() {
    let report = performance_of(&performance_project(), "-O0");
    let text = report.to_string();
    let calls = report
        .guaranteed
        .iter()
        .filter(|fact| fact.kind == "static call")
        .count();
    assert!(text.contains(&format!("static call {calls}")), "{text}");
    assert!(text.contains("\n  main.main ("), "{text}");
    assert!(
        text.contains("\n    static call: `main.swap` (src/main.sr:"),
        "{text}"
    );
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    /// Every benchmark folder has a Rust twin that gives the Struck program's
    /// checksum at the fixture's own sizes, natively.
    #[test]
    fn accepts_every_rust_twin_with_the_struck_checksum() {
        if !clang_available() || !rustc_available() {
            eprintln!("skipping the Rust twins: clang or rustc is not on PATH");
            return;
        }
        let scratch = super::test_helpers::scratch();
        let mut found: Vec<String> = std::fs::read_dir(benchmark_root())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| benchmark_root().join(name).join("rust/main.rs").is_file())
            .collect();
        found.sort();
        let mut listed: Vec<String> = BENCHMARKS.iter().map(|b| b.name.to_owned()).collect();
        listed.sort();
        assert_eq!(
            found, listed,
            "every benchmark with a Rust twin needs sizes in BENCHMARKS"
        );
        crate::test_support::for_each_fixture(
            &BENCHMARKS,
            |benchmark| benchmark.name.to_owned(),
            |benchmark| {
                let small = Benchmark {
                    name: benchmark.name,
                    sizes: &[],
                };
                build_both(&small, scratch.path());
            },
        );
    }

    /// Every benchmark, at the fixture's own sizes, gives one checksum in every
    /// build mode (04 §11.04.09).
    #[test]
    fn accepts_every_benchmark_with_one_checksum_in_every_mode() {
        use super::test_helpers::build_struck;
        if !clang_available() {
            return;
        }
        let scratch = super::test_helpers::scratch();
        crate::test_support::for_each_fixture(
            &BENCHMARKS,
            |benchmark| benchmark.name.to_owned(),
            |benchmark| {
                let dir = benchmark_root().join(benchmark.name);
                let source = std::fs::read_to_string(dir.join("src/main.sr")).unwrap();
                let schema = std::fs::read_to_string(dir.join("types/main.srd")).ok();
                let c: Vec<_> = std::fs::read_dir(dir.join("c"))
                    .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
                    .unwrap_or_default();
                let mut checksums = Vec::new();
                for mode in Mode::ALL {
                    let exe = scratch
                        .path()
                        .join(format!("{}-{}", benchmark.name, mode.name()));
                    build_struck(&source, schema.as_deref(), &c, mode, &exe)
                        .unwrap_or_else(|error| panic!("{} {mode:?}: {error}", benchmark.name));
                    checksums.push(super::super::run(&exe, None).unwrap().returned());
                }
                assert!(
                    checksums
                        .iter()
                        .all(|sum| sum.is_some() && *sum == checksums[0]),
                    "{}: {checksums:?}",
                    benchmark.name
                );
            },
        );
    }
}
