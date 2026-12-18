//! Fuzzes SAI with mutated sources: no request may panic, whatever the
//! project contains.
//!
//! Each case mutates a real source (the conformance fixtures plus a few
//! seeds below), writes it to a project, and sends every SAI method a
//! request about it. The generator is seeded, so a failure reproduces from
//! its case number. `STRUCK_FUZZ_CASES` sets how many cases run (default
//! 64), and `STRUCK_FUZZ_SECONDS` runs cases for that long instead
//! (`scripts/fuzz.sh`); `STRUCK_FUZZ_SEED` changes the seed. A stack overflow aborts the
//! test binary without a report; the inputs that were running are then in
//! `struck-fuzz-case-<seed>-<case>.txt` in the system temp directory (seed
//! `default` without `STRUCK_FUZZ_SEED`), one file per case still running.

use super::*;
use crate::lexer::TokenKind;
use crate::source::SourceFile;
use crate::test_support::{fuzz_cases, fuzz_seconds, Rng, TempProject};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

/// Sources that reach features the fixtures don't: unions, patterns,
/// methods, lambdas, loops and compound assignment; and
/// traits with a `where` bound, `try` with a conversion, `@effects` on a
/// function and a `dyn Fn` with a pipeline, a reborrow, a `from` clause and a
/// `match` on an `Option`.
const SEEDS: &[(&str, &str)] = &[
    (
        "type Inner = | A | B;\
         type Shape = | Circle { radius: f32; } | { side: f32; } | 42 | \"GET\" | Dot;\
         type Outer = | Wrap { inner: Inner; size: i32; } | Empty;",
        "let area(s: Shape): f32 { return match (s) { Circle c => { c.radius } { side } => { side } 42 => { 1.0 } \"GET\" => { 2.0 } Dot => { 0.0 } }; }\
         let deep(o: Outer): i32 { return match (o) { Wrap { inner: Inner.A, size } => { size } Wrap { inner: Inner.B } => { 1 } Empty => { 0 } }; }",
    ),
    (
        "type Counter = { pub value: i32; }\
         impl Counter = { let add(mut this, n: i32): unit; let get(this): i32; }",
        "impl Counter = { let add(this, n) { this.value += n; } let get(this) { return this.value; } }\
         let main() { let mut c = Counter { value: 1; }; c.add(c.get()); let r = &mut c; r.add(2); let f = (x: i32) => x + c.value; }",
    ),
    (
        "type Bin = { value: i32; }",
        "let main(): i32 { let mut total = 0; let mut i = 0; while (i < 10) { total += i; i = i + 1; }; \
         for (x in items()) { total = total + x; }; let b = Bin { value: total; }; if (b.value > 3) { return 1; } else { return b.value; }; }\
         let items(): i32 { return 3; }",
    ),
    (
        "type Bin = { value: i32; }",
        "let apply(f: dyn Fn(i32) -> i32 @effects(io), x: i32): i32 { return f(x); }\
         let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 { let offset = 3; let mut b = Bin { value: 1; }; \
         let bump = (x: i32) => { b.value = x; return x + offset; }; let inc = add($, 1); \
         let keep = move () => { return offset; }; \
         return apply((y) => { return y * 2; }, apply(bump, inc(keep()))) + add(1, $)(2); }",
    ),
    (
        "type Pair<T, U = i32> = { first: T; second: U; }\
         type Maybe<T> = | Some { value: T; } | Nothing;\
         type Bin = { value: i32; }",
        "let id<T>(x: T): T { return x; }\
         let smaller<T>(a: T, b: T): T where T: Ord { if (a < b) { return a; } return b; }\
         let reader(b: Bin): Box<dyn Fn() -> i32> { return Box.new(() => { return b.value; }); }\
         let main(mut p: Bin): i32 { let q = id(p); q.value = 2; let pair = Pair::<i64> { first: 1; second: 2; };\
         let m: Maybe<i32> = Maybe.Nothing; let f = reader(&*q); let g = Box.new(move (x: i32) => { return x + 1; });\
         return smaller::<i32>(f(), g(id::<i32>(3))) + pair.second; }",
    ),
    (
        "trait Measure = { let size(this): i32; }\
         type Square = { side: i32; }\
         impl Square = { when Measure; }",
        "impl Square = { when Measure { let size(this) { return this.side * this.side; } } }\
         let total<M>(item: M): i32 where M: Measure { return item.size(); }\
         let main(): i32 { let square = Square { side: 3 }; return total(square); }",
    ),
    (
        "type AppError = | Parse { code: i32 } | Empty;",
        "let parse(n: i32): Result<i32, i32> { if (n < 0) { return Result.Err { error: n }; } return Result.Ok { value: n }; }\
         let toAppError(code: i32): AppError { return AppError.Parse { code: code }; }\
         let half(n: i32): Option<i32> { if (n % 2 == 0) { return Option.Some { value: n / 2 }; } return Option.None; }\
         let wide(n: i32): Result<i64, AppError> { let v = parse(n) |> Result.mapErr($, toAppError) |> try; \
         return Result.Ok { value: i64.from(v) }; }\
         let halved(n: i32): Option<i32> { let h = half(n) |> try; return Option.Some { value: h }; }",
    ),
    (
        "",
        "let boxed(value: i32): i32 { let held = Box.new(value); return value; }\
         let apply(f: dyn Fn(i32) -> i32 @effects(alloc), x: i32): i32 { return f(x); }\
         let add(a: i32, b: i32): i32 { return a + b; }\
         let main(): i32 { let step = (v: i32) => { return boxed(v); }; \
         return apply(step, 1 |> boxed) + (2 |> add($, 3)); }",
    ),
    (
        "type Bin = { value: i32; }",
        "let touch(mut b: Bin) { b.value += 1; }\
         let pick(a: Bin, b: Bin): View<Bin> { return b; }\
         let main(mut p: Bin, found: Option<i32>): i32 { let q = &mut *p; touch(q); touch(p); \
         let other = Bin { value: 2 }; let kept = pick(p, other); \
         let n = match (found) { Option.Some { value } => { value } Option.None => { 0 } }; \
         return kept.value + n; }",
    ),
    // Tables, their columns, rows and handles.
    (
        "type Vec2 = { x: i32; y: i32; }\
         impl Vec2 = { when Copy; }\
         @handles table Player { id: i32; position: Vec2; health: i32; }\
         table Particle { @flatten position: Vec2; mass: i32; }",
        "let top(t: Table<Player>): Row<Player> { let mut best = Table.row(t, 0); \
         for (let r in Table.rows(t)) { if (r.health > best.health) { best = r; } } return best; }\
         let main(): i32 { let mut t: Table<Player> = Table.new(); \
         let h = Table.pushHandle(mut t, Player { id: 1; position: Vec2 { x: 1; y: 2; }; health: 10; }); \
         for (let r in Table.rowsMut(mut t)) { r.health = r.health + r.position.x; } \
         let (lo, hi) = Slice.splitAtMut(mut t.health, 1); lo[0] = if (Slice.len(hi) == 0) { 1 } else { hi[0] }; \
         for (let chunk in Slice.chunksMut(mut t.health, 2)) { chunk[0] = 0; } \
         let mut p: Table<Particle> = Table.new(); Table.push(mut p, Particle { position: Vec2 { x: 1; y: 2; }; mass: 3; }); \
         let (a, b) = Slice.splitAtMut(mut p.position.x, 1); \
         let found = match (Table.get(t, h)) { Some { value: r } => { r.id } None => { 0 } }; \
         return top(t).health + found + p.position.y[0]; }",
    ),
    // Ranges, sub-slices and the views over them.
    (
        "type Bin = { value: i32; }",
        "let tail(s: Slice<i32>, start: usize): Slice<i32> { return s[start..Slice.len(s)]; }\
         let main(): i32 { let mut v: Vec<i32> = Vec.new(); \
         for (let i in 0..8) { Vec.push(mut v, 1); } \
         let mut total = 0; let middle: Slice<i32> = v[2..5]; for (let x in middle) { total = total + x; } \
         let front: SliceMut<i32> = v[0..2]; for (let mut x in front) { x = total; } \
         let (lo, hi) = Slice.splitAtMut(mut v[1..7], 3); \
         for (let pair in Slice.zipMut(lo, hi)) { let (x, y) = pair; x = y; } \
         let back = tail(v, 4); \
         let n = Slice.sequence(v[0..4]) |> Sequence.filter((x: i32) => { return x > 1; }) |> Sequence.count(); \
         return Slice.sum(back) + Slice.sum(v[0..0]); }",
    ),
    // `parallel for`: index writes and shared reads (03 §10.02).
    (
        "type Bin = { value: i64; }",
        "let main(): i64 { let mut src: Vec<i64> = Vec.new(); \
         let mut out: Vec<i64> = Vec.new(); let mut k: i64 = 0; \
         while (k < 6) { Vec.push(mut src, k); Vec.push(mut out, 0); k = k + 1; } \
         parallel for (let i in 0..5) { out[i] = src[i] + src[i + 1] + k; } \
         parallel for (let chunk in Slice.chunksMut(mut src, 2)) { chunk[0] = 0; } \
         return out[0] + out[4]; }",
    ),
];

/// Text the mutator inserts: tokens and fragments that open or close
/// constructs, so mutants reach error recovery in every stage.
const FRAGMENTS: &[&str] = &[
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ";",
    ",",
    ".",
    ":",
    "=",
    "=>",
    "|",
    "&",
    "&mut ",
    "*",
    "-",
    "+=",
    "<",
    ">",
    "\"",
    "'",
    "\\",
    "/*",
    "*/",
    "//",
    "\n",
    "0x",
    "1e",
    "1_",
    "9999999999999999999999",
    "let ",
    "mut ",
    "ref ",
    "rec ",
    "type ",
    "type schema ",
    "impl ",
    "match ",
    "if ",
    "else ",
    "while ",
    "for ",
    "parallel for ",
    "in ",
    "return ",
    "extern \"C\" ",
    "unsafe ",
    "move ",
    "copy ",
    "this",
    "Self",
    "pub ",
    "import ",
    "export ",
    "as ",
    "_",
    "<T>",
    "::<",
    ">=",
    "where T: Ord ",
    "Box.new(",
    "dyn Fn() -> ",
    "@align(16) ",
    "@repr(C) ",
    "drop",
    "Bin",
    "Shape",
    "Circle",
    "x",
    "é",
    "\u{0}",
    "{ side }",
    "Circle c",
    "(a, b)",
    "$",
    "dyn Fn",
    "dyn Fn(i32) -> i32",
    "@effects(io)",
    "move ",
    "&(x) => { x }",
    "try ",
    " for ",
    "from ",
    "@effects(",
    "table ",
    "@handles ",
    "@flatten ",
    "..",
    "[0..",
    "Table.rows(&t)",
    "Slice.chunksMut(",
];

/// One fixture or seed: its schema source and its code source.
pub(crate) struct Corpus {
    pub(crate) types: String,
    pub(crate) code: String,
}

pub(crate) fn corpus() -> Vec<Corpus> {
    let mut corpus: Vec<Corpus> = SEEDS
        .iter()
        .map(|(types, code)| Corpus {
            types: (*types).to_owned(),
            code: (*code).to_owned(),
        })
        .collect();
    let mut code_files = Vec::new();
    collect(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        &mut code_files,
    );
    for code_file in code_files {
        let types_file = code_file
            .parent()
            .and_then(Path::parent)
            .map(|root| root.join("types/main.srd"));
        corpus.push(Corpus {
            types: types_file
                .and_then(|path| fs::read_to_string(path).ok())
                .unwrap_or_default(),
            code: fs::read_to_string(&code_file).unwrap(),
        });
    }
    corpus
}

/// Every `src/main.sr` under `directory`.
fn collect(directory: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, out);
        } else if path.ends_with("src/main.sr") {
            out.push(path);
        }
    }
}

/// A char boundary at or before `index`.
fn boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// The name and literal tokens of `text` as `(kind, start, end)`, `kind`
/// being the token's kind without its payload.
fn tokens(text: &str) -> Vec<(std::mem::Discriminant<TokenKind>, usize, usize)> {
    let Ok(source) = SourceFile::new("fuzz.sr", text) else {
        return Vec::new();
    };
    crate::lexer::lex(&source)
        .tokens
        .into_iter()
        .filter(|token| {
            token.span.end > token.span.start
                && !matches!(
                    token.kind,
                    TokenKind::Symbol(_) | TokenKind::Keyword(_) | TokenKind::Eof
                )
        })
        .map(|token| {
            (
                std::mem::discriminant(&token.kind),
                token.span.start as usize,
                token.span.end as usize,
            )
        })
        .collect()
}

/// Edits that keep `text` parsing, so most mutants reach the later stages:
/// a name or literal replaced by another of the same kind from `text` or
/// `donor`. Symbols and keywords are left alone; swapping them breaks the
/// parse.
fn mutate_tokens(rng: &mut Rng, text: &str, donor: &str) -> String {
    let mut text = text.to_owned();
    for _ in 0..=rng.below(3) {
        let targets = tokens(&text);
        if targets.is_empty() {
            break;
        }
        let (kind, start, end) = targets[rng.below(targets.len())];
        let pool = if rng.below(2) == 0 {
            text.clone()
        } else {
            donor.to_owned()
        };
        let candidates: Vec<String> = tokens(&pool)
            .into_iter()
            .filter(|(other, _, _)| *other == kind)
            .map(|(_, from, to)| pool[from..to].to_owned())
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let replacement = candidates[rng.below(candidates.len())].clone();
        text.replace_range(start..end, &replacement);
    }
    text
}

/// Mutates `text`: usually token swaps that keep it parsing, sometimes raw
/// byte edits that reach error recovery.
pub(crate) fn mutate(rng: &mut Rng, text: &str, donor: &str) -> String {
    if rng.below(3) != 0 {
        mutate_tokens(rng, text, donor)
    } else {
        mutate_bytes(rng, text, donor)
    }
}

/// Applies one to four random edits to `text`.
fn mutate_bytes(rng: &mut Rng, text: &str, donor: &str) -> String {
    let mut text = text.to_owned();
    for _ in 0..=rng.below(4) {
        let at = boundary(&text, rng.below(text.len() + 1));
        match rng.below(6) {
            // Delete a span.
            0 => {
                let end = boundary(&text, at + rng.below(24));
                text.replace_range(at..end, "");
            }
            // Insert a fragment.
            1 | 2 => text.insert_str(at, FRAGMENTS[rng.below(FRAGMENTS.len())]),
            // Duplicate a span.
            3 => {
                let end = boundary(&text, at + rng.below(40));
                let span = text[at..end].to_owned();
                text.insert_str(end, &span);
            }
            // Splice in a span of another source.
            4 => {
                let from = boundary(donor, rng.below(donor.len() + 1));
                let to = boundary(donor, from + rng.below(60));
                text.insert_str(at, &donor[from..to]);
            }
            // Truncate.
            _ => text.truncate(at),
        }
    }
    text
}

/// Names declared with `type`, `let` or `impl`, for the inspect requests.
pub(crate) fn declared_names(text: &str) -> Vec<String> {
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    let mut names: Vec<String> = words
        .windows(2)
        .filter(|pair| matches!(pair[0], "type" | "schema" | "let" | "mut" | "impl"))
        .map(|pair| pair[1].to_owned())
        .collect();
    names.extend(["i32", "Missing", ""].map(str::to_owned));
    names.sort();
    names.dedup();
    names.truncate(6);
    names
}

/// The requests one case sends at schema `version`: every method, about
/// every declared name. The ones that write files come last.
pub(crate) fn requests(
    root: &str,
    names: &[String],
    types: &str,
    code: &str,
    version: &str,
    offsets: &[usize],
) -> Vec<(&'static str, Value)> {
    let mut requests = vec![
        (
            "sai.initialize",
            json!({ "supported_schema_versions": [version], "project_root": root }),
        ),
        ("code.check", json!({ "since_snapshot": "unknown" })),
        ("code.check", json!({ "expected_snapshot": "stale" })),
        ("code.check", json!({ "project_root": root })),
        (
            "code.check",
            json!({
                "project_root": root,
                "sources": [
                    { "path": "types/main.srd", "source": types },
                    { "path": "src/main.sr", "source": code }
                ],
                "output_budget": { "max_items": 1 }
            }),
        ),
        ("code.explain", json!({ "diagnostic_code": "T0025" })),
    ];
    for name in names {
        for module in ["main", "builtin"] {
            let reference = json!({ "module": module, "name": name });
            requests.push(("symbol.resolve", reference.clone()));
            for kind in ["function", "type", "value", "variant"] {
                requests.push((
                    "symbol.inspect",
                    json!({ "symbol": { "module": module, "name": name, "kind": kind } }),
                ));
            }
            requests.push((
                "symbol.inspect",
                json!({
                    "symbol": { "module": module, "name": name, "kind": "function" },
                    "examples": true
                }),
            ));
            requests.push(("type.inspect", json!({ "type": reference })));
            requests.push((
                "layout.inspect",
                json!({ "type": reference, "target": "x86_64-unknown-linux-gnu" }),
            ));
        }
    }
    requests.push(("code.fix", json!({})));
    requests.push(("code.format", json!({ "dry_run": true })));
    requests.push((
        "tokens.classify",
        json!({
            "path": "src/main.sr",
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "hints.list",
        json!({
            "path": "src/main.sr",
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "module.imports",
        json!({
            "module": "main",
            "depth": 2,
            "output_budget": { "max_items": 2 },
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "symbol.graph",
        json!({
            "output_budget": { "max_items": 5 },
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "change.analyze",
        json!({
            "base": {},
            "output_budget": { "max_items": 3 },
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    for method in ["test.run", "test.list", "project.describe"] {
        requests.push((
            method,
            json!({
                "output_budget": { "max_items": 3 },
                "sources": [
                    { "path": "types/main.srd", "source": types },
                    { "path": "src/main.sr", "source": code }
                ]
            }),
        ));
    }
    requests.push((
        "context.render",
        json!({
            "module": "main",
            "output_budget": { "max_items": 3 },
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "performance.inspect",
        json!({
            "output_budget": { "max_items": 3 },
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    requests.push((
        "symbol.outline",
        json!({
            "path": "src/main.sr",
            "sources": [
                { "path": "types/main.srd", "source": types },
                { "path": "src/main.sr", "source": code }
            ]
        }),
    ));
    for name in names {
        for (symbol, kind) in [
            (name.clone(), "trait"),
            (format!("{name}.{name}"), "method"),
        ] {
            requests.push((
                "symbol.implementations",
                json!({
                    "symbol": { "module": "main", "name": symbol, "kind": kind },
                    "sources": [
                        { "path": "types/main.srd", "source": types },
                        { "path": "src/main.sr", "source": code }
                    ]
                }),
            ));
        }
        requests.push((
            "signature.change",
            json!({
                "symbol": { "module": "main", "name": name, "kind": "function" },
                "parameters": [ { "name": "added", "type": "i32", "argument": "0" } ],
                "dry_run": true,
                "sources": [
                    { "path": "types/main.srd", "source": types },
                    { "path": "src/main.sr", "source": code }
                ]
            }),
        ));
        let query: String = name.chars().step_by(2).collect();
        requests.push((
            "symbol.search",
            json!({
                "query": query,
                "limit": 3,
                "sources": [
                    { "path": "types/main.srd", "source": types },
                    { "path": "src/main.sr", "source": code }
                ]
            }),
        ));
    }
    for &offset in offsets {
        for method in ["symbol.at", "symbol.references", "scope.names"] {
            requests.push((
                method,
                json!({
                    "path": "src/main.sr",
                    "offset": offset,
                    "sources": [
                        { "path": "types/main.srd", "source": types },
                        { "path": "src/main.sr", "source": code }
                    ]
                }),
            ));
        }
    }
    for name in names {
        for kind in ["function", "type"] {
            requests.push((
                "refactor.rename",
                json!({ "symbol": { "module": "main", "name": name, "kind": kind }, "new_name": "renamed" }),
            ));
        }
    }
    requests
}

/// Sends every request about one case's project, then compares the two
/// move analyses on it; gives the failure, if there is one.
fn fuzz_case(case: usize, types: &str, code: &str, offsets: &[usize]) -> Option<String> {
    let project = TempProject::new("fuzz");
    project.write("types/main.srd", types);
    project.write("src/main.sr", code);
    let root = project.path().to_string_lossy().into_owned();
    let names = declared_names(&format!("{types}\n{code}"));
    let sai = Sai::new(project.path());
    // Every other case talks to the server at the newest schema.
    let version = if case % 2 == 0 { "1.0.0" } else { "1.5.0" };
    for (method, params) in requests(&root, &names, types, code, version, offsets) {
        let outcome = catch_unwind(AssertUnwindSafe(|| sai.dispatch(method, params.clone())));
        if outcome.is_err() {
            return Some(format!(
                "case {case}: `{method}` panicked on {params}\n--- types/main.srd\n{types}\n--- src/main.sr\n{code}\n"
            ));
        }
    }
    // A mutant that still checks and lowers: the two move analyses must
    // agree on it (04 §11.02). About one mutant in a hundred gets that far
    // and the check costs as much as the requests, so one case in four is
    // tried.
    let compared = catch_unwind(AssertUnwindSafe(|| {
        (case % 4 == 0)
            .then(|| crate::lower::crosscheck::project_drop_disagreements(project.path()))
            .flatten()
    }));
    match compared {
        Ok(Some(differences)) if !differences.is_empty() => Some(format!(
            "case {case}: the move analyses disagree: {differences:#?}\n--- types/main.srd\n{types}\n--- src/main.sr\n{code}\n"
        )),
        Ok(_) => None,
        Err(_) => Some(format!(
            "case {case}: lowering panicked\n--- types/main.srd\n{types}\n--- src/main.sr\n{code}\n"
        )),
    }
}

// The table, range and `parallel for` seeds are valid programs, so
// their mutants start from code that reaches every stage.
#[test]
fn accepts_the_table_range_and_parallel_seeds_cleanly() {
    for (types, code) in &SEEDS[SEEDS.len() - 3..] {
        let project = TempProject::with_files("fuzz-seed", types, code);
        let loaded = crate::project::load_project(project.path()).unwrap();
        let checked = crate::driver::check_project(loaded);
        let diagnostics = &checked.analysis.diagnostics;
        assert!(diagnostics.is_empty(), "{code}: {diagnostics:?}");
    }
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    #[test]
    fn accepts_mutated_sources_in_every_sai_request_without_a_panic() {
        let cases = fuzz_cases(64);
        let mut rng = Rng::from_env(0x5eed_5a1f_00d5_eed5);
        let label = std::env::var("STRUCK_FUZZ_SEED").unwrap_or_else(|_| "default".to_owned());
        let seed = rng.0;
        let corpus = corpus();
        assert!(corpus.len() > SEEDS.len(), "fixtures were not found");
        let mut draw = |case: usize| {
            let original = &corpus[rng.below(corpus.len())];
            let donor = &corpus[rng.below(corpus.len())].code;
            let (types, code) = match rng.below(3) {
                0 => (
                    mutate(&mut rng, &original.types, donor),
                    original.code.clone(),
                ),
                1 => (
                    original.types.clone(),
                    mutate(&mut rng, &original.code, donor),
                ),
                _ => (
                    mutate(&mut rng, &original.types, donor),
                    mutate(&mut rng, &original.code, donor),
                ),
            };
            // The ends of the file, and three random offsets (inside a word,
            // on a `.`, in whitespace: wherever they land).
            let mut offsets = vec![0, code.len()];
            offsets.extend((0..3).map(|_| rng.below(code.len() + 1)));
            (case, types, code, offsets)
        };
        let run = |(case, types, code, offsets): &(usize, String, String, Vec<usize>)| {
            let case = *case;
            // A stack overflow aborts the process before any report, so the
            // case is saved first and removed when it passes: after an abort
            // the files left hold the inputs that were running.
            let saved = std::env::temp_dir().join(format!("struck-fuzz-case-{label}-{case}.txt"));
            let _ = fs::write(
                &saved,
                format!("case {case}\n--- types/main.srd\n{types}\n--- src/main.sr\n{code}\n"),
            );
            let failure = fuzz_case(case, types, code, offsets);
            let _ = fs::remove_file(&saved);
            failure
        };
        let failures: Vec<String> = match fuzz_seconds() {
            // A time budget (`scripts/fuzz.sh`): cases one after another, in
            // the seed's order, until the time is up.
            Some(budget) => {
                let deadline = std::time::Instant::now() + budget;
                let mut failures = Vec::new();
                let mut case = 0;
                while std::time::Instant::now() < deadline && failures.len() < 3 {
                    failures.extend(run(&draw(case)));
                    case += 1;
                }
                println!("fuzz: {case} cases (seed {seed:#x})");
                failures
            }
            // The cases are drawn first, in order, so a seed gives the same
            // cases however the runner spreads them over its workers.
            None => {
                let drawn: Vec<_> = (0..cases).map(&mut draw).collect();
                crate::test_support::for_each_fixture(
                    &drawn,
                    |(case, ..)| format!("case {case}"),
                    run,
                )
                .into_iter()
                .flatten()
                .collect()
            }
        };
        assert!(
            failures.is_empty(),
            "{} case(s) failed (seed {seed:#x}), the first three:\n{}",
            failures.len(),
            failures[..failures.len().min(3)].join("\n")
        );
    }
}
