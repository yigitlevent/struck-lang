use super::*;
use crate::driver::test_helpers::{
    check_codes, check_source, check_source_allowing, codes, has_code,
};
use crate::project::{load_project, Project};
use crate::resolver::{resolve_project, CaptureKind, SymbolKind};
use crate::test_support::TempProject;
use std::path::PathBuf;

mod aliases;
mod alloc;
mod assets;
mod basics;
mod borrow;
mod closure;
mod collections;
mod derived;
mod ffi;
mod generic;
mod half;
mod literals;
mod modes;
mod parallel;
mod pattern;
mod pipeline_names;
mod pipelines;
mod projection;
mod tables;
mod threads;
mod traits;
mod try_operator;
mod variants_and_patterns;

mod sweep {
    /// Every test of the type checker has a counterpart in
    /// `compiler/tests/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_type_checker_test() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read_folder = |folder: &str, suffix: &str| -> Vec<String> {
            let mut paths: Vec<_> = std::fs::read_dir(root.join(folder))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.to_string_lossy().ends_with(suffix))
                .collect();
            paths.sort();
            paths
                .iter()
                .map(|path| std::fs::read_to_string(path).unwrap())
                .collect()
        };
        let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
        let mut rust = read_folder("src/typecheck/tests", ".rs");
        rust.push(read("src/integer/tests.rs"));
        let mut struck = read_folder("compiler/tests/typecheck", ".tests.sr");
        struck.push(read("compiler/tests/typecheck.tests.sr"));
        struck.push(read("compiler/tests/integer.tests.sr"));
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = crate::driver::stage_compare::missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::typecheck_text;
    use crate::driver::stage_compare::{compare_projects, project_inputs, struck_compiler};

    /// The Struck type checker of `compiler/` (04 §11.01.01), built
    /// natively, gives the output and diagnostics of this one, after its
    /// elaboration of the tree, on every conformance fixture, package and
    /// example and on `compiler/`.
    #[test]
    fn accepts_the_struck_type_checker_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "typecheck", &roots, |root| {
            crate::driver::on_large_stack(|| typecheck_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck type checker differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}

trait Check {
    /// Runs the full pipeline; the output carries every diagnostic,
    /// including ownership and FFI.
    fn check(&self) -> TypeCheckOutput;
}

impl Check for TempProject {
    fn check(&self) -> TypeCheckOutput {
        let project = load_project(self.path()).unwrap();
        let mut resolved = resolve_project(&project);
        assert!(
            resolved.diagnostics.is_empty(),
            "{:?}",
            resolved.diagnostics
        );
        let analysis = crate::driver::analyze(&mut resolved);
        TypeCheckOutput {
            diagnostics: analysis.diagnostics,
            ..analysis.types
        }
    }
}

// Add a helper that resolves without asserting (for diagnostics tests)
impl TempProject {
    fn resolve_only(&self) -> crate::resolver::ResolvedProject {
        let project = load_project(&self.0).expect("load temp project");
        resolve_project(&project)
    }
}

// A field reached through a `mut` parameter is writable.
const BOX_TYPE: &str = "type Bin = { v: i32; }";

// Generics.
const GENERIC_TYPES: &str = "type Pair<T, U = i32> = { first: T; second: U; }\
     type Maybe<T> = | Some { value: T } | Nothing;\
     @dyn trait Area = { let area(this): f32; }\
     type Plain = { value: i32; shape: Box<dyn Area>; }";

/// Forty records, each holding the one before it twice: a walk that
/// decides each part again takes 2^40 steps (01 §05.04.07, 03 §10.01).
pub(super) fn doubling_types(bottom: &str) -> String {
    let mut types = format!("type T0 = {{ x: {bottom}; }}\n");
    for level in 1..=40 {
        let below = level - 1;
        types.push_str(&format!(
            "type T{level} = {{ a: T{below}; b: T{below}; }}\n"
        ));
    }
    types
}

/// The instantiations of the generic named `name`, as displayed argument
/// lists.
fn instantiations_of(checked: &TypeCheckOutput, name: &str) -> Vec<Vec<String>> {
    checked
        .instantiations
        .iter()
        .filter(|instantiation| match &instantiation.generic {
            Generic::Symbol(key) => key.name == name,
            Generic::Local(_) | Generic::Method(_) => false,
        })
        .map(|instantiation| {
            instantiation
                .arguments
                .iter()
                .map(|argument| format!("{argument:?}"))
                .collect()
        })
        .collect()
}

// Traits and `impl Trait for Type`.
const TRAITS: &str = "type Circle = { radius: f32; }\
     type Counter = { count: i32; }\
     type Meters = { value: f32; }\
     trait Shape2d = { let area(this): f32; }\
     trait Stream = { type Item; let next(mut this): Option<Self.Item>; }\
     trait Convert<T> = { let from(move value: T): Self; }";

// `Fn` bounds pass functions and closures to
// generic code.
const FN_GENERICS: &str = "let apply<F: Fn(i32) -> i32>(move f: F, x: i32): i32 { return f(x); }\
     let twice<F>(move f: F, x: i32): i32 where F: Fn(i32) -> i32 { return f(f(x)); }\
     let map<T, U, F: Fn(move T) -> U>(move x: T, move f: F): U { return f(move x); }\
     let inc(x: i32): i32 { return x + 1; }";

// Generic impls, generic methods, blanket impls,
// `where` predicates on other types, and `Copy` for generic types.
const GENERIC_IMPLS: &str = "type Pair<T> = { a: T; b: T; }\
     trait Echo = { let echo(this): char; }\
     trait Loud = { let loud(this): char; }\
     impl<T> Pair<T> = { let first(move this: Self): T; let make(move a: T, move b: T): Self; let pick<U>(this, move other: U): U; }\
     impl i32 = { when Echo; }\
     impl<T: Echo> Pair<T> = { when Echo; }\
     impl<T: Echo> T = { when Loud; }";

const GENERIC_IMPL_BODIES: &str = "impl<T> Pair<T> = {\
        let first(move this: Self) { return this.a; }\
        let make(a, b) { return Pair { a: a; b: b; }; }\
        let pick<U>(this, other) { return other; }\
     }\
     impl i32 = { when Echo { let echo(this) { return 'n'; } } }\
     impl<T: Echo> Pair<T> = { when Echo { let echo(this) { return this.a.echo(); } } }\
     impl<T: Echo> T = { when Loud { let loud(this) { return this.echo(); } } }\
     let print<T: Echo>(value: T): char { return value.echo(); }";

// Local inference across closures, match arms,
// generic calls and trait constraints.
const INFERENCE: &str = "type Color = | Red | Green;\
     type Maybe<T> = | Some { value: T } | None;\
     type Other = | Thing;\
     trait Echo = { let echo(this): char; }\
     impl i32 = { when Echo; }";

const INFERENCE_BODIES: &str = "impl i32 = { when Echo { let echo(this) { return 'n'; } } }\
     let applyTo<T, F: Fn(move T) -> T>(move f: F, move x: T): T { return f(move x); }\
     let id<T>(move x: T): T { return x; }\
     let takeM(move m: Maybe<i32>): i32 { return 0; }";
