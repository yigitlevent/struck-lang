//! Property test for table mutation.
//!
//! Each case is a random sequence of table operations, written as a Struck
//! function. A Rust model runs the same sequence. After every operation the
//! Struck code checks, against the model's values:
//!
//! - the row count, and that every column has that many entries;
//! - that each row's fields still belong together (`health` is `id * 10`,
//!   `position` is `{ x: id; y: 0 }`), read both by column and by row view;
//! - the order of the rows (a hash of the `id` column);
//! - what every handle finds.
//!
//! The `try` forms run with no budget, so they succeed; their failure
//! paths and the aborts have their own tests in `tests/`.
//!
//! A case returns the number of the first step that disagrees, or 0. The
//! generator is seeded, so a failure reproduces from the seed.
//! `STRUCK_FUZZ_CASES` sets how many cases run (default 200);
//! `STRUCK_FUZZ_SEED` changes the seed.

use super::tests::returns;
use crate::test_support::{fuzz_cases, Rng};

/// Cases per program: one project check covers this many.
const BATCH: usize = 10;

/// Operations per case.
const STEPS: usize = 16;

const TYPES: &str = "type Vec2 = { x: i32; y: i32; } impl Vec2 = { when Copy; }\
     @handles table Player { id: i32; position: Vec2; health: i32; }";

/// `make(n)` builds row `n`. `check(t)` returns the hash of the `id` column
/// in row order, or -1 if a row's fields don't belong together or a column's
/// length differs from the table's. `id` and `gone` read what a handle
/// lookup or `removeHandle` gave, 0 for none.
const HELPERS: &str = "let make(n: i32): Player { return Player { id: n; position: Vec2 { x: n; y: 0; }; health: n * 10; }; }\
     let id(found: Option<Row<Player>>): i32 { return match (found) { Some { value: r } => { r.id } None => { 0 } }; }\
     let gone(move found: Option<Player>): i32 { return match (found) { Some { value: p } => { p.id } None => { 0 } }; }\
     let done(move r: Result<unit, AllocError<Player>>): i32 { return match (r) { Result.Ok ok => { 1 } Result.Err err => { 0 } }; }\
     let extended(move r: Result<unit, AllocError<Table<Player>>>): i32 { return match (r) { Result.Ok ok => { 1 } Result.Err err => { 0 } }; }\
     let check(t: Table<Player>): i32 {\
       let n: usize = Table.len(t);\
       if (Slice.len(t.id) != n || Slice.len(t.health) != n || Slice.len(t.position) != n) { return 0 - 1; }\
       let mut i: usize = 0;\
       let mut h = 0;\
       while (i < n) {\
         let v = t.id[i];\
         if (t.health[i] != v * 10 || t.position[i].x != v || t.position[i].y != 0) { return 0 - 1; }\
         let r = Table.row(t, i);\
         if (r.health != v * 10 || r.position.x != v) { return 0 - 1; }\
         h = (h * 7 + v) % 1000003;\
         i += 1;\
       }\
       return h;\
     }";

/// The model: row ids in order, and the row id each handle was made for.
struct Model {
    rows: Vec<i32>,
    handles: Vec<i32>,
    next: i32,
}

impl Model {
    fn fresh(&mut self) -> i32 {
        self.next += 1;
        self.next
    }

    fn hash(&self) -> i64 {
        self.rows
            .iter()
            .fold(0, |h, &v| (h * 7 + i64::from(v)) % 1_000_003)
    }

    /// What handle `j` finds: its row's id while the row is in the table.
    /// Ids are never reused, so a removed row's id is gone for good.
    fn finds(&self, j: usize) -> i32 {
        let v = self.handles[j];
        if self.rows.contains(&v) {
            v
        } else {
            0
        }
    }
}

/// One case: a Struck function `case{k}` and the operations it ran.
fn case(rng: &mut Rng, k: usize) -> (String, Vec<String>) {
    let mut model = Model {
        rows: Vec::new(),
        handles: Vec::new(),
        next: 0,
    };
    let mut body = String::new();
    let mut ops = Vec::new();
    for s in 1..=STEPS {
        let len = model.rows.len();
        let op = match rng.below(16) {
            0 | 1 => {
                let n = model.fresh();
                model.rows.push(n);
                format!("Table.push(mut t, make({n}));")
            }
            2 | 3 => {
                let n = model.fresh();
                let j = model.handles.len();
                model.rows.push(n);
                model.handles.push(n);
                format!("let h{j} = Table.pushHandle(mut t, make({n}));")
            }
            4 => {
                let n = model.fresh();
                let i = rng.below(len + 1);
                model.rows.insert(i, n);
                format!("Table.insert(mut t, {i}, make({n}));")
            }
            5 if len > 0 => {
                let i = rng.below(len);
                let v = model.rows.remove(i);
                format!(
                    "let r{s} = Table.remove(mut t, {i}); if (r{s}.id != {v}) {{ return {s}; }}"
                )
            }
            6 if len > 0 => {
                let i = rng.below(len);
                let v = model.rows.swap_remove(i);
                format!("let r{s} = Table.swapRemove(mut t, {i}); if (r{s}.id != {v}) {{ return {s}; }}")
            }
            7 if !model.handles.is_empty() => {
                let j = rng.below(model.handles.len());
                let v = model.finds(j);
                if let Some(at) = model.rows.iter().position(|&row| row == v) {
                    model.rows.swap_remove(at);
                }
                format!("if (gone(Table.removeHandle(mut t, h{j})) != {v}) {{ return {s}; }}")
            }
            8 => {
                let m = 2 + rng.below(3) as i32;
                if rng.below(2) == 0 {
                    model.rows.sort_by_key(|&v| v % m);
                    format!("Table.sortBy(mut t, (r: Row<Player>) => {{ return r.id % {m}; }});")
                } else {
                    model.rows.sort_by_key(|&v| -(v % m));
                    format!(
                        "Table.sortBy(mut t, (r: Row<Player>) => {{ return 0 - r.id % {m}; }});"
                    )
                }
            }
            9 => {
                let m = 2 + rng.below(3) as i32;
                let r = rng.below(m as usize) as i32;
                model.rows.retain(|&v| v % m != r);
                format!("Table.retain(mut t, (r: Row<Player>) => {{ return r.id % {m} != {r}; }});")
            }
            10 => {
                let count = rng.below(4);
                let mut text = format!("let mut o{s}: Table<Player> = Table.new();");
                for _ in 0..count {
                    let n = model.fresh();
                    model.rows.push(n);
                    // A donor's handles belong to it: they don't carry over.
                    text += &format!(" let d{s}x{n} = Table.pushHandle(mut o{s}, make({n}));");
                }
                if rng.below(2) == 0 {
                    text + &format!(" Table.extend(mut t, move o{s});")
                } else {
                    text + &format!(
                        " if (extended(Table.tryExtend(mut t, move o{s})) != 1) {{ return {s}; }}"
                    )
                }
            }
            11 => {
                let count = rng.below(4);
                let mut text = format!("let mut v{s}: Vec<Player> = Vec.new();");
                for _ in 0..count {
                    let n = model.fresh();
                    model.rows.push(n);
                    text += &format!(" Vec.push(mut v{s}, make({n}));");
                }
                text + &format!(" Table.extendRows(mut t, move v{s});")
            }
            12 => {
                let n = model.fresh();
                model.rows.push(n);
                format!("if (done(Table.tryPush(mut t, make({n}))) != 1) {{ return {s}; }}")
            }
            13 => {
                let n = model.fresh();
                let i = rng.below(len + 1);
                model.rows.insert(i, n);
                format!("if (done(Table.tryInsert(mut t, {i}, make({n}))) != 1) {{ return {s}; }}")
            }
            14 => {
                let n = model.fresh();
                let j = model.handles.len();
                model.rows.push(n);
                model.handles.push(n);
                format!(
                    "let h{j} = match (Table.tryPushHandle(mut t, make({n}))) {{ Result.Ok ok => {{ ok.value }} \
                     Result.Err err => {{ Table.pushHandle(mut t, make(0)) }} }};"
                )
            }
            _ => {
                if rng.below(4) == 0 {
                    model.rows.clear();
                    "Table.clear(mut t);".to_string()
                } else {
                    format!("Table.reserve(mut t, {});", rng.below(8))
                }
            }
        };
        body += &op;
        ops.push(op);
        body += &format!(
            " if (Table.len(t) != {} || check(t) != {}) {{ return {s}; }}",
            model.rows.len(),
            model.hash()
        );
        for j in 0..model.handles.len() {
            body += &format!(
                " if (id(Table.get(t, h{j})) != {}) {{ return {s}; }}",
                model.finds(j)
            );
        }
    }
    let function = format!(
        "let case{k}(): i32 {{ let mut t: Table<Player> = Table.new(); {body} return 0; }}"
    );
    (function, ops)
}

/// A table of a union (02 §07.01): one sub-table per variant.
const UNION_TYPES: &str =
    "table Item | Big { id: i32; weight: i32; } | Small { id: i32; } | Empty;";

/// `check(t)` hashes both id sub-tables in row order, or returns -1 if a
/// `Big` row's fields don't belong together.
const UNION_HELPERS: &str = "let done(move r: Result<unit, AllocError<Item>>): i32 { return match (r) { Result.Ok ok => { 1 } Result.Err err => { 0 } }; }\
     let check(t: Table<Item>): i32 {\
       let mut h = 0;\
       let mut i: usize = 0;\
       while (i < Table.len(t.Big)) {\
         let v = t.Big.id[i];\
         if (t.Big.weight[i] != v * 3) { return 0 - 1; }\
         h = (h * 7 + v) % 1000003;\
         i += 1;\
       }\
       for (let r in t.Small) { h = (h * 11 + r.id) % 1000003; }\
       return h;\
     }";

/// The model: each sub-table's ids in order, and the `Empty` count.
#[derive(Default)]
struct UnionModel {
    big: Vec<i32>,
    small: Vec<i32>,
    empty: usize,
    next: i32,
}

impl UnionModel {
    fn hash(&self) -> i64 {
        let h = self
            .big
            .iter()
            .fold(0, |h, &v| (h * 7 + i64::from(v)) % 1_000_003);
        self.small
            .iter()
            .fold(h, |h, &v| (h * 11 + i64::from(v)) % 1_000_003)
    }

    fn len(&self) -> usize {
        self.big.len() + self.small.len() + self.empty
    }
}

/// One case over a table of a union: a Struck function `case{k}`.
fn union_case(rng: &mut Rng, k: usize) -> (String, Vec<String>) {
    let mut model = UnionModel::default();
    let mut body = String::new();
    let mut ops = Vec::new();
    for s in 1..=STEPS {
        let op = match rng.below(10) {
            0 | 1 => {
                model.next += 1;
                let n = model.next;
                model.big.push(n);
                format!(
                    "Table.push(mut t, Item.Big {{ id: {n}; weight: {}; }});",
                    n * 3
                )
            }
            2 | 3 => {
                model.next += 1;
                let n = model.next;
                model.small.push(n);
                format!("if (done(Table.tryPush(mut t, Item.Small {{ id: {n}; }})) != 1) {{ return {s}; }}")
            }
            4 => {
                model.empty += 1;
                "Table.push(mut t, Item.Empty);".to_string()
            }
            5 if !model.big.is_empty() => {
                let i = rng.below(model.big.len());
                let v = model.big.remove(i);
                format!("let r{s} = Table.remove(mut t.Big, {i}); if (match (r{s}) {{ Item.Big b => {{ b.id }} Item.Small x => {{ 0 }} Item.Empty => {{ 0 }} }} != {v}) {{ return {s}; }}")
            }
            6 if !model.small.is_empty() => {
                let i = rng.below(model.small.len());
                model.small.swap_remove(i);
                format!("let r{s} = Table.swapRemove(mut t.Small, {i});")
            }
            7 => {
                model.small.clear();
                "Table.clear(mut t.Small);".to_string()
            }
            8 if rng.below(3) == 0 => {
                model.big.clear();
                model.small.clear();
                model.empty = 0;
                "Table.clear(mut t);".to_string()
            }
            _ => {
                let m = 2 + rng.below(3) as i32;
                model.big.retain(|&v| v % m != 0);
                format!(
                    "Table.retain(mut t.Big, (r: Row<Item.Big>) => {{ return r.id % {m} != 0; }});"
                )
            }
        };
        body += &op;
        ops.push(op);
        body += &format!(
            " if (Table.len(t) != {} || Table.len(t.Empty) != {} || check(t) != {}) {{ return {s}; }}",
            model.len(),
            model.empty,
            model.hash()
        );
    }
    let function =
        format!("let case{k}(): i32 {{ let mut t: Table<Item> = Table.new(); {body} return 0; }}");
    (function, ops)
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    #[test]
    fn accepts_random_table_operations_keeping_rows_and_handles_together() {
        let cases = fuzz_cases(200);
        let mut rng = Rng::from_env(0x7ab1_e5ee_d5a1_f00d);
        let seed = rng.0;
        // The batches are drawn first, in order, so a seed gives the same cases
        // however the runner spreads them.
        let mut batches = Vec::new();
        let mut done = 0;
        while done < cases {
            let count = BATCH.min(cases - done);
            let mut source = HELPERS.to_string();
            let mut main = String::from("let main(): i32 {");
            let mut traces = Vec::new();
            for k in 0..count {
                let (function, ops) = case(&mut rng, k);
                source += &function;
                traces.push(ops);
                main += &format!(
                    " let f{k} = case{k}(); if (f{k} != 0) {{ return {} + f{k}; }}",
                    (k + 1) * 1000
                );
            }
            source += &main;
            source += " return 0; }";
            batches.push((done, source, traces));
            done += count;
        }
        crate::test_support::for_each_fixture(
            &batches,
            |(first, ..)| format!("the batch from case {first}"),
            |(first, source, traces)| {
                let got = returns(TYPES, source);
                if got != "0" {
                    let code: usize = got.parse().unwrap_or(0);
                    let (k, step) = (code / 1000 - 1, code % 1000);
                    panic!(
                        "case {} (seed {seed:#x}) disagrees with the model at step {step}:\n{}",
                        first + k,
                        traces[k][..step.min(traces[k].len())].join("\n")
                    );
                }
            },
        );
    }

    #[test]
    fn accepts_random_union_table_operations_keeping_each_variant_together() {
        let cases = fuzz_cases(200);
        let mut rng = Rng::from_env(0x0a1e_7ab1_e5ee_d5a1);
        let seed = rng.0;
        // The batches are drawn first, in order, so a seed gives the same cases
        // however the runner spreads them.
        let mut batches = Vec::new();
        let mut done = 0;
        while done < cases {
            let count = BATCH.min(cases - done);
            let mut source = UNION_HELPERS.to_string();
            let mut main = String::from("let main(): i32 {");
            let mut traces = Vec::new();
            for k in 0..count {
                let (function, ops) = union_case(&mut rng, k);
                source += &function;
                traces.push(ops);
                main += &format!(
                    " let f{k} = case{k}(); if (f{k} != 0) {{ return {} + f{k}; }}",
                    (k + 1) * 1000
                );
            }
            source += &main;
            source += " return 0; }";
            batches.push((done, source, traces));
            done += count;
        }
        crate::test_support::for_each_fixture(
            &batches,
            |(first, ..)| format!("the batch from case {first}"),
            |(first, source, traces)| {
                let got = returns(UNION_TYPES, source);
                if got != "0" {
                    let code: usize = got.parse().unwrap_or(0);
                    let (k, step) = (code / 1000 - 1, code % 1000);
                    panic!(
                        "case {} (seed {seed:#x}) disagrees with the model at step {step}:\n{}",
                        first + k,
                        traces[k][..step.min(traces[k].len())].join("\n")
                    );
                }
            },
        );
    }
}
