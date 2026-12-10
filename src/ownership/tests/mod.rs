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
     impl Add for Vec2 = { type Output = Vec2; let add(move this: Self, move other: Self): Vec2; }\
     impl Neg for Vec2 = { type Output = Vec2; let neg(move this: Self): Vec2; }\
     impl Eq for Version = { let eq(this, other: Self): bool; }\
     impl Ord for Version = { let cmp(this, other: Self): Ordering; }\
     impl Index<i32> for Rows = { type Output = Vec2; let index(this, at: i32): View<Vec2>; }";

const OPERATOR_TYPES: &str = "impl Add for Vec2 = { let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; } }\
     impl Neg for Vec2 = { let neg(this) { return Vec2 { x: -this.x; y: -this.y; }; } }\
     impl Eq for Version = { let eq(this, other) { return this.major == other.major; } }\
     impl Ord for Version = { let cmp(this, other) { return Ordering.Equal; } }\
     impl Index<i32> for Rows = { let index(this, at) { return this.first; } }";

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
