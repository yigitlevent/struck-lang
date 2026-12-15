# Drafts

[Roadmap](00-index.md)

**Status: drafts, not numbered, not normative.** Every section here is the design of a [roadmap](00-index.md) row. When a row is done, what it decided moves into the numbered documents, and its section and its line in the [index](#index) are deleted from this file. An idea that has no row is a line of the roadmap's [Maybe](09-maybe.md) table, and one that was turned down is in its [Not planned](10-not-planned.md) section.

## Contents

- [Index](#index): each section and its row
- [Functional programming](#functional-programming): FP §5 and §13
- [Testing](#testing): Testing §5 to §9
- [Future extensions](#future-extensions)
- [From the codebase review](#from-the-codebase-review-rows-20-72-231-341)

## Index

| Section | Row |
| --- | --- |
| [FP §5](#fp-5-variant-typed-errors-row-194) variants given to a generic parameter | 194 |
| [FP §13](#fp-13-column-queries-on-tables-row-61) column queries | 61 |
| [Testing §5](#testing-5-trait-laws-for-free-row-45) | 45 |
| [Testing §6](#testing-6-the-report-row-46) | 46 |
| [Testing §9](#testing-9-token-cost-for-agents-row-70) | 70 |
| [Enum-indexed arrays and bit sets](#enum-indexed-arrays-and-bit-sets-row-210) | 210 |
| [C header import](#c-header-import-row-229) | 229 |
| [Handle tables as their own type](#handle-tables-as-their-own-type-row-230) | 230 |
| [Bundled cross-compilation](#bundled-cross-compilation-row-232) | 232 |
| [Error return traces](#error-return-traces-row-233) | 233 |
| [Allocation-failure sweeps in tests](#allocation-failure-sweeps-in-tests-row-234) | 234 |
| [Abort cleanup](#abort-cleanup-row-236) | 236 |
| [UI components for `wasm32-browser`](#ui-components-for-wasm32-browser-row-237) | 237 |
| [From the codebase review](#from-the-codebase-review-rows-20-72-231-341) | 20, 72, 231, 341 |

## Functional programming

Struck promises F#-inspired functional programming ([01](../design/01-foundation/index.md)). The pieces are there: unions, exhaustive `match` as a value, `|>` with `$`, `Option`/`Result` combinators, immutable `let`. But a program written in that style still reads like C, because function bodies, lambdas and pattern matching are verbose and some callbacks can't do their job.

The aim is that the functional version of a program is also its shortest version, with nothing hidden: no implicit conversions, no whitespace-sensitive syntax and no loss of exhaustiveness.

`examples/calculator/` is a calculator written in a functional style: the parser is a recursion that passes the position by value and returns `(value, next)`, and one syntax tree evaluates as `i64` and as an exact fraction through a user trait. It checks with no diagnostics. The gap in FP §5 was hit while writing it, and its "today" claim was checked against the parser and checker.

In this part, a bare `§N` means FP §N.

### FP §5. Variant-typed errors (row 194)

**Today.** A written variant takes its union's type where a union is expected (01 §05.03), but `okOr`'s error is a type parameter, so `okOr($, CalcError.Overflow { at: at })` infers `E` as the variant `CalcError.Overflow`, and `|> try` fails with T0057; `.Overflow { at: at }` there is T0092. The calculator writes a `let e: CalcError = …;` line before each such `okOr` only to fix that. The fix is in inference: the `try`'s expected `Result<_, CalcError>`, or the function's error type, should reach the variant.

### Beyond syntax

§5 came from writing the calculator. §13 came from a design discussion afterwards and has not been tried on a program. It addresses a cause §5 leaves alone: data is expensive to write. Its "today" claims are taken from 03, 06 and the prelude, not from running the checker.

### FP §13. Column queries on tables (row 61)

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
| Nothing | Picks which tests to run, and keeps fixtures in step with renames, moves and type changes (row 44) |

**The tools do the bookkeeping, not the programmer or the agent.** Anything `struck test` can do mechanically, it does, and the report says what it did. The report lists only what needs judgment: a failing test, or a function no test calls. An agent never has to read a fixture folder, decide which tests to run, or match up orphaned files.

Every section uses this code:

```struck
// types/shapes.srd
type schema Rectangle = { width: f32; height: f32; }
type Shape = | Circle { radius: f32 } | Rectangle | { side: f32 } | 42 | Hexagon;

// src/shapes.sr
export let area(shape: Shape): f32 {
  return match (shape) {
    | Circle { radius }           => { PI * radius * radius }
    | Rectangle { width, height } => { width * height }
    | { side }                    => { side * side }
    | 42                          => { 42.0 }
    | Hexagon                     => { 0.0 }
  };
}
```

### Testing §5. Trait laws, for free (row 45)

Some tests are the same for every program. When a package implements a standard trait, `struck test` checks its laws with generated inputs. The programmer writes nothing:

| Impl | Checked |
| --- | --- |
| `Eq` | `a == a`; `a == b` gives the same result as `b == a` |
| `Ord` | Consistent with `Eq`; antisymmetric; transitive |
| `Clone` on an `Eq` type | `a.clone() == a` |
| `From<T>` with a matching `TryFrom` | `T.tryFrom(U.from(x)) == Some(x)` |
| `@repr` unions | `Status.tryFromRepr(Status.toRepr(s)) == Some(s)` |

Float values are left out of laws that use `==`, because `NaN != NaN`. A generic impl is checked at the type arguments the program uses. A failing law is reported like a failing test, with the shrunk input.

### Testing §6. The report (row 46)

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

### Testing §9. Token cost for agents (row 70)

Rough estimates, not measurements. Compared with writing tests without these features:

- **One test with parameters replaces several examples.** That is most of the saving: roughly 30–50% fewer test tokens for pure functions.
- **The failing-assert values and the shrunk input** make one fix-and-rerun round more likely to succeed, and each round costs a full context of tokens.
- **Trait laws** are tests that are never written.
- **Pure tests fail during `struck check`**, so an agent learns about a wrong answer in the same step as a type error.

### Testing decisions

| Question | Decision |
| --- | --- |
| Trait laws | Checked for standard traits only, with no code from the programmer ([§5](#testing-5-trait-laws-for-free-row-45)) |
| Reporting | Parameterized tests state how many inputs they checked; untested exported functions are listed ([§6](#testing-6-the-report-row-46)) |
| Coverage | `struck test --coverage` counts functions, `match` arms, branches, short-circuit sides and comparison boundaries; `--uncovered` prints only gaps; reported as "reached", never "tested" ([§6.1](#testing-61-coverage)) |
| Dropped from earlier drafts | Contracts (`@requires`/`@ensures`), refinements in this draft, user-written laws, `const` rules, prover settings, runtime checks, mutation checks, snapshots. Nominal types are [01 §05.07](../design/01-foundation/05.07-nominal-types.md); invariants are row 79 |
| Placement | Roadmap rows 45 (§5), 46 (§6) and 70 (§9). Tests with parameters, their fixtures and test selection are row 44, which these sections build on |

## Future extensions

These sections came from the former document 08, Future extensions. Each one is additive: adding it must not change the meaning of existing code.

### Enum-indexed arrays and bit sets (row 210)

**Gap.** A payload-free union with named cases (`| Red | Green | Blue`) can't index storage directly. A table of one value per case is written as a `match` or as an `Array` indexed by numeric codes, and the compiler checks neither that every case has a value nor that the index is a case. A set of flags is a `u32` with hand-written masks.

**Extension.** Two prelude types, taken from Odin's `[Enum]T` and `bit_set[Enum]`:

- `EnumArray<E, T>` holds one `T` per case of `E`. Its literal must name every case, and leaving one out is an exhaustiveness error like a `match` without an arm. `colors[Color.Red]` never fails a bounds check.
- `EnumSet<E>` holds one bit per case of `E`, stored in the smallest unsigned integer that fits. It has `insert`, `remove`, `contains` and the set operators through the standard operator traits.

```struck
let names: EnumArray<Color, str> = EnumArray { Red: "red"; Green: "green"; Blue: "blue"; };
let mut seen: EnumSet<Color> = EnumSet.empty();
seen.insert(Color.Red);
```

**Why additive.** These are new library types with no new syntax. `E` must be a payload-free union; any other type argument is a type error.

**Open questions.**

1. **Literal form.** Does `EnumArray` need its own literal, or can it be built with `EnumArray.fromFn(f)`, which calls `f` once per case?
2. **Case codes.** When cases have numeric codes (`| Ok = 200`), is the array still dense, indexed by case order rather than by code?
3. **Layout.** Both types should have a fixed layout that `layout.inspect` reports, so `EnumSet` can cross `extern "C"` as an integer. It is named apart from the growable `BitSet` of `usize` (02 §07.03.06).

### Abort cleanup (row 236)

**Gap.** A panic aborts without running destructors ([§09.05](../design/03-functional/09.05-error-handling-and-panic-model.md)). Some resources — a log buffer, a terminal mode, a lock file — should be flushed or restored even then.

**Extension.** An opt-in `@abort_cleanup` on a type registers a non-allocating, non-blocking cleanup routine that the panic report hook runs before aborting.

**Constraints.** It is a separate mechanism with its own restricted context. It must never be a build flag that changes what ordinary destructors do, and it adds no unwinding.

### UI components for `wasm32-browser` (row 237)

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

### Error return traces (row 233)

**Gap.** `try` returns an `Err` to the caller with no record of where it came from ([§09.05](../design/03-functional/09.05-error-handling-and-panic-model.md)). A `Result.unwrap` that panics five calls up reports only its own location. Finding where the error started means reading every caller, which costs a person time and an agent tokens.

**Extension.** As in Zig, each `try` that propagates an `Err` writes its source location into a small, fixed-size buffer kept for the current thread. When the panic report hook runs, or code asks for it, the trace lists the path the error took. Writing to the buffer doesn't allocate and doesn't unwind. When the trace is full, the oldest entries are dropped.

**Why additive.** The trace changes no value and no control flow. Only the report hook's output gains lines.

**Open questions.**

1. **Cost.** A build mode doesn't change what a program reports when it fails ([04 §11.04.09](../design/04-compiler/11.04-optimization-priorities/11.04.09-build-modes.md) rule 5), so the trace is on in every mode. What does the buffer cost a hot `try` in a `release` build?
2. **Reset.** When does the trace start over: when an `Err` is first created, or when a `Result` is matched and the error handled?
3. **SAI.** Should a test failure or a panic produced through `struck run` return the trace as structured data, with spans an agent can open?

### Allocation-failure sweeps in tests (row 234)

**Gap.** Every allocating operation has a `try` variant that returns `Result` on out of memory ([§06.03](../design/02-memory/06.03-allocation.md)). The error paths after those calls run only when memory actually runs out, so tests almost never reach them.

**Extension.** A test can ask the runner to sweep allocation failures, as Zig's `std.testing.checkAllAllocationFailures` does. The runner first counts the allocations the test makes, then runs it once per allocation, with allocation N failing. Each run must return its error cleanly: no panic, and every value destroyed. The reference interpreter's allocation budget already makes allocation fail on demand. The sweep extends it to fail one chosen allocation instead of every allocation past a limit.

**Why additive.** The sweep is a test-runner option. Code and ordinary tests don't change. It belongs with the `test` blocks in [Possible testing ideas](#testing).

**Open questions.**

1. **Cost.** A test with N allocations runs N + 1 times. Should the sweep have a limit, or sample allocations when N is large?
2. **Scope.** Does the sweep fail allocations in `Global` only, or in every `Arena` too?
3. **Report.** When a run fails, the report names the allocation that failed, with its source location and the call chain.

### C header import (row 229)

**Gap.** Every `extern` item and `@repr(C)` record is written by hand from a C header ([§12.05](../design/04-compiler/12.05-c-compatibility-and-ffi.md)). A hand copy can get a field, a size or a calling convention wrong, and the compiler can't tell.

**Extension.** As Zig's `translate-c` does, `struck bindgen header.h` reads a C header and writes the declarations: `@repr(C)` records into a `.srd` file and `extern` items into a `.sr` file. Each `extern` item gets no `@effects`, so it keeps every effect until a person narrows it. The tool reports what it could not translate (function-like macros, bit fields, variadic functions) as a list for a person to decide, rather than guessing.

C strings need a type that knows where they end. As Zig's `[:0]u8` does, a null-terminated slice records that a `0` byte follows its last element, so it can be passed to C as a `char *` without a copy.

**Why additive.** The tool only writes ordinary Struck source. A null-terminated slice is a new type, and no existing type changes.

**Depends on.** [raw pointers](../design/02-memory/06.06-raw-pointers.md), for C pointers that outlive a call, and native linking.

**Open questions.**

1. **When it runs.** Is the output checked into the project and regenerated by hand, or regenerated at build time from the header, like Zig's `@cImport`? A checked-in file is easier for an agent to read.
2. **Which C compiler.** Parsing headers needs a C frontend. Does Struck use libclang, or the C frontend from [bundled cross-compilation](#bundled-cross-compilation-row-232)?
3. **Names.** C names are often snake_case, and a wrong case is a Struck compile error. Does the tool rename them and keep the C name in an attribute?

### Bundled cross-compilation (row 232)

**Gap.** Cross-compiling ([§12.04](../design/04-compiler/12.04-cross-compilation-interface.md)) needs a linker and C library headers for the target. Most systems don't have these, so `--target aarch64-linux` fails on a typical x86 machine.

**Extension.** As Zig does, the toolchain install includes C library headers and startup files for each supported target, plus a linker that handles every target. `struck build --target <t>` works on any host with no extra install.

**Why additive.** It changes what the toolchain install contains, not the language.

**Depends on.** More native targets.

**Open questions.**

1. **Size.** Headers for every target make the install larger. Are targets downloaded on first use instead?
2. **Which libc.** musl for static Linux builds, glibc when linking with system libraries, or both?

### Handle tables as their own type (row 230)

**Gap.** Whether a table has stable row identities is set by `@handles` on the row type's declaration ([02 §07.02](../design/02-memory/07.02-column-and-row-access/index.md)), not by the container type. A reader of `mut t: Table<Player>` can't tell whether `pushHandle`, `get`, `getMut` and `removeHandle` exist, or whether the header is 24 or 48 bytes, without opening `Player`'s declaration. A row type is also locked into one mode: a handle-free scratch `Table<Player>` can't sit next to a handle-based one. T0068 (`type.table_without_handles`) exists only because the type doesn't carry the choice.

**Extension.** Two container types over the same `table` row type: `Table<T>`, plain SoA, and `HandleTable<T>`, which has every `Table` operation plus the handle operations and the generation bookkeeping. `@handles` goes away. A handle operation on a `Table` is then an ordinary missing-operation error, which could keep a hint pointing at `HandleTable`. `Handle<T>` stays keyed by the row type, and a handle still means something only for the table that issued it. This follows Rust, where `Vec<T>` and a slot map are separate types.

**Why additive.** It isn't, once 1.0 ships: removing `@handles` breaks existing declarations. Done before 1.0, it replaces the `@handles` design. Done after 1.0, `HandleTable<T>` is added and `@handles` stays as a deprecated spelling until a new edition removes it.

**Open questions.**

1. **Name.** `HandleTable<T>` (says what it adds, pairs with `Handle<T>`), `SlotTable<T>` (names the mechanism) or `Pool<T>` (short, but doesn't say SoA).
2. **Shared API.** Should the common operations (`push`, `remove`, `swapRemove`, `sortBy`, `retain`, `extend`, `clear`, column and row access) be listed twice in [02 §07.06](../design/02-memory/07.06-standard-collection-api/index.md), or come from a shared trait? Listing them twice is simpler.
3. **SAI.** `type.inspect`'s `table: { handles }` (1.6.0) would move to the container type, and removing the field is a breaking SAI change.
4. **What changes.** Parser (`TableOptions`), `src/typecheck/tables.rs`, the interpreter's `Handles`, T0068 in the catalog, the `tables/` fixtures, docs 01, 02 and 06, and the TextMate grammar. Estimate: half a day to a day.

## From the codebase review (rows 20, 72, 231, 341)

A review of the compiler on 2026-12-08 judged `src/` against the goals in [01 §02.01](../design/01-foundation/02.01-design-goals.md). These of its findings are roadmap rows, and each row holds the finding's detail.

| Finding | Row |
| --- | --- |
| Any change re-checks the whole project, so check time becomes typing latency in an editor | 341 |
| `SymbolKey` holds strings and is cloned about 1,600 times outside tests | 72 |
| WebAssembly is called a first-class target and nothing builds for it | 20 |
| A function nothing reaches is checked but never lowered, so a library's backend errors and IR-based facts depend on what it exports | 231 |
