# Drafts

[Roadmap](00-index.md)

**Status: drafts, not numbered, not normative.** Every section here is the design of a [roadmap](00-index.md) row. When a row is done, what it decided moves into the numbered documents, and its section and its line in the [index](#index) are deleted from this file. An idea that has no row is a line of the roadmap's [Maybe](09-maybe.md) table, and one that was turned down is in its [Not planned](10-not-planned.md) section.

## Contents

- [Index](#index): each section and its row
- [Functional programming](#functional-programming): FP §5 to §13
- [Testing](#testing): Testing §3 to §9
- [Future extensions](#future-extensions)
- [From the codebase review](#from-the-codebase-review)
- [Findings from the design rewrite](#findings-from-the-design-rewrite)

## Index

| Section | Row |
| --- | --- |
| [FP §5](#fp-5-variant-typed-errors) variants given to a generic parameter | 194 |
| [FP §6](#fp-6-collections-in-pipelines) consuming forms, [FP §12](#fp-12-functional-but-in-place-guaranteed) in-place updates | 60 |
| [FP §7](#fp-7-smaller-gaps) type aliases, list and byte literals | 59 |
| [FP §7](#fp-7-smaller-gaps) composition | 66 |
| [FP §13](#fp-13-column-queries-on-tables) column queries | 61 |
| [Testing §3](#testing-3-tests-with-parameters), [Testing §4](#testing-4-what-struck-test-does-by-itself) | 44 |
| [Testing §5](#testing-5-trait-laws-for-free) | 45 |
| [Testing §6](#testing-6-the-report) | 46 |
| [Testing §8](#testing-8-sai) | 28 |
| [Testing §9](#testing-9-token-cost-for-agents) | 70 |
| [Invariants on nominal types](#invariants-on-nominal-types) | 79 |
| [Renaming variants, methods and fields](#renaming-variants-methods-and-fields) | 76 |
| [Compile-time evaluation](#compile-time-evaluation) | 78 |
| [Enum-indexed arrays and bit sets](#enum-indexed-arrays-and-bit-sets) | 210 |
| [Reflection](#reflection), levels 1 and 2 | 228 |
| [C header import](#c-header-import) | 229 |
| [Handle tables as their own type](#handle-tables-as-their-own-type) | 230 |
| [Bundled cross-compilation](#bundled-cross-compilation) | 232 |
| [Error return traces](#error-return-traces) | 233 |
| [Allocation-failure sweeps in tests](#allocation-failure-sweeps-in-tests) | 234 |
| [`Checked<T>`](#checkedt) | 235 |
| [Abort cleanup](#abort-cleanup) | 236 |
| [UI components for `wasm32-browser`](#ui-components-for-wasm32-browser) | 237 |
| [From the codebase review](#from-the-codebase-review) | 20, 63, 72, 83, 231 |
| [Findings from the design rewrite](#findings-from-the-design-rewrite) | 123 |

## Functional programming

Struck promises F#-inspired functional programming ([01](../design/01-foundation/index.md)). The pieces are there: unions, exhaustive `match` as a value, `|>` with `$`, `Option`/`Result` combinators, immutable `let`. But a program written in that style still reads like C, because function bodies, lambdas and pattern matching are verbose and some callbacks can't do their job.

The aim is that the functional version of a program is also its shortest version, with nothing hidden: no implicit conversions, no whitespace-sensitive syntax and no loss of exhaustiveness.

`examples/calculator/` is an integer calculator written in a functional style: the lexer and parser are recursions that pass the position by value and return `(value, next)`, and `main` is the pipeline `text |> lex |> Result.andThen($, evaluate)`. It checks with no diagnostics. Every gap in FP §5 to §7 was hit while writing it, and every "today" claim there was checked against the parser and checker.

In this part, a bare `§N` means FP §N.

### FP §5. Variant-typed errors

**Today.** A written variant takes its union's type where a union is expected (01 §05.03), but `okOr`'s error is a type parameter, so `okOr($, CalcError.Overflow { at: at })` infers `E` as the variant `CalcError.Overflow`, and `|> try` fails with T0057; `.Overflow { at: at }` there is T0092. The calculator keeps two `let e: CalcError = …;` lines only to fix that. The fix is in inference: the `try`'s expected `Result<_, CalcError>`, or the function's error type, should reach the variant.

### FP §6. Collections in pipelines

**Today.** `Vec.push` changes its argument and returns `unit`, so it doesn't chain: `v |> Vec.push($, 1)` is T0083 (the call changes the argument, and a pipeline can't write `mut`), and a second step would get `unit`. `String.with` is in the prelude and chains: `String.from(what) |> String.with($, " at ") |> String.with($, offset)` checks. `Vec` has no such form, so a functional program defines its own, as the calculator's lexer does:

```struck
@effects(alloc)
let pushed(v: Vec<Token>, x: Token): Vec<Token> {
  let mut out = v;
  Vec.push(mut out, x);
  return out;
}
```

**Left to do.** `Vec.with(v, x)`, which takes the collection by value and returns it, and the same form for the other collections. Prelude only, no language change, and a move costs three words.

### FP §7. Smaller gaps

| Gap | Today | Idea |
| --- | --- | --- |
| Type aliases | `type Parsed = Result<(i64, usize), CalcError>;` is a parse error, so the calculator writes that type out 8 times | `type` alias in `.srd`, transparent to the checker |
| List literals | No `[a, b, c]`: test cases can't be written as data, so `main` adds up ten calls | `Array` literal, plus `Vec.from([…])` |
| Byte literals | No `b'0'`; the lexer compares against `48` and names constants | `b'0'` as a `u8` literal |
| Composition | No `>>` and no currying (06 §Function calls) | Probably not needed: a lambda with an expression body, `(x) => g(f(x))`, is short |

### Beyond syntax

§5 to §7 came from writing the calculator. §12 and §13 came from a design discussion afterwards and have not been tried on a program. They address a cause the earlier sections leave alone: data is expensive to write. Their "today" claims are taken from 03, 06 and the prelude, not from running the checker.

### FP §12. Functional but in place, guaranteed

**Today.** A functional update reads as a copy, and the language doesn't say whether it is one. §6 shows the symptom: `Vec.push` changes its argument and returns `unit`, so each functional program writes its own consuming helper, and nobody knows if `{ health: h; ...player }` moves or copies the record.

**Observation.** Ownership already gives what a functional language needs a garbage collector or reference counts to find out: a value passed by value has no other observer. So a function that takes a value and returns the changed value can always be compiled as a mutation of that value.

**Proposal.** Make it a guarantee and a fact, as fusion is (03 §09.04).

- **Guaranteed in place:**
  - a consuming form applied to an owned value (`v |> with(x)`, §6);
  - a record update whose base is an owned value that isn't used again (`{ health: h; ...player }`);
  - a `match` on an owned union whose arm builds a variant of the same union.
- **Observable.** `symbol.inspect` lists each functional update with `in_place: true` or the condition that failed, and a warning in the W-series is given when one copies more than the large-copy threshold (07: 256 bytes), as W0001 is for an unfused pipeline.
- **Consequence for the prelude.** The consuming forms become the primary API in functional code, and a `mut` argument the form for code that wants to keep the name.

```struck
let withDamage(player: Player, amount: f32): Player {
  return { health: player.health - amount; ...player };   // writes one field; nothing is copied
}

let tokens = Vec.new() |> with(first) |> with(second);      // one buffer, pushed to twice
```

**Prior art.** Koka's "functional but in-place" reuses memory when a reference count is 1 at run time. Here the uniqueness is known when the program is compiled, so the guarantee needs no run-time check and can't silently fail.

**Cost.** This is the largest item here. Lowering must build into the base's storage, and where a value is passed and returned through a call, the callee writes into the caller's place (04 §11.02 already returns records through a caller-given address). The condition and the fact need a definition as exact as the fusion rule's before any code.

**Open.**

- Does the guarantee hold across a call that isn't inlined, or only within one function body?
- Is the warning tied to size (a large copy) or to every update that isn't in place?

### FP §13. Column queries on tables

**Today.** A query over a table is written as a row loop or as a chain over `Table.rows`, and a chain reads every column of each row it visits.

**Proposal.** A chain over a `Table<T>` whose steps are written with field shorthand (06 §15.08) names the columns it reads. When the chain meets the fusion rule, it compiles to one loop over those columns only; the other columns are never touched.

```struck
let alive = players |> rows |> filter(.health > 0.0) |> map(.position) |> collect;
// one pass over the `health` and `position` columns
```

**Why it matters.** This is the one place where the functional form can be faster than the loop most people write, because it states which columns it needs. The first baseline has table iteration at 3.73 times Rust (07), the weakest result of the suite, so the measurement to try it against already exists.

**Rules.**

- The shorthand's parameter is a `Row<T>` view of the table.
- The columns a fused table chain reads are a fact in `symbol.inspect`'s `pipelines`.

**Cost.** Lowering work in the chain code: a `Row` view that is never materialized, with each field access lowered to its column.

## Testing

Tests, `test` blocks, `assert` with both sides shown when it fails, and pure tests in `struck check` exist: they are in [06 Modules](../design/06-syntax/15.12-modules-visibility-and-imports.md) and [05 §13.08](../design/05-tooling/13.08-verification-contracts.md). The sections here give syntax to the property tests that §13.8 promises, and the rest of what `struck test` should do.

Tests should be as easy to write and read as Rust's: one concept, in one place. The compiler should still take work off the programmer, but only in ways that need no new concept.

| The programmer writes | The compiler adds, with nothing new to learn |
| --- | --- |
| Parameters on a test, when one example isn't enough | Generates inputs, shrinks failures, saves them as regression fixtures |
| Nothing | Checks the standard trait laws (`Eq`, `Ord`, round trips) for every impl |
| Nothing | Picks which tests to run, and keeps fixtures in step with renames, moves and type changes ([§4](#testing-4-what-struck-test-does-by-itself)) |

**The tools do the bookkeeping, not the programmer or the agent.** Anything `struck test` can do mechanically, it does, and the report says what it did. The report lists only what needs judgment: a failing test, or a function no test calls. An agent never has to read a fixture folder, decide which tests to run, or match up orphaned files.

Every section uses this code:

```struck
// types/shapes.srd
type schema Rectangle = { width: f32; height: f32; }
type Shape = | Circle { radius: f32 } | Rectangle | { side: f32 } | 42 | Hexagon;

// src/shapes.sr
export let area(shape: Shape): f32 {
  return match (shape) {
    Circle { radius } => { PI * radius * radius }
    Rectangle { width, height } => { width * height }
    { side } => { side * side }
    42 => { 42.0 }
    Hexagon => { 0.0 }
  };
}
```

### Testing §3. Tests with parameters

When one example isn't enough, give the test parameters. The compiler generates the inputs:

```struck
test "area is never negative" (shape: Shape) {
  assert(area(shape) >= 0.0);
}
```

`struck test` runs it with 1,000 inputs by default (`--cases N` to change). It fails:

```text
FAIL tests/shapes.tests.sr:12 "area is never negative"
  shape = Shape.Circle { radius: NaN }
  assert(area(shape) >= 0.0)
         left:  NaN
         right: 0.0
  saved: tests/regressions/shapes/area-is-never-negative/0001.json
```

- **Inputs include edge values**, which is where hand-written tests usually miss: integer `0`, `1`, min and max; float `±0.0`, the smallest subnormal, the largest finite value, `±inf` and `NaN`; empty and single-element collections.
- **Failures are shrunk** to the smallest input that still fails (above: a whole `Shape` shrinks to one `Circle` with one field).
- **Failures are saved** as fixtures and replayed first on every later run. `struck test` keeps them in step with the code by itself ([§4](#testing-4-what-struck-test-does-by-itself)).

  ```jsonc
  // tests/regressions/shapes/area-is-never-negative/0001.json
  { "type": { "Shape": "…schema…" }, "params": "9f3c…", "input": { "shape": { "Circle": { "radius": "NaN" } } } }
  ```

- **Skipping inputs.** A test that doesn't apply to an input returns early: `if (total == 0) { return; }`. The report counts skipped inputs and warns when most are skipped.
- **Small inputs are tried exhaustively.** When every combination fits in the case budget (`(part: u8, total: u8)` is 65,536 inputs), all of them run, and the report says so.

#### Testing §3.1 Where inputs come from

Inputs come from the `Generate` trait:

```struck
trait Generate = {
  let generate(mut rng: Rng, size: usize): Self;
}
```

The compiler derives it for data types: numbers, `bool`, `char`, records, unions, `Array`, `Vec`, `String`, `Option` and `Result` of data types. For any other type (a file, a socket, a `dyn` value), write an `impl Generate` in the test file. A test whose parameter has no `Generate` impl is a compile error that names the type.

### Testing §4. What `struck test` does by itself

Each of these is done without being asked, and appears in the report's `done` line. None needs a flag, a command or a decision.

| Situation | What `struck test` does |
| --- | --- |
| A test failed with generated inputs | Shrinks the input, saves it as a fixture, replays it first from then on |
| A test was renamed | Moves its fixtures to the new name. A rename through SAI `refactor.rename` moves them directly; a rename by hand is matched by the fixture's recorded parameter types, when exactly one new test in the same file has them |
| A test file or module was moved | Moves the fixture folder to mirror the new path |
| A test was deleted | Deletes its fixtures. Deleting a test is a deliberate act, and version control keeps the files |
| A fixture's input type changed mechanically (a field renamed, added or removed) | Converts the fixture. Each fixture records the input's type, so the change can be worked out. An added field gets the same value the generator's first edge case uses |
| A fixture's input type changed in a way that can't be converted | Deletes the fixture and says so once: "1 fixture for `area is never negative` removed: `Circle.radius` changed from `f32` to `Length`". It doesn't pretend the old bug is still covered |
| Nothing a test depends on changed since it last passed | Doesn't run it. Each result is cached under a hash of everything the test can reach: its body, the code it calls, the types, the fixtures and the compiler version. Tests with `@effects` are never cached, because their result depends on the outside world |

The report names what was skipped and why, so a cached result is never mistaken for a new run:

```text
struck test
  ran           9 tests (affected by your changes) · 131 unchanged since last pass
  done          moved 2 fixtures (test renamed: "never negative" → "area is never negative")
                converted 1 fixture (Rectangle.w renamed to width)
  failed        0
```

`struck test --all` ignores the cache and runs everything.

### Testing §5. Trait laws, for free

Some tests are the same for every program. When a package implements a standard trait, `struck test` checks its laws with generated inputs. The programmer writes nothing:

| Impl | Checked |
| --- | --- |
| `Eq` | `a == a`; `a == b` gives the same result as `b == a` |
| `Ord` | Consistent with `Eq`; antisymmetric; transitive |
| `Clone` on an `Eq` type | `a.clone() == a` |
| `From<T>` with a matching `TryFrom` | `T.tryFrom(U.from(x)) == Some(x)` |
| `@repr` unions | `Status.tryFromRepr(Status.toRepr(s)) == Some(s)` |

Float values are left out of laws that use `==`, because `NaN != NaN`. A generic impl is checked at the type arguments the program uses. A failing law is reported like a failing test, with the shrunk input.

### Testing §6. The report

```text
struck test
  compile time   12 tests passed during struck check
  tests          8 passed · 1 failed
  with params    3 passed (1,000 cases each, not a proof) · 1 passed (all 65,536 inputs)
  laws           Ord for Priority, Eq for Point: passed
  untested       loadConfig, saveConfig: no test calls them
```

- **A test with parameters says how much it checked.** "1,000 cases" is evidence. "All 65,536 inputs" is a full check. Neither is reported as plain "passed".
- **Untested functions are listed.** The compiler knows which exported functions some test calls, so it can name the ones that none does.

#### Testing §6.1 Coverage

`struck test --coverage` adds what the tests ran, per module. It counts the units a reader of Struck code thinks in, not machine lines:

| Unit | Covered when |
| --- | --- |
| Function | Some test calls it |
| `match` arm | Some test reaches it. Every union variant has an arm, so this is also variant coverage |
| `if` / `else` | Some test takes each side |
| `&&` / `\|\|` | Some test evaluates the right-hand side, and some test skips it |
| Comparison boundary | For `a < b` and the like, some test reaches each side of the boundary (`a == b - 1` and `a == b` for integers) |

With only the three example tests from [§7.1](#testing-71-area):

```text
struck test --coverage
  src/shapes.sr          functions 1/1 · arms 3/5 · boundaries –
    area                 arms not reached: 42, Hexagon
  src/math.sr            functions 1/1 · branches 2/2 · boundaries 1/2
    percent              boundary not reached: part == total
  total                  arms 91% · branches 96% · boundaries 88%
```

`struck test --uncovered` prints only the gaps, as `file:line` and the unit, so an agent can write the missing test without reading the full report.

- **All tests count:** compile-time tests, every generated case of a test with parameters, and trait-law checks.
- **Coverage shows what ran, not what was checked.** A test that reaches the `Hexagon` arm but asserts nothing about its result still covers it. The report says "reached", never "tested", for this reason.
- **No percentage target.** The compiler reports coverage; whether a project requires a level is a CI decision, not a language rule.
- Coverage needs an instrumented build, so `--coverage` runs a little slower. Normal `struck test` runs are not instrumented.

### Testing §7. Examples

#### Testing §7.1 `area`

```struck
// tests/shapes.tests.sr
test "circle"    { assert(area(Shape.Circle { radius: 1.0 }) == PI); }
test "rectangle" { assert(area(Shape.Rectangle { width: 2.0; height: 3.0 }) == 6.0); }
test "square"    { assert(area({ side: 3.0 }) == 9.0); }

test "area is never negative" (shape: Shape) {
  assert(area(shape) >= 0.0);
}
```

The first three run during `struck check`. The fourth finds the `NaN` and negative-radius cases. The fix belongs in the code (reject them when a `Shape` is built), not in the test.

#### Testing §7.2 `percent`

```struck
// tests/math.tests.sr
test "percent stays in range" (part: u8, total: u8) {
  if (total == 0 || part > total) { return; }
  assert(percent(part, total) <= 100);
}
```

```text
PASS "percent stays in range"   all 65,536 inputs; 32,641 skipped
```

#### Testing §7.3 `sortedCopy`

```struck
// tests/sort.tests.sr
test "sorted" (items: Vec<i32>) {
  let out = sortedCopy(items);
  assert(isSorted(out));
  assert(isPermutationOf(out, items));
}
```

One test replaces a list of hand-picked arrays, and covers the empty list, one element and duplicates through the edge values.

### Testing §8. SAI

`test.run` ([§13.6](../design/05-tooling/13.06-struck-agent-interface-sai.md)) returns only what needs judgment: each failing test with the failing assert, both values and the shrunk input, and the functions no test calls. The bookkeeping from [§4](#testing-4-what-struck-test-does-by-itself) appears as a one-line count, with details on request. An agent therefore never chooses tests to run, never reads fixture files, and spends tokens only on failures. SAI also answers "which tests call this function", so an agent editing `area` can read those tests to learn what `area` must do.

### Testing §9. Token cost for agents

Rough estimates, not measurements. Compared with writing tests without these features:

- **One test with parameters replaces several examples.** That is most of the saving: roughly 30–50% fewer test tokens for pure functions.
- **The failing-assert values and the shrunk input** make one fix-and-rerun round more likely to succeed, and each round costs a full context of tokens.
- **Trait laws** are tests that are never written.
- **Pure tests fail during `struck check`**, so an agent learns about a wrong answer in the same step as a type error.

### Testing decisions

| Question | Decision |
| --- | --- |
| Property tests | Tests with parameters; generated, shrunk, saved; small inputs tried exhaustively ([§3](#testing-3-tests-with-parameters)) |
| Generators | `Generate` trait, derived for data types, written in the test file for the rest ([§3.1](#testing-31-where-inputs-come-from)) |
| Trait laws | Checked for standard traits only, with no code from the programmer ([§5](#testing-5-trait-laws-for-free)) |
| Reporting | Parameterized tests state how many inputs they checked; untested exported functions are listed ([§6](#testing-6-the-report)) |
| Coverage | `struck test --coverage` counts functions, `match` arms, branches, short-circuit sides and comparison boundaries; `--uncovered` prints only gaps; reported as "reached", never "tested" ([§6.1](#testing-61-coverage)) |
| Dropped from earlier drafts | Contracts (`@requires`/`@ensures`), refinements in this draft, user-written laws, `const` rules, prover settings, runtime checks, mutation checks, snapshots. Nominal types are [01 §05.07](../design/01-foundation/05.07-nominal-types.md); invariants continue in [Future extensions](#invariants-on-nominal-types) |
| Fixtures | Keyed by module path and test name; `struck test` moves, converts and deletes them itself as tests and types change, and reports what it did ([§4](#testing-4-what-struck-test-does-by-itself)) |
| Bookkeeping | Done by `struck test`, never by the programmer or agent; the report and SAI list only what needs judgment ([§4](#testing-4-what-struck-test-does-by-itself)) |
| Test selection | Results cached under a hash of everything a test reaches; unaffected tests are skipped and counted; tests with effects other than `panic` always run; `--all` runs everything ([§4](#testing-4-what-struck-test-does-by-itself)) |
| Placement | Roadmap rows 44 (§3–4), 45 (§5), 46 (§6), 69 (§8) and 70 (§9) |

## Future extensions

These sections came from the former document 08, Future extensions. Each one is additive: adding it must not change the meaning of existing code.

### Invariants on nominal types

**Scheduled:** [roadmap](00-index.md) row 79. It needs row 78.

**Gap.** A [nominal type](../design/01-foundation/05.07-nominal-types.md) keeps a length apart from a time, but any `f32` can still become a `Length`, a negative one included. The rule "a length is never negative" lives in comments and in checks scattered across callers.

**Extension.** A nominal type may state invariants: rules that every value of the type keeps. An invariant is an `@invariant(check, message)` attribute on the declaration. `check` is a `bool` expression over `$`, the base value. `message` is a string literal that names what went wrong.

```struck
// types/units.srd
@invariant($ >= 0.0, "Length cannot be below zero.")
@invariant(isFinite($), "Length must be a finite number.")
type Length = nominal f32;
impl Length = {
  let fromFeet(feet: f32): Result<Length, InvariantError>;
}

// src/units.sr
impl Length = {
  let fromFeet(feet) {
    // An ordinary function: it may convert, round or clamp, then check.
    return Length.tryNew(feet * 0.3048);
  }
}
```

Decided with the user:

- **Constructor.** The compiler gives each type with invariants a public `Length.tryNew(v: f32): Result<Length, InvariantError>`. The type needs no other constructor. An author may add more, like `fromFeet` above, and they build the value through `tryNew`.
- **Every value keeps its invariants.** A type with invariants has no `Length.from`, so `tryNew` is the only way to make a `Length`. An operator impl calls it too, so its `Output` is the base type, a `Result`, or a value it unwraps on purpose. The invariants hold by construction, with no hidden checks. Unwrapping, `f32.from(len)`, still works.
- **Order and errors.** `tryNew` checks the invariants in the order they are written and stops at the first one that fails. The `InvariantError` holds that invariant's message. Nothing is allocated.
- **What a check may read.** A check reads `$` and literals, and calls only functions with no effects (`isFinite($)`, [§9.3](../design/03-functional/09.03-pure-functions-and-effects/index.md)). So checking an invariant never does IO or allocates, and the compiler can evaluate it.
- **Checks at compile time.** When the argument is a constant (`Length.tryNew(2.0)`), the compiler evaluates the invariants during compilation ([compile-time evaluation](#compile-time-evaluation)) and emits no check at run time. A constant that breaks an invariant is a compile error that shows the invariant's message. SAI reports which calls were checked at compile time.
- **SAI.** `symbol.inspect` on a type lists its invariants, each with its check and message. An agent that needs a valid `Length` reads the rules there instead of opening the source.

**Why additive.** `@invariant` is a new attribute, and only a nominal type takes it. A nominal type without invariants keeps `Length.from` and behaves as before.

### Renaming variants, methods and fields

**Scheduled:** [roadmap](00-index.md) row 76. It settles the open questions below.

**Gap.** `refactor.rename` ([§11.3](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md)) renames types, traits, functions and values. It refuses variants and methods with `rename.unsupported`, and it has no symbol kind for a field. The checker doesn't record where those names are written. A method call `p.area()` and a field access `p.x` keep no reference to what they resolved to. A record literal's or pattern's field names (`Point { x: 1; }`, `Circle { radius: r }`) keep no span of their own. A declaration's span covers the whole declaration, not just its name.

**Extension.** `refactor.rename` takes `variant` and `method` symbols, plus a field given by its type and name. For this, the checker records where each of these names is written and what it resolved to. It also records the span of each declaration's name. Renaming a method of a trait renames it in the trait, in every `impl` of that trait (`.srd` signature and `.sr` body together), and at every call through a bound or `dyn`. Renaming a variant renames its `Type.Variant` paths and patterns, and its bare uses where the scrutinee's type supplies the union.

**Why additive.** The operation and its errors stay the same: a new kind is accepted where it was refused before. Recording the names changes no diagnostic and no other SAI result.

**Open questions.**

1. **Trait methods.** Does renaming one impl's method rename the trait's method and every other impl, or is it refused? Renaming only one impl would break the impl's match with its trait.
2. **Field identity.** How does a request name a field? A `SymbolRef` has no field kind. It could be `{ type: TypeRef, field: string }`, or a new `SymbolKind` for fields.
3. **Bare variants.** A bare `Circle` in a pattern is resolved by the type checker from the scrutinee's type, not by the resolver. Does the rename follow the checker's result, or refuse when a bare use exists?
4. **`@repr(C)` records.** Renaming a field of a record shared with C doesn't change the layout, but it does change the field name C headers expect. Is that a warning, or no concern of the rename?

### Compile-time evaluation

**Scheduled:** [roadmap](00-index.md) row 78. It settles the open questions below.

**Gap.** A constant, an `Array<T, N>` length or a lookup table is either written out by hand or computed at startup. Startup code has the `alloc` or `io` effects of whatever builds it, and a table computed at startup can't size an `Array`.

**Extension.** A binding marked `@const` is evaluated by the compiler, and its value is stored in the program:

```struck
@const let crcTable: Array<u32, 256> = buildCrcTable();
```

Only a call with no effects may be evaluated: `@effects()` declared, or computed as empty for a generic function ([§9.3](../design/03-functional/09.03-pure-functions-and-effects/index.md)). The reference interpreter does the evaluating, so compile time and run time agree on every result. A panic during evaluation is a compile error that names the call chain. This is Zig's `comptime` restricted to values: it computes data, never types or code.

**Why additive.** `@const` is a new attribute. A binding without it is evaluated as before.

**Open questions.**

1. **Allocation.** May evaluation allocate when the result is copied into static storage (a `Vec` built and then frozen), or is the result limited to types with no heap (`Array`, records and scalars)?
2. **Budget.** What stops a non-terminating call: a step limit with a diagnostic, like the interpreter's allocation budget?
3. **Constant parameters.** Does `@const` give the value for the `<const N: usize>` of roadmap row 238, so `Array<T, crcTable.len()>` checks?
4. **SAI.** Does `symbol.inspect` report the computed value, its size, and how long evaluation took?

### Enum-indexed arrays and bit sets

**Gap.** A payload-free union with named cases (`| Red | Green | Blue`) can't index storage directly. A table of one value per case is written as a `match` or as an `Array` indexed by numeric codes, and the compiler checks neither that every case has a value nor that the index is a case. A set of flags is a `u32` with hand-written masks.

**Extension.** Two prelude types, taken from Odin's `[Enum]T` and `bit_set[Enum]`:

- `EnumArray<E, T>` holds one `T` per case of `E`. Its literal must name every case, and leaving one out is an exhaustiveness error like a `match` without an arm. `colors[Color.Red]` never fails a bounds check.
- `BitSet<E>` holds one bit per case of `E`, stored in the smallest unsigned integer that fits. It has `insert`, `remove`, `contains` and the set operators through the standard operator traits.

```struck
let names: EnumArray<Color, &str> = EnumArray { Red: "red"; Green: "green"; Blue: "blue"; };
let mut seen: BitSet<Color> = BitSet.empty();
seen.insert(Color.Red);
```

**Why additive.** These are new library types with no new syntax. `E` must be a payload-free union; any other type argument is a type error.

**Open questions.**

1. **Literal form.** Does `EnumArray` need its own literal, or can it be built with `EnumArray.fromFn(f)`, which calls `f` once per case?
2. **Case codes.** When cases have numeric codes (`| Ok = 200`), is the array still dense, indexed by case order rather than by code?
3. **Layout.** Both types should have a fixed layout that `layout.inspect` reports, so `BitSet` can cross `extern "C"` as an integer.

### Abort cleanup

**Gap.** A panic aborts without running destructors ([§09.05](../design/03-functional/09.05-error-handling-and-panic-model.md)). Some resources — a log buffer, a terminal mode, a lock file — should be flushed or restored even then.

**Extension.** An opt-in `@abort_cleanup` on a type registers a non-allocating, non-blocking cleanup routine that the panic report hook runs before aborting.

**Constraints.** It is a separate mechanism with its own restricted context. It must never be a build flag that changes what ordinary destructors do, and it adds no unwinding.

### `Checked<T>`

**Gap.** `Wrapping<T>` and `Saturating<T>` give wrapping and saturating arithmetic operator syntax ([01 §05.04](../design/01-foundation/index.md)), but checked arithmetic has only the named methods. `checkedAdd` returns `Option<T>`, so checking each step of `a + b * c` means one call and one match per operation.

**Extension.** A prelude type `Checked<T>` that holds an `Option<T>`, with generic impls of `Add`, `Sub`, `Mul`, `Div` and `Rem` bounded on `CheckedArithmetic`, each taking a `Checked<T>` or a plain `T` on the right. Each operator gives `None` once any step overflows, so an expression that starts from a `Checked<T>` checks every step and gives one `Option<T>` at the end.

```struck
let total = (Checked.of(price) * quantity + shipping).value; // Option<u32>
```

**Why additive.** It is a new prelude type built from the existing operator traits, with no new syntax. Dedicated operator symbols (`+%`, `+|`) were considered and rejected: the syntax is frozen, `Wrapping<T>` already covers the operator case, and an operator returning `Option` cannot chain.

### UI components for `wasm32-browser`

**Gap.** The `wasm32-browser` target ([§12.02](../design/04-compiler/12.02-browser-webassembly.md)) and the standard library's `wasm` layer ([§08.02](../design/02-memory/08.02-standard-library-layers/index.md)) give Struck access to browser host objects, but no model for building a UI. Every program would write its own DOM glue.

**Extension.** A standard `ui` module with components, reactive state and a DOM patch queue, plus an optional markup literal in the parser.

- **Components** are ordinary functions that return a view tree. Rendering must be pure: a component whose render path has `io` is an error, so the compiler checks the split between rendering and side effects that React leaves to convention.
- **State** lives in a runtime-owned arena. A component holds `Copy` handles (signals) to it, not references, because 1.0 user types can't hold references ([§06.01](../design/02-memory/06.01-ownership-and-borrowing/index.md) rule 5). This is the model Leptos and Solid use, and it needs no lifetimes in component types.
- **Event handlers** outlive the render call that creates them, so each one is a `Box<dyn Fn(Event) @effects(io)>` ([§09.01](../design/03-functional/09.01-first-class-functions.md)). Each `Box.new` is an `allocate` fact and each dispatch a `dynamic_call` fact, so the cost stays visible.
- **DOM updates** go through the `wasm` layer's JS glue. The runtime batches patches per frame so a page update crosses from WASM to JS once, not once per node.
- **Markup literal.** `<A x={1}><B/></A>` lowers to ordinary calls, `A({ x: 1 }, [B()])`, before resolution. Everything after the parser sees only calls, so the type checker, borrow checker and SAI need no new rules for it.

**Why additive.** The `ui` module is a library. The markup literal starts with `<` in expression position, which 1.0 never accepts there, so no existing program changes meaning.

**Depends on.** The WebAssembly backend and the `wasm` layer (roadmap rows 20–22).

**Open questions.**

1. **Markup literal or not.** Is a builder API (`div([class("x")], [text("hi")])`) enough, keeping the parser unchanged? Or is the literal worth a parser rule and a new token context?
2. **Handler capture.** A handler must be a `move` closure over signal handles. Should capturing anything other than `Copy` handles be a diagnostic with a repair, or only a lint?
3. **Diffing.** Fine-grained signals that patch the DOM directly (no virtual DOM), or a virtual-DOM diff? Signals fit the arena model and avoid per-render allocation.
4. **Server rendering.** Should the same components render to a string on native and `wasm32-wasi` targets, with the browser runtime hydrating the result?
5. **SAI.** What does `symbol.inspect` report for a component: its props as a signature, the signals it reads and writes, and its handlers' effects?

### Reflection

**Gap.** Code can't read a record's field list. Code that only needs to go through a record's fields (printing it, comparing it, serializing it, generating test inputs) has to be written by hand for each type or built into the compiler. TypeScript has both halves: `keyof T` and mapped types compute types from fields at compile time, and `Object.keys` lists them at run time. Struck records are fixed layouts, not hash maps, so neither half comes for free.

**Extension.** Three levels, each usable without the next:

1. **Run-time type descriptors.** The compiler emits one read-only descriptor per type that asks for it, in static storage: the type's name, size and alignment, and for each field its name, offset, size and type. Lowering already emits code for each type (show and drop glue), so this adds data, not a mechanism. Uses: debug printers, serializers and tools that read memory.

   ```struck
   let info = TypeInfo.of::<Player>();
   for f in info.fields { print(f.name); };
   ```

2. **Compile-time iteration over fields.** A loop over a record's fields, unrolled per field after monomorphization. It computes values only, the limit [compile-time evaluation](#compile-time-evaluation) already sets. The loop states a bound that every field's type must meet, and the body is checked against that bound once, not per field. So it is not Zig's duck-typed `comptime` ([not planned](10-not-planned.md)). Uses: `Eq`, `Hash`, `Show` and the testing ideas' `Generate` written in Struck instead of built into the compiler.

3. **Types computed from fields.** A type built from a record's field list, like TypeScript's `{ [K in keyof T]: T[K][] }`. With it, `Table<T>` (one column per field, [02 §07.03](../design/02-memory/07.03-collection-and-view-types/index.md)) could be written in Struck. Lowering produces tables as compiler-generated code instead, so this level would replace that code without changing any user program.

**Why additive.** Levels 1 and 2 add new names and a new loop form, and a program that doesn't use them is unchanged. A table's internals aren't visible to user code, so level 3 can replace the generated tables without changing how any program behaves.

**Open questions.**

1. **Cost of descriptors.** Does every type get a descriptor, or only one that asks for it (`@reflect`) or is named in `TypeInfo.of`? Every type costs binary size. Opting in keeps "you pay for what you use".
2. **Visibility.** Does a descriptor list fields without `pub`? If it does, any module can read a private field's name and offset, which goes against the record's visibility rules.
3. **Field bound syntax.** How does a level 2 loop state its bound (`for f in fields::<T>() where f.Type: Eq`), and how does a caller's type promise that every field meets it, so the check happens at the declaration and not at each use?
4. **Unions.** Do descriptors and field loops cover union variants as well (a loop over variants, each with its fields), or only records?
5. **Level 3 at all.** Level 3 computes types, which [01 §02.02](../design/01-foundation/02.01-design-goals.md) and [compile-time evaluation](#compile-time-evaluation) rule out ("computes data, never types or code"). Do tables alone justify it, or do they stay compiler-generated for good?
6. **SAI.** Does `type.inspect` report a type's descriptor, and can an agent see the code an unrolled field loop produces for one type?

### Error return traces

**Gap.** `try` returns an `Err` to the caller with no record of where it came from ([§09.05](../design/03-functional/09.05-error-handling-and-panic-model.md)). A `Result.unwrap` that panics five calls up reports only its own location. Finding where the error started means reading every caller, which costs a person time and an agent tokens.

**Extension.** As in Zig, each `try` that propagates an `Err` writes its source location into a small, fixed-size buffer kept for the current thread. When the panic report hook runs, or code asks for it, the trace lists the path the error took. Writing to the buffer doesn't allocate and doesn't unwind. When the trace is full, the oldest entries are dropped.

**Why additive.** The trace changes no value and no control flow. Only the report hook's output gains lines.

**Open questions.**

1. **Cost.** A build mode doesn't change what a program reports when it fails ([04 §11.04.09](../design/04-compiler/11.04-optimization-priorities/11.04.09-build-modes.md) rule 5), so the trace is on in every mode. What does the buffer cost a hot `try` in a `release` build?
2. **Reset.** When does the trace start over: when an `Err` is first created, or when a `Result` is matched and the error handled?
3. **SAI.** Should a test failure or a panic produced through `struck run` return the trace as structured data, with spans an agent can open?

### Allocation-failure sweeps in tests

**Gap.** Every allocating operation has a `try` variant that returns `Result` on out of memory ([§06.03](../design/02-memory/06.03-allocation.md)). The error paths after those calls run only when memory actually runs out, so tests almost never reach them.

**Extension.** A test can ask the runner to sweep allocation failures, as Zig's `std.testing.checkAllAllocationFailures` does. The runner first counts the allocations the test makes, then runs it once per allocation, with allocation N failing. Each run must return its error cleanly: no panic, and every value destroyed. The reference interpreter's allocation budget already makes allocation fail on demand. The sweep extends it to fail one chosen allocation instead of every allocation past a limit.

**Why additive.** The sweep is a test-runner option. Code and ordinary tests don't change. It belongs with the `test` blocks in [Possible testing ideas](#testing).

**Open questions.**

1. **Cost.** A test with N allocations runs N + 1 times. Should the sweep have a limit, or sample allocations when N is large?
2. **Scope.** Does the sweep fail allocations in `Global` only, or in every `Arena` too?
3. **Report.** When a run fails, the report names the allocation that failed, with its source location and the call chain.

### C header import

**Gap.** Every `extern` item and `@repr(C)` record is written by hand from a C header ([§12.05](../design/04-compiler/12.05-c-compatibility-and-ffi.md)). A hand copy can get a field, a size or a calling convention wrong, and the compiler can't tell.

**Extension.** As Zig's `translate-c` does, `struck bindgen header.h` reads a C header and writes the declarations: `@repr(C)` records into a `.srd` file and `extern` items into a `.sr` file. Each `extern` item gets no `@effects`, so it keeps every effect until a person narrows it. The tool reports what it could not translate (function-like macros, bit fields, variadic functions) as a list for a person to decide, rather than guessing.

C strings need a type that knows where they end. As Zig's `[:0]u8` does, a null-terminated slice records that a `0` byte follows its last element, so it can be passed to C as a `char *` without a copy.

**Why additive.** The tool only writes ordinary Struck source. A null-terminated slice is a new type, and no existing type changes.

**Depends on.** [raw pointers](../design/02-memory/06.06-raw-pointers.md), for C pointers that outlive a call, and native linking.

**Open questions.**

1. **When it runs.** Is the output checked into the project and regenerated by hand, or regenerated at build time from the header, like Zig's `@cImport`? A checked-in file is easier for an agent to read.
2. **Which C compiler.** Parsing headers needs a C frontend. Does Struck use libclang, or the C frontend from [bundled cross-compilation](#bundled-cross-compilation)?
3. **Names.** C names are often snake_case, and a wrong case is a Struck compile error. Does the tool rename them and keep the C name in an attribute?

### Bundled cross-compilation

**Gap.** Cross-compiling ([§12.04](../design/04-compiler/12.04-cross-compilation-interface.md)) needs a linker and C library headers for the target. Most systems don't have these, so `--target aarch64-linux` fails on a typical x86 machine.

**Extension.** As Zig does, the toolchain install includes C library headers and startup files for each supported target, plus a linker that handles every target. `struck build --target <t>` works on any host with no extra install.

**Why additive.** It changes what the toolchain install contains, not the language.

**Depends on.** More native targets.

**Open questions.**

1. **Size.** Headers for every target make the install larger. Are targets downloaded on first use instead?
2. **Which libc.** musl for static Linux builds, glibc when linking with system libraries, or both?

### Handle tables as their own type

**Gap.** Whether a table has stable row identities is set by `@handles` on the row type's declaration ([02 §07.02](../design/02-memory/07.02-column-and-row-access/index.md)), not by the container type. A reader of `mut t: Table<Player>` can't tell whether `pushHandle`, `get`, `getMut` and `removeHandle` exist, or whether the header is 24 or 48 bytes, without opening `Player`'s declaration. A row type is also locked into one mode: a handle-free scratch `Table<Player>` can't sit next to a handle-based one. T0068 (`type.table_without_handles`) exists only because the type doesn't carry the choice.

**Extension.** Two container types over the same `table` row type: `Table<T>`, plain SoA, and `HandleTable<T>`, which has every `Table` operation plus the handle operations and the generation bookkeeping. `@handles` goes away. A handle operation on a `Table` is then an ordinary missing-operation error, which could keep a hint pointing at `HandleTable`. `Handle<T>` stays keyed by the row type, and a handle still means something only for the table that issued it. This follows Rust, where `Vec<T>` and a slot map are separate types.

**Why additive.** It isn't, once 1.0 ships: removing `@handles` breaks existing declarations. Done before 1.0, it replaces the `@handles` design. Done after 1.0, `HandleTable<T>` is added and `@handles` stays as a deprecated spelling until a new edition removes it.

**Open questions.**

1. **Name.** `HandleTable<T>` (says what it adds, pairs with `Handle<T>`), `SlotTable<T>` (names the mechanism) or `Pool<T>` (short, but doesn't say SoA).
2. **Shared API.** Should the common operations (`push`, `remove`, `swapRemove`, `sortBy`, `retain`, `extend`, `clear`, column and row access) be listed twice in [02 §07.06](../design/02-memory/07.06-standard-collection-api/index.md), or come from a shared trait? Listing them twice is simpler.
3. **SAI.** `type.inspect`'s `table: { handles }` (1.6.0) would move to the container type, and removing the field is a breaking SAI change.
4. **What changes.** Parser (`TableOptions`), `src/typecheck/tables.rs`, the interpreter's `Handles`, T0068 in the catalog, the `tables/` fixtures, docs 01, 02 and 06, and the TextMate grammar. Estimate: half a day to a day.

## From the codebase review

A review of the compiler on 2026-12-08 judged `src/` against the goals in [01 §02.01](../design/01-foundation/02.01-design-goals.md). These of its findings are roadmap rows, and each row holds the finding's detail.

| Finding | Row |
| --- | --- |
| Any change re-checks the whole project, so check time becomes typing latency in an editor | 63 |
| `SymbolKey` holds strings and is cloned about 1,600 times outside tests | 72 |
| The reference interpreter is a second full implementation of the language; an interpreter of the typed IR would be one stage fewer per feature | 83 |
| WebAssembly is called a first-class target and nothing builds for it | 20 |
| A function nothing reaches is checked but never lowered, so a library's backend errors and IR-based facts depend on what it exports | 231 |

## Findings from the design rewrite

The design pages were rewritten with examples run through `struck check`. These are the places where the compiler and a page disagree, or where a page is unclear. Roadmap row 123 decides each.

### The compiler accepts what a page rejects

| Page | The page says | The compiler does |
| --- | --- | --- |
| 06 §15.03 "Naming", 05 §13.01 | A name in the wrong case is an `R` error | Accepts `type point` and `let Main_value`; the catalog has no such code |
| 04 §12.05 | A tuple can't cross the C boundary (A0001) | Accepts a tuple parameter in an `extern` signature |
| 04 §12.05 | Names in `extern` blocks are camelCase | Accepts `point_norm` |
| 06 §15.16 | `export` in a `.srd` file is an error | Accepts `export type A = …` |
| 06 §15.05 | Only a `type schema` record can be adopted as a variant | Accepts an ordinary record as `\| Rectangle` |
| 01 §05.03 | A record that holds itself through other types' payloads is T0030 | Accepts a record with a field `Option<Node>` of its own type |
| 02 §07.03.05, 07 §16.02 | A heterogeneous `Vec<Shape>` is outside the baseline and stays disallowed until it passes a gate | Accepts `Vec<Shape>` |
| 06 §15.06 "The declaration decides the call form" | A function without `this` is called only qualified (`Rect.unit()`) | Accepts `r.unit()` on a value, with no diagnostic; the catalog has no code for it |

### The compiler rejects what a page accepts

| Page | The page says | The compiler does |
| --- | --- | --- |
| 06 §15.09 | Integers have `tryDiv` and `tryRem` | T0006: no such method |

### A different code or text

| Page | The page says | The compiler does |
| --- | --- | --- |
| 05 §13.08 | A failed assert prints `assert failed at <place>: left 9, right 10` | `struck test` prints a `left:` and `right:` block |
| 02 §06.04 | A use of `RawShared` outside the prelude is R0023 | The catalog's R0023 text names only `RawBuffer` |
| 04 §11.03 | `LayoutField.type` is a `TypeExpr` | `symbol.inspect` gives a plain string in `closures[].environment.fields[]` |
| 04 §11.03 | `checked_files` holds `SourcePath`s, which end in `.sr` or `.srd` | `code.check` also lists `struck.json` and `tests/*.tests.sr` |

### Pages that disagree with each other

| Pages | The disagreement |
| --- | --- |
| 04 §11.02 | A program that checks cleanly "either builds or stops with A0002, a missing tool or the polymorphic-recursion error", and the same section describes lowering errors for constructs the backend can't lower |
| 04 §12.01 | "Every target in the priority table is 64-bit", and the table lists two `wasm32` targets |
| 02 §06.05 | "In that same order" after the record-update rule doesn't say which order |
