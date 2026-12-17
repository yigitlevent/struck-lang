//! Check-time measurement (04 §11.01): how long each pass takes on a project
//! of realistic size, and what the parse cache saves.

use super::*;
use crate::project::load_project;
use crate::test_support::TempProject;
use std::time::{Duration, Instant};

/// A project of `modules` code modules of about 200 lines each, with their
/// schemas: loops, records, collections, chains, lambdas and matches.
pub(crate) fn sized_project(label: &str, modules: usize) -> TempProject {
    let project = TempProject::new(label);
    project.write("src/main.sr", "let main(): i32 { return 0; }");
    for i in 0..modules {
        project.write(
            &format!("types/m{i}.srd"),
            &format!("type P{i} = {{ x: i64; y: i64; }}\n"),
        );
        let mut text = String::new();
        for k in 0..10 {
            text.push_str(&format!(
                "let sum{k}(n: i64): i64 {{\n\
                 \x20   let mut total = 0i64;\n\
                 \x20   for (let mut j = 0i64; j < n; j = j + 1) {{\n\
                 \x20       if (j % 2 == 0) {{ total = total + j * {k}; }} else {{ total = total - 1; }}\n\
                 \x20   }}\n\
                 \x20   return total;\n\
                 }}\n\
                 let build{k}(n: i64): Vec<P{i}> {{\n\
                 \x20   let mut v: Vec<P{i}> = Vec.new();\n\
                 \x20   for (let mut j = 0i64; j < n; j = j + 1) {{\n\
                 \x20       Vec.push(mut v, P{i} {{ x: j; y: j * 2; }});\n\
                 \x20   }}\n\
                 \x20   return v;\n\
                 }}\n\
                 let total{k}(n: i64): i64 {{\n\
                 \x20   let v = build{k}(n);\n\
                 \x20   let doubled = v |> Slice.map((p: P{i}) => {{ return p.x + p.y; }});\n\
                 \x20   let kept = doubled |> Vec.filter(move $, (x: i64) => {{ return x > 3; }});\n\
                 \x20   return kept |> Vec.fold(move $, sum{k}(n), (a: i64, x: i64) => {{ return a + x; }});\n\
                 }}\n\
                 let pick{k}(o: Option<i64>): i64 {{\n\
                 \x20   return match (o) {{ Some {{ value: x }} => {{ x + {k} }} None => {{ 0 }} }};\n\
                 }}\n"
            ));
        }
        project.write(&format!("src/m{i}.sr"), &text);
        // Two pure tests per function group, which `struck check` runs
        // (05 §13.08).
        let mut tests = String::new();
        for k in 0..10 {
            tests.push_str(&format!(
                "test \"sum{k}\" {{\n\
                 \x20   assert(sum{k}(200) == sum{k}(200));\n\
                 }}\n\
                 test \"pick{k}\" {{\n\
                 \x20   assert(pick{k}(Option.Some {{ value: 1i64 }}) == 1 + {k});\n\
                 }}\n"
            ));
        }
        project.write(&format!("tests/m{i}.tests.sr"), &tests);
    }
    project
}

fn errors(checked: &CheckedProject) -> Vec<&Diagnostic> {
    checked
        .analysis
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
        .collect()
}

// The generated project is valid Struck, so the measurement is of real work.
#[test]
fn accepts_the_sized_project_without_errors() {
    let project = sized_project("sized", 2);
    let loaded = load_project(project.path()).unwrap();
    on_large_stack(move || {
        let checked = check_project(loaded);
        assert!(errors(&checked).is_empty(), "{:#?}", errors(&checked));
    });
}

fn fastest(runs: usize, mut work: impl FnMut()) -> Duration {
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

/// Prints the time of each pass on about 5,000 lines. Run it optimized:
/// `cargo test --release --lib prints_check_time -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn prints_check_time_of_each_pass() {
    // `STRUCK_CHECK_MODULES=50` doubles the project, to see how time grows.
    let modules = std::env::var("STRUCK_CHECK_MODULES")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(25);
    let project = sized_project("timed", modules);
    // `STRUCK_CHECK_STL=alloc,collections` checks with that `stl` list,
    // which leaves the other layers out (02 §08.02).
    if let Ok(layers) = std::env::var("STRUCK_CHECK_STL") {
        let listed: Vec<String> = layers
            .split(',')
            .filter(|layer| !layer.is_empty())
            .map(|layer| format!("\"{layer}\""))
            .collect();
        project.write(
            "struck.json",
            &format!(
                r#"{{ "name": "timed", "version": "0.1.0", "stl": [{}] }}"#,
                listed.join(", ")
            ),
        );
    }
    let loaded = load_project(project.path()).unwrap();
    let lines: usize = loaded
        .modules
        .iter()
        .map(|module| module.source.text().lines().count())
        .sum();
    on_large_stack(move || {
        const RUNS: usize = 3;
        let prelude = crate::project::prelude_modules(&loaded);
        let parse_project = fastest(RUNS, || {
            for module in &loaded.modules {
                std::hint::black_box(crate::parser::parse(&module.source));
            }
        });
        let parse_prelude = fastest(RUNS, || {
            for module in &prelude {
                std::hint::black_box(crate::parser::parse(&module.source));
            }
        });
        let resolve = fastest(RUNS, || {
            std::hint::black_box(resolve_project(&loaded));
        });
        let mut resolved = resolve_project(&loaded);
        let types_time = fastest(RUNS, || {
            std::hint::black_box(check_types(&resolved));
        });
        let types = check_types(&resolved);
        let ownership = fastest(RUNS, || {
            let lookups = crate::ownership::Lookups::new(&resolved, &types);
            let safety = crate::ownership::analyze_safety(&lookups);
            std::hint::black_box(crate::effects::check_effects(&lookups, &safety.drops));
            std::hint::black_box(safety);
        });
        let analyze_time = fastest(RUNS, || {
            std::hint::black_box(analyze(&mut resolved));
        });
        let analysis = analyze(&mut resolved);
        let model = fastest(RUNS, || {
            std::hint::black_box(build_semantic_model(&resolved, analysis.checked()));
        });
        let mut checked = check_project(loaded.clone());
        let tests = fastest(RUNS, || {
            crate::verify::run_pure_tests(&mut checked);
        });
        assert!(
            errors(&checked).is_empty() && checked.tests_left == 0,
            "every timed test passes: {:?}",
            errors(&checked)
        );
        let total = fastest(RUNS, || {
            std::hint::black_box(crate::verify::check_project(loaded.clone()));
        });
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        println!("check time, {lines} project lines, fastest of {RUNS} runs (ms)");
        println!("  parse, project        {:8.2}", ms(parse_project));
        println!("  parse, prelude        {:8.2}", ms(parse_prelude));
        println!(
            "  resolve               {:8.2}",
            ms(resolve.saturating_sub(parse_project + parse_prelude))
        );
        println!("  typecheck             {:8.2}", ms(types_time));
        println!("  ownership and effects {:8.2}", ms(ownership));
        println!(
            "  ffi, layout, merge    {:8.2}",
            ms(analyze_time.saturating_sub(types_time + ownership))
        );
        println!("  semantic model        {:8.2}", ms(model));
        println!("  pure tests            {:8.2}", ms(tests));
        println!("  whole check           {:8.2}", ms(total));
    });
}

mod sweep {
    use crate::driver::stage_compare::{
        compare_projects, missing_counterparts, project_inputs, struck_compiler,
    };
    use crate::stage::check_text;

    /// Every test of layout, FFI, disjointness, the semantic model and the
    /// driver has a counterpart in `compiler/tests/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_check_test() {
        let pairs = [
            (
                include_str!("../layout/tests.rs"),
                include_str!("../../compiler/tests/layout.tests.sr"),
            ),
            (
                include_str!("../ffi/tests.rs"),
                include_str!("../../compiler/tests/ffi.tests.sr"),
            ),
            (
                include_str!("../disjoint/tests.rs"),
                include_str!("../../compiler/tests/disjoint.tests.sr"),
            ),
            (
                include_str!("../semantic/tests.rs"),
                include_str!("../../compiler/tests/semantic.tests.sr"),
            ),
            (
                include_str!("tests.rs"),
                include_str!("../../compiler/tests/driver.tests.sr"),
            ),
        ];
        let missing: Vec<String> = pairs
            .iter()
            .flat_map(|(rust, struck)| missing_counterparts(&[rust], &[struck]))
            .collect();
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    /// The Struck check of `compiler/` (04 §11.01.01), built natively, gives
    /// the semantic model, layouts, index facts and diagnostics of this one
    /// on every conformance fixture, package and example and on `compiler/`.
    #[test]
    fn accepts_the_struck_check_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "check", &roots, |root| {
            crate::driver::on_large_stack(|| check_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck check differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
