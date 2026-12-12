use super::*;
use crate::driver::{check_project, on_large_stack};
use crate::project::load_project;
use crate::test_support::TempProject;

/// `use2` keeps both borrows live to the end, so the checker reports their
/// conflict.
const USE2: &str = "let use2<A, B>(move a: A, move b: B): unit { }";

/// The facts for the conflicts in `main.sr`, and its diagnostic codes.
fn facts(source: &str) -> (Vec<DisjointnessFact>, Vec<String>) {
    facts_with("", source)
}

fn facts_with(types: &str, source: &str) -> (Vec<DisjointnessFact>, Vec<String>) {
    let project = TempProject::with_files("disjoint", types, &format!("{USE2}{source}"));
    let loaded = load_project(project.path()).unwrap();
    on_large_stack(move || {
        let checked = check_project(loaded);
        let whole = SourceRange {
            path: "src/main.sr".to_owned(),
            start_byte: 0,
            end_byte: u32::MAX,
        };
        let codes = checked
            .analysis
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.clone())
            .collect();
        (index_disjointness(&checked, &whole), codes)
    })
}

/// The one fact `source` gives, with its diagnostic codes.
fn only(source: &str) -> (DisjointnessFact, Vec<String>) {
    let (facts, codes) = facts_with("", source);
    assert_eq!(facts.len(), 1, "one fact per pair {source}: {facts:?}");
    (facts.into_iter().next().unwrap(), codes)
}

/// A proven pair is accepted (07 §16.03).
fn proven(source: &str, pattern: Pattern) {
    let (fact, codes) = only(source);
    assert_eq!(fact.proof, Proof::Proven, "{source}: {fact:?}");
    assert_eq!(fact.pattern, Some(pattern), "{source}: {fact:?}");
    assert!(
        codes.is_empty(),
        "a proven pair is accepted: {source}: {codes:?}"
    );
}

/// An unknown pair is O0004.
fn unknown(source: &str) -> DisjointnessFact {
    let (fact, codes) = only(source);
    assert_eq!(fact.proof, Proof::Unknown, "{source}: {fact:?}");
    assert_eq!(fact.pattern, None, "{source}: {fact:?}");
    assert!(
        !codes.is_empty() && codes.iter().all(|code| code == "O0004"),
        "an unknown pair is O0004: {source}: {codes:?}"
    );
    fact
}

// Each listed pattern proves its pair, and the pair is accepted.
#[test]
fn accepts_a_proof_for_each_listed_pattern() {
    proven(
        "let f(mut v: Vec<i32>) { let a: ViewMut<i32> = v[0]; let b: View<i32> = v[2]; use2(a, b); }",
        Pattern::DistinctConstants,
    );
    proven(
        "let f(mut v: Vec<i32>, i: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i + 1]; use2(a, b); }",
        Pattern::ConstantOffset,
    );
    proven(
        "let f(mut v: Vec<i32>, i: usize) { let a: ViewMut<i32> = v[i + 2]; let b: View<i32> = v[i - 1]; use2(a, b); }",
        Pattern::ConstantOffset,
    );
    proven(
        "let f(mut v: Vec<i32>, k: usize, n: usize) { let a: SliceMut<i32> = v[0..k]; let b: Slice<i32> = v[k..n]; use2(a, b); }",
        Pattern::SplitRanges,
    );
    proven(
        "let f(mut v: Vec<i32>, i: usize, n: usize) { let a: ViewMut<i32> = v[i]; let b: Slice<i32> = v[i + 1..n]; use2(a, b); }",
        Pattern::SplitRanges,
    );
    proven(
        "let f(mut v: Array<i32, 8>, i: usize, j: usize) { if (i != j) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }",
        Pattern::GuardedInequality,
    );
    proven(
        "let f(mut v: Vec<i32>, i: usize, j: usize, go: bool) { if (go && j != i) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }",
        Pattern::GuardedInequality,
    );
    proven(
        "let f(mut v: Vec<i32>, i: usize, j: usize) { if (i == j) { } else { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }",
        Pattern::GuardedInequality,
    );
    // A nested index: the inner level proves it.
    proven(
        "let f(mut v: Vec<Vec<i32>>, k: usize, i: usize) { let a: ViewMut<i32> = v[k][i]; let b: View<i32> = v[k][i + 1]; use2(a, b); }",
        Pattern::ConstantOffset,
    );
}

// A loop index is steady inside one iteration: both borrows end before
// the back edge, where the index changes (07 §16.03 "Steady variables").
#[test]
fn accepts_a_loop_index_and_an_offset() {
    proven(
        "let f(mut v: Vec<i32>, n: usize) { let mut i: usize = 0; while (i + 1 < n) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i + 1]; use2(a, b); i = i + 1; } }",
        Pattern::ConstantOffset,
    );
    proven(
        "let f(mut v: Vec<i32>, n: usize) { for (let mut i = 0; i < n; i += 1) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i + 1]; use2(a, b); } }",
        Pattern::ConstantOffset,
    );
    proven(
        "let f(mut v: Vec<i32>, n: usize) { for (let i in 0..n) { let a: ViewMut<i32> = v[i + 1]; let b: View<i32> = v[i]; use2(a, b); } }",
        Pattern::ConstantOffset,
    );
    // A guard inside the loop, re-tested each iteration.
    proven(
        "let f(mut v: Vec<i32>, n: usize, j: usize) { for (let i in 0..n) { if (i != j) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } } }",
        Pattern::GuardedInequality,
    );
}

// Adversarial: a loop index that changes between the borrows, or a view
// that outlives its iteration, is unknown.
#[test]
fn rejects_a_loop_index_that_may_change_between_the_borrows() {
    // The view of `v[i + 1]` is read on the next iteration, where `v[i]`
    // is that element.
    let fact = unknown(
        "let f(mut v: Vec<i32>, n: usize): i32 { let mut keep: View<i32> = v[0]; let mut total: i32 = 0; for (let mut i = 0; i < n; i += 1) { total = total + keep; keep = v[i + 1]; let a: ViewMut<i32> = v[i]; use2(a, 0); } return total; }",
    );
    assert!(fact.evidence.contains("next iteration"), "{fact:?}");
    // `i` changes between the two borrows.
    let fact = unknown(
        "let f(mut v: Vec<i32>, n: usize) { let mut i: usize = 0; while (i + 1 < n) { let a: ViewMut<i32> = v[i + 1]; i = i + 1; let b: View<i32> = v[i]; use2(a, b); } }",
    );
    assert!(
        fact.evidence.contains("`i`"),
        "names the variable: {fact:?}"
    );
    // A guard whose variable changes inside the guarded block.
    unknown(
        "let f(mut v: Vec<i32>, n: usize, j: usize) { let mut i: usize = 0; if (i != j) { while (i < n) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); i = i + 1; } } }",
    );
    // Lent `mut` between the borrows, or changed by a lambda.
    unknown(
        "let bump(mut k: usize) { k = k + 1; } let f(mut v: Vec<i32>, n: usize) { let mut i: usize = 0; let a: ViewMut<i32> = v[i + 1]; bump(mut i); let b: View<i32> = v[i]; use2(a, b); }",
    );
}

// Adversarial: every pair that may overlap, or that the listed patterns
// don't cover, is unknown.
#[test]
fn rejects_pairs_no_listed_pattern_proves() {
    // The same index, and unrelated indexes.
    unknown("let f(mut v: Vec<i32>, i: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i]; use2(a, b); }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j + 1]; use2(a, b); }");
    // Overlapping ranges, and an element inside a range.
    unknown("let f(mut v: Vec<i32>, k: usize) { let a: SliceMut<i32> = v[0..k + 1]; let b: Slice<i32> = v[k..k + 2]; use2(a, b); }");
    unknown("let f(mut v: Vec<i32>, i: usize, n: usize) { let a: ViewMut<i32> = v[i]; let b: Slice<i32> = v[i..n]; use2(a, b); }");
    // A variable that may change between the two borrows: `k + 1` then
    // `k` after `k += 1` is the same element.
    let fact = unknown(
        "let f(mut v: Vec<i32>, i: usize) { let mut k = i; let a: ViewMut<i32> = v[k + 1]; k += 1; let b: View<i32> = v[k]; use2(a, b); }",
    );
    assert!(
        fact.evidence.contains("`k`"),
        "names the variable: {fact:?}"
    );
    // A guard that doesn't hold where the borrows are, or doesn't say
    // they differ.
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { if (i != j) { } else { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize, go: bool) { if (go || i != j) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { let a: ViewMut<i32> = v[i]; if (i != j) { let b: View<i32> = v[j]; use2(a, b); } }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { if (i != j + 1) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); } }");
}

// A user type's `Index` impl may give the same element for two indexes, so
// only `Vec`, `Array` and `Slice` (a table column too) have proofs.
#[test]
fn rejects_proofs_through_a_user_index_impl() {
    let (facts, _) = facts_with(
        "type Grid = { a: i32; }\
         impl Grid = { when Index<usize> { type Output = i32; let index(this, at: usize): View<i32>; } }\
         impl Grid = { when IndexMut<usize> { type Output = i32; let indexMut(mut this, at: usize): ViewMut<i32>; } }",
        "impl Grid = { when Index<usize> { let index(this, at) { return this.a; } } }\
         impl Grid = { when IndexMut<usize> { let indexMut(this, at) { return this.a; } } }\
         let f(mut g: Grid) { let a: ViewMut<i32> = g[0]; let b: View<i32> = g[1]; use2(a, b); }",
    );
    assert!(
        !facts.is_empty() && facts.iter().all(|fact| fact.proof == Proof::Unknown),
        "{facts:?}"
    );
}

/// A small index expression over `i`, `j` and constants, for the property
/// test.
#[derive(Clone, Copy, Debug)]
enum Term {
    Var(usize, i64),
    Constant(i64),
}

#[derive(Clone, Copy, Debug)]
enum Index {
    Element(Term),
    Range(Term, Term),
}

const VARS: [&str; 2] = ["i", "j"];

impl Term {
    fn text(self) -> String {
        match self {
            Term::Var(var, 0) => VARS[var].to_owned(),
            Term::Var(var, c) if c > 0 => format!("{} + {c}", VARS[var]),
            Term::Var(var, c) => format!("{} - {}", VARS[var], -c),
            Term::Constant(c) => c.to_string(),
        }
    }

    /// The value, or `None` when computing it aborts (below zero).
    fn value(self, values: [i64; 2]) -> Option<i64> {
        let value = match self {
            Term::Var(var, c) => values[var] + c,
            Term::Constant(c) => c,
        };
        (value >= 0).then_some(value)
    }
}

impl Index {
    fn text(self) -> String {
        match self {
            Index::Element(term) => term.text(),
            Index::Range(low, high) => format!("{}..{}", low.text(), high.text()),
        }
    }

    /// The type of a writable view of the indexed place.
    fn view_mut(self) -> &'static str {
        match self {
            Index::Element(_) => "ViewMut<i32>",
            Index::Range(..) => "SliceMut<i32>",
        }
    }

    /// The type of a read view of the indexed place.
    fn view(self) -> &'static str {
        match self {
            Index::Element(_) => "View<i32>",
            Index::Range(..) => "Slice<i32>",
        }
    }

    /// The elements `[low, high)`, or `None` when the index aborts.
    fn span(self, values: [i64; 2]) -> Option<(i64, i64)> {
        match self {
            Index::Element(term) => term.value(values).map(|at| (at, at + 1)),
            Index::Range(low, high) => {
                let (low, high) = (low.value(values)?, high.value(values)?);
                (low <= high).then_some((low, high))
            }
        }
    }
}

// Soundness, property-based: for random pairs of indexes, with and without
// an `i != j` guard, in straight code and with `i` a loop index, a pair
// the prover calls disjoint never shares an element for any values of `i`
// and `j` the guard lets through (in one iteration, for a loop).
#[test]
fn accepts_only_sound_proofs_for_random_index_pairs() {
    let mut seed: u64 = std::env::var("STRUCK_DISJOINT_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(0x5eed);
    let mut next = |bound: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % bound
    };
    let term = |next: &mut dyn FnMut(u64) -> u64| match next(3) {
        0 => Term::Constant(next(4) as i64),
        _ => Term::Var(next(2) as usize, next(5) as i64 - 2),
    };
    let mut cases = Vec::new();
    for _ in 0..48 {
        let index = |next: &mut dyn FnMut(u64) -> u64| match next(3) {
            0 => Index::Range(term(next), term(next)),
            _ => Index::Element(term(next)),
        };
        let first = index(&mut next);
        let second = index(&mut next);
        let guarded = next(2) == 0;
        let looped = next(2) == 0;
        cases.push((first, second, guarded, looped));
    }
    let mut source = String::new();
    for (case, (first, second, guarded, looped)) in cases.iter().enumerate() {
        let body = format!(
            "let a: {} = v[{}]; let b: {} = v[{}]; use2(a, b);",
            first.view_mut(),
            first.text(),
            second.view(),
            second.text()
        );
        let body = if *guarded {
            format!("if (i != j) {{ {body} }}")
        } else {
            body
        };
        // In a loop, `i` is the loop index: one value per iteration.
        if *looped {
            source.push_str(&format!(
                "let f{case}(mut v: Vec<i32>, j: usize) {{ for (let mut i: usize = 0; i < 6; i += 1) {{ {body} }} }}"
            ));
        } else {
            source.push_str(&format!(
                "let f{case}(mut v: Vec<i32>, i: usize, j: usize) {{ {body} }}"
            ));
        }
    }
    let (facts, _) = facts(&source);
    let mut proofs = 0;
    let mut looped_proofs = 0;
    for fact in &facts {
        if fact.proof != Proof::Proven {
            continue;
        }
        proofs += 1;
        // The file starts with `USE2`, so ranges count from there.
        let file = format!("{USE2}{source}");
        let case = file[..fact.range.start_byte as usize]
            .matches("let f")
            .count()
            - 1;
        let (first, second, guarded, looped) = cases[case];
        looped_proofs += usize::from(looped);
        for i in 0..6 {
            for j in 0..6 {
                if guarded && i == j {
                    continue;
                }
                let (Some(a), Some(b)) = (first.span([i, j]), second.span([i, j])) else {
                    continue;
                };
                let overlap = a.0.max(b.0) < a.1.min(b.1);
                assert!(
                    !overlap,
                    "f{case}: `{}` and `{}` share an element at i={i}, j={j}, but {fact:?}",
                    first.text(),
                    second.text()
                );
            }
        }
    }
    eprintln!("disjointness: {proofs} proofs of {} conflicts", facts.len());
    assert!(
        looped_proofs >= 2,
        "loop cases must prove some pairs: {looped_proofs}"
    );
    assert!(
        proofs >= 5,
        "the cases must exercise proofs: {proofs} of {}",
        facts.len()
    );
}
