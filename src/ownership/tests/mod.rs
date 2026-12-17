use super::test_helpers::*;
use super::*;
use crate::driver::analyze;
use crate::project::load_project;
use crate::resolver::resolve_project;
use crate::test_support::TempProject;

mod alloc;
mod basics;
mod borrow;
mod closure;
mod collections;
mod destructor;
mod generic;
mod method_fields;
mod ownership;
mod parallel;
mod pattern;
mod pipelines;
mod sequences;
mod tables;
mod traits;
mod try_operator;

// `from` clauses on returned borrows (02 §06.01, rules 1, 2 and 4).
const PICK_TYPES: &str = "type P = { x: i32; }";

const PICK_SOURCE: &str = "let read(p: P): i32 { return p.x; }\
     let pick(a: P, b: P, first: bool): View<P> { if (first) { return a; } return b; }";

// An operator on a user type is a static call of its
// trait's method. Arithmetic and negation take operands by value; `==` and
// `<` borrow them; `g[i]` reads through the reference `Index` gives.
const OPERATOR_TYPES_TYPES: &str = "type Vec2 = { x: f32; y: f32; }\
     type Version = { major: i32; }\
     type Rows = { first: Vec2; }\
     impl Vec2 = { when Add { type Output = Vec2; } }\
     impl Vec2 = { when Neg { type Output = Vec2; } }\
     impl Version = { when Eq; }\
     impl Version = { when Ord; }\
     impl Rows = { when Index<i32> { type Output = Vec2; } }";

const OPERATOR_TYPES: &str = "impl Vec2 = { when Add { let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; } } }\
     impl Vec2 = { when Neg { let neg(this) { return Vec2 { x: -this.x; y: -this.y; }; } } }\
     impl Version = { when Eq { let eq(this, other) { return this.major == other.major; } } }\
     impl Version = { when Ord { let cmp(this, other) { return Ordering.Equal; } } }\
     impl Rows = { when Index<i32> { let index(this, at) { return this.first; } } }";

fn operator_codes(body: &str) -> Vec<String> {
    check_source(OPERATOR_TYPES_TYPES, &format!("{OPERATOR_TYPES}{body}"))
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

// A by-value binding in a match arm moves its payload field
// out of the scrutinee.
fn payload_moves(body: &str) -> Vec<Diagnostic> {
    check_source(
        "type Bin = { value: i32; }\
         type Holder = | Full { bin: Bin; n: i32 } | Empty;",
        &format!(
            "let take(move value: Bin) {{ }}\
         let read(value: Bin): i32 {{ return value.value; }}\
         let main() {{ let h = Holder.Full {{ bin: Bin {{ value: 1 }}; n: 2; }}; {body} }}"
        ),
    )
}

mod sweep {
    /// Every test of the ownership pass has a counterpart in
    /// `compiler/tests/ownership/` (04 §11.01.01).
    #[test]
    fn accepts_a_struck_counterpart_of_every_ownership_test() {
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
        let rust = read_folder("src/ownership/tests", ".rs");
        let struck = read_folder("compiler/tests/ownership", ".tests.sr");
        let rust: Vec<&str> = rust.iter().map(String::as_str).collect();
        let struck: Vec<&str> = struck.iter().map(String::as_str).collect();
        let missing = crate::driver::stage_compare::missing_counterparts(&rust, &struck);
        assert!(
            missing.is_empty(),
            "tests with no Struck counterpart: {missing:?}"
        );
    }

    use crate::driver::stage::ownership_text;
    use crate::driver::stage_compare::{compare_projects, project_inputs, struck_compiler};

    /// The Struck ownership pass of `compiler/` (04 §11.01.01), built
    /// natively, gives the facts, drops and diagnostics of this one on every
    /// conformance fixture, package and example and on `compiler/`.
    #[test]
    fn accepts_the_struck_ownership_pass_equal_to_this_one() {
        let Some(compiler) = struck_compiler() else {
            return;
        };
        let roots = project_inputs();
        let failures = compare_projects(&compiler.path, "ownership", &roots, |root| {
            crate::driver::on_large_stack(|| ownership_text(root))
        });
        assert!(
            failures.is_empty(),
            "the Struck ownership pass differs on {} of {} projects:\n{}",
            failures.len(),
            roots.len(),
            failures.join("\n")
        );
    }
}
