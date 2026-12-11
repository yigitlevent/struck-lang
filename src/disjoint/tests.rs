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

/// The one fact `source` gives, checking the conflict stays O0004.
fn only(source: &str) -> DisjointnessFact {
    only_with("", source)
}

fn only_with(types: &str, source: &str) -> DisjointnessFact {
    let (facts, codes) = facts_with(types, source);
    assert!(codes.iter().all(|code| code == "O0004"), "{codes:?}");
    assert!(
        !codes.is_empty(),
        "a proof never removes the O0004: {codes:?}"
    );
    assert_eq!(facts.len(), 1, "one fact per conflict {facts:?}");
    facts.into_iter().next().unwrap()
}

fn proven(source: &str, pattern: Pattern) {
    let fact = only(source);
    assert_eq!(fact.proof, Proof::Proven, "{source}: {fact:?}");
    assert_eq!(fact.pattern, Some(pattern), "{source}: {fact:?}");
}

fn unknown(source: &str) -> DisjointnessFact {
    let fact = only(source);
    assert_eq!(fact.proof, Proof::Unknown, "{source}: {fact:?}");
    assert_eq!(fact.pattern, None, "{source}: {fact:?}");
    fact
}

// Each listed pattern proves its pair, and the conflict
// is still O0004: a proof is a fact, never an acceptance.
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
        "let f(mut v: Vec<i32>, k: usize, n: usize) { let a: ViewMut<Slice<i32>> = v[0..k]; let b: Slice<i32> = v[k..n]; use2(a, b); }",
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

// Adversarial: every pair that may overlap, or that the listed patterns
// don't cover, is unknown.
#[test]
fn rejects_pairs_no_listed_pattern_proves() {
    // The same index, and unrelated indexes.
    unknown("let f(mut v: Vec<i32>, i: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i]; use2(a, b); }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j]; use2(a, b); }");
    unknown("let f(mut v: Vec<i32>, i: usize, j: usize) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[j + 1]; use2(a, b); }");
    // Overlapping ranges, and an element inside a range.
    unknown("let f(mut v: Vec<i32>, k: usize) { let a: ViewMut<Slice<i32>> = v[0..k + 1]; let b: Slice<i32> = v[k..k + 2]; use2(a, b); }");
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
    // Declared in a loop: each iteration has its own `i`, and a borrow of
    // an earlier one may still be live.
    unknown(
        "let f(mut v: Vec<i32>, n: usize) { for (let mut i = 0; i < n; i += 1) { let a: ViewMut<i32> = v[i]; let b: View<i32> = v[i + 1]; use2(a, b); } }",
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
            Index::Range(..) => "ViewMut<Slice<i32>>",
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
// an `i != j` guard, a pair the prover calls disjoint never shares an
// element for any values of `i` and `j` the guard lets through.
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
        cases.push((first, second, guarded));
    }
    let mut source = String::new();
    for (case, (first, second, guarded)) in cases.iter().enumerate() {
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
        source.push_str(&format!(
            "let f{case}(mut v: Vec<i32>, i: usize, j: usize) {{ {body} }}"
        ));
    }
    let (facts, _) = facts(&source);
    let mut proofs = 0;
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
        let (first, second, guarded) = cases[case];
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
        proofs >= 5,
        "the cases must exercise proofs: {proofs} of {}",
        facts.len()
    );
}
