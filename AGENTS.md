# Struck Lang — Agent Guide

## Commands

- Before a commit: `scripts/full.sh` (or `scripts/full.sh --staged` when only some changes go in the commit): the suite (`scripts/test-all.sh`) and the 60 s fuzz on a snapshot of the tree in `target/full-run/`, so work goes on while it runs (start it in the background). It writes a progress line every 30 s, with each test running over 5 minutes; `scripts/full.sh --status` prints the last one. Run it once, when a plan item is implemented; see "Heavy runs".
- All tests in the working tree: `scripts/heavy.sh timeout 750 scripts/test-all.sh`: `cargo test --all-targets`. `--slow` adds the check that no test takes more than 20 s alone, which guards the suite's speed, and times each stage of `compiler/` against the Rust one on release builds (at most 1.5×): run it after adding a sweep or a slow test, or after a change to `compiler/`.
- Between steps: `scripts/quick.sh [<conformance id prefix>,…]` (about 60 s): the lib tests without the sweeps, and the conformance fixtures the change touches.
- Lib only: `cargo test --lib` · Conformance: `cargo test --test all conformance::`
- Format: `cargo fmt --all -- --check` · Lints: `cargo clippy --all-targets --locked -- -D warnings` (the pre-commit hook runs both on the staged files, and the VS Code extension's JSON and type check when `editors/vscode/` is staged)
- Native builds in tests are kept by their LLVM text and options next to the test binary (`struck-programs/`), so a program built before skips `clang`; `STRUCK_NO_CACHE=1` builds every one.
- Check time of each pass: `cargo test --release --lib prints_check_time -- --ignored --nocapture` (04 §11.01 "Check time" has the numbers to compare with). Run it after a change to a pass.
- Re-pin the lowering goldens (`tests/fixtures/ir/source/*.ir`): `scripts/bless.sh` (`conformance` or `all` for the conformance pins too; `all` takes about 100 s). It lists the files that changed; `--verify` re-runs the tests of those files without bless, and on a failure prints each panic and the failing tests.
- Re-pin conformance after an intended change: `STRUCK_BLESS=1 cargo test --test all conformance::` (diagnostics, facts, effects) and `STRUCK_BLESS=1 cargo test --lib accepts_conformance_fixtures_that_pin_a_run` (runs). Review every changed pin. To check or re-pin only some fixtures, add `STRUCK_CONFORMANCE_ONLY=<id prefix>,…` (`pipelines-valid-try,views-`): seconds instead of minutes, and the other pins stay as they are.

## Heavy runs

- **Heavy runs take turns.** A run that uses every core goes through `scripts/heavy.sh`: the full suite, `cargo test --test all conformance::`, the run pins, the docs examples. `scripts/bless.sh` and `scripts/fuzz.sh` take the lock themselves. A second run waits for the first (up to 3 minutes for the suite), then starts. Put `timeout` after `heavy.sh` (`scripts/heavy.sh timeout 750 scripts/test-all.sh`) so the wait doesn't count. `scripts/heavy.sh --status` says who holds the lock. It runs the command on every core but 4, at a lower priority, so the desktop stays usable (`STRUCK_CORES=<n>` for another count). `scripts/quick.sh` and filtered runs (one module, `STRUCK_CONFORMANCE_ONLY`) skip the lock.
- **Sweeps run in parallel.** A test that loops over fixtures, samples or cases runs them through `test_support::for_each_fixture` (one worker per core, every failure reported in order), never a `for` loop, and sits in a `sweep` module so `scripts/quick.sh` can skip it.

## Status

[docs/roadmap/00-index.md](docs/roadmap/00-index.md) links the pages of `docs/roadmap/`, which list the work still to do, in order, with dependencies and estimates.

## Layout

- `src/<stage>/`: one folder per stage. Order: lexer → parser → project → resolver → typecheck → ownership (cfg/build/flow) → effects (declared effects, fusion) → ffi/layout. `driver::analyze` runs them all. `sai/` + `jsonrpc/` serve the semantic model.
- `docs/design/`: language reference, the source of truth. Code follows the docs. One folder per document (`02-memory/`), one page per section (`06.03-allocation.md`), and a folder with numbered pages for a long section (`06.01-ownership-and-borrowing/06.01.02-moves.md`).
- Docs site: `docs/introduction.md` is its entry page, `docs/SUMMARY.md` its table of contents (a test checks it lists every page of `docs/learn/`, `docs/design/` and `docs/roadmap/`), `docs/book.toml` its mdBook config. `.github/workflows/docs-site.yml` deploys it to GitHub Pages on its own whenever a push to `main` changes `docs/`; there is no manual run. `docs/plan/` is not on the site.
- `docs/roadmap/11-drafts.md`: the designs that roadmap rows link, deleted section by section as rows are done. Not normative. An idea with no row is a line of the roadmap's "Maybe" table, and one that was turned down a line of its "Not planned" section.
- `docs/roadmap/`: the work still to do, on the docs site. `00-index.md` holds the contents table (rows per table) and the columns and rules, and links one page per area (`01-language.md`, `07-tooling.md`), with `09-maybe.md`, `10-not-planned.md` and `11-drafts.md` beside them.
- `docs/plan/NN-name.md`: the plan of the rows it names (`01-self-hosting.md`), deleted when they are done. Not on the site.
- `editors/`: editor support, one folder per editor (`vscode/`).
- `branding/`: the Struck icon (`struck.svg`, `struck.png`), its one copy in git. The docs build copies it to `docs/theme/favicon.*` and the extension's `vscode:prepublish` to `editors/vscode/icon.png`; both copies are in `.gitignore`.
- `compiler/assets/stl/types/core/<layer>.srd` + `compiler/assets/stl/src/core/<layer>.sr`: the standard library's sources (02 §08.02), one file per layer (`core`, `alloc`, `collections`, `io`, `concurrent`), laid out as a Struck package with no manifest. `src/project/prelude.rs` joins them in that order into the two prelude texts, `<core>/prelude.srd` and `<core>/prelude.sr`, which are the one module `core`. Put a declaration in its layer's file. Every library name is ambient: no `import` names one. The manifest field that picks layers is `stl`. The lowering goldens (`tests/fixtures/ir/source/*.ir`) print no position in these files, so a change to them moves no golden unless it changes the IR.
- `src/project/known.rs`: the one table of what the compiler knows about prelude operations by name (allocates, destroys elements, chain role). Add an operation's facts there, never as a name list in a stage.
- `tests/fixtures/conformance/<concern>/{valid,invalid}/` + `manifest.json`: add concern folders.
- `src/ir/`: the typed IR (text form, parser, printer, verifier); `tests/fixtures/ir/*.ir` are its goldens, `tests/fixtures/ir/source/` holds lowering goldens (`.sr` → `.ir`, re-pin with `STRUCK_BLESS=1`).
- `src/target/` (target table), `src/effect/` (`Effect` and `EffectSet`), `src/ir/layout.rs` (the bytes of IR values) and `src/runtime.rs` (the interface to the C runtime) depend on no stage. `tests/all/layering.rs` fails when two top-level modules depend on each other: put shared items in a module below both.
- `src/lower/` → `src/llvm/` → `src/native/`: lowering to IR, LLVM text, `clang` build and run; `compiler/assets/runtime/struck_rt.c` is the C runtime. Both are assets of `compiler/` (its `struck.json` lists them), so both compilers build in the same files. `native::tests` compares native runs with the interpreter (needs `clang`).
- `src/format/`: the formatter (06 §15.15): prints the lexer's tokens, the tree decides breaks, and the output is checked to parse to the same tree. `tests/fixtures/format/<name>/{input,expected}.{sr,srd}` are its goldens. Conformance fixtures are not formatted: their pins depend on their text.
- `packages/<name>/`: the packages of 05 §14.01.09 kept in this repository, each a library project with a README. One names another by `url` and `version`, as a project outside the repository would, so a new feature of one is released before another uses it. CI checks and tests each with the compiler it built. `examples/swatch/` depends on both by path.
- `tests/fixtures/benchmarks/<workload>/`: the programs for 07's Struck-versus-Rust suite, each with a pinned checksum.

## Rules

- **Roadmap rows:** start a row only when its prerequisites are done. Before starting, write its plan as `docs/plan/NN-name.md`; within a step, do Do → Tests first → Docs → Acceptance. When the row is done, move what it decided into `docs/design/`, then delete the plan and the row. A roadmap page never mentions a plan: the plan names its rows and links the roadmap, not the other way round.
- **New syntax:** a plan for new surface syntax states first whether the parser can turn the form into syntax-tree forms that exist already.
  - If it can: desugar in the parser, keep the written form's span on the new nodes, and add a conformance fixture that pins a diagnostic inside the form (the range must point at the text the user wrote).
  - If it can't: the plan has one step for each stage the form reaches: typecheck, ownership, interpreter, lowering, LLVM, SAI.
- **New inference rule:** the plan names the type-checker phase that decides the new form and, if it can't be decided where it is seen, the deferred list it joins (04 §11.01 "Type checker phases"). `infer_expression`, `infer_call` and `check_statement` are each a `match` that names one method per form: a new form gets its own method, never an inline arm.
- **Open items:** nothing "Not done" or deferred may live only in a plan. Add it to the roadmap as a row, with its prerequisites, estimate and description, after the rows it needs.
- **Bugs found along the way:** when work turns up a bug it wasn't looking for, fix it then if the fix is small (about an hour: one cause, one place, a failing test first), and say so in the report. Otherwise report it and add it as a row of `docs/roadmap/08-bugs.md`, with the smallest program that shows it, the code it gives and the section it breaks.
- **Test-first:** every new rule starts as a failing test.
- **Diagnostics:** `Diagnostic::error(code, message, range)`; the catalog gives the rule, so a code has one rule. In a checker, `self.error(code, message, range)` pushes it. Codes are `XNNNN` (L lexer, P parse, R resolution, T type, O ownership, U unsafe, A ABI, B layout, F FFI, M manifest, V verification: a test that failed, W lint warning). Rules use dot form (`ownership.destructor_effect`). Every emitted code must be registered in `src/diagnostic/catalog.rs` (a test checks this). Tests assert pinned codes. No conformance golden may break unless the change intends it.
- **Names as values:** an effect is an `effect::Effect`, never a string: compare `Effect::Panic`, and turn a set into names only in a message or the semantic model. Build a method's or variant's key with `SymbolKey::member` and split it with `split_member`, never with `format!` or `split`.
- **Comments:** a comment, doc comment or message cites a design section (`04 §11.02`) or nothing. Never a plan, a plan's step or slice, or a phase: plans are deleted when their row is done. `tests/all/comments.rs` checks `src/` and `compiler/assets/`.
- **Design pages:** `tests/all/docs.rs` checks them.
  - Names: a section is `NN.MM`, both parts two digits, in the file name and the title (`06.03-allocation.md`, `# §06.03 Allocation`); the file name is the title in lower case with hyphens. A page of a section folder adds a third number.
  - Form: one sentence that says what the page is about, an example, the rules as a list or table, the diagnostics the rules give, then "See also". About 1,200 words at most; a longer section becomes a folder.
  - A rule about code is shown by an example that `struck check` accepts, or rejects with the stated code. `tests/all/docs/examples.rs` checks every `struck`, `struck-types` and `struck-tests` block of `docs/learn/` and `docs/design/` (`STRUCK_DOCS_ONLY=<path text>,…` for some pages):
    - A code at the start of a line's comment (`// T0040: …`, `// O0003, O0010`) is a pin: the block gives exactly its pins, each on its line. A block with no pin is accepted.
    - Each block is checked with the page's other pin-free `struck-types` blocks and impl-only `struck` blocks, nearest first, leaving out one that declares a name the block's file has already. Words after the language add to that: `id=<name>` names a block, `uses=<name>` (repeatable) joins a named block, `alone` takes no shared block, and `file=<path>` puts the block in another file of the project (`file=src/geometry.sr`).
    - A `struck-types` block shown without its bodies is not asked for them (R0013, R0016, T0040), unless it pins them.
  - An illustration no check can run (a prelude declaration, an IR excerpt, a `…` placeholder) is a `struck-sketch` block: highlighted as Struck, never checked.
  - One home per concept: explain it on one page and link to that page from the others.
  - No word about time (`today`, `yet`, `planned`, `already`): a page states the design, and what isn't built is a roadmap row. Only the SAI changelog says when.
  - No link to a plan or to a page of `docs/roadmap/`.
  - Code cites a section as `02 §06.01`, with a heading in quotes when it helps (`04 §11.01 "Check time"`). Renaming a heading the code cites breaks the test.
- **Keywords:** add them only in `src/lexer/helpers.rs`. Project paths check them through `lexer::is_reserved_word`.
- **SAI:** every feature exposes its model through SAI. A new entry point that checks outside source must run on `driver::on_large_stack`.
- **Modules:** `types/*.srd` holds schemas, `src/*.sr` holds implementations.
- **Releases:** release-please (`release-please-config.json`, `.release-please-manifest.json`, `.github/workflows/release-please.yml`) versions four components: the compiler (`struck`, the crate at the root), the VS Code extension (`vscode`, `editors/vscode/`) and the packages `color` and `cli` (`packages/color/`, `packages/cli/`, release type `simple`, which writes the version into the package's `struck.json`). Never bump a version or edit a `CHANGELOG.md` by hand.
  - Commit messages are Conventional Commits, and a commit's type decides the bump: `fix:` patch, `feat:` minor, `feat!:` or a `BREAKING CHANGE:` footer major (minor while below 1.0). `perf:` and `revert:` appear in the notes; `docs:`, `refactor:`, `test:`, `ci:` and `chore:` release nothing. A commit counts for the component whose folder it changes.
  - On a push to `main`, release-please opens or updates one release pull request with the bumps and the changelogs. Merging it tags each changed component (`struck-v<version>`, `vscode-v<version>`, `color-v<version>`, `cli-v<version>`), makes its GitHub release with the notes, and runs `release.yml` (the compiler's binaries, attached to the release) or `publish-vscode-ext.yml` (the VS Code Marketplace and Open VSX, and the `.vsix` attached to the release).
  - After any release, `release-please.yml` merges `main` into `dev` and pushes it; on a conflict that job fails, and `main` is merged into `dev` by hand.
  - `docs/changelog/compiler.md` includes `CHANGELOG.md` and `docs/changelog/vscode.md` includes `editors/vscode/CHANGELOG.md`; `docs-site.yml` redeploys when either changes. On every build, `scripts/docs-changelog.py` (an mdBook preprocessor) gives those pages a version heading without its link, which moves to the line below it, and drops the trailing `## Changelog`.

## Code style

- Folder `mod.rs` is the entry point. Tests go in `tests.rs` (`#[cfg(test)] mod tests;`), or in a `tests/` folder with one file per concern, named like the conformance folders, when they pass 1,500 lines. Helpers go in `test_helpers.rs`.
- Test names: `accepts_…` / `rejects_…`. Asserts: `assert!(cond, "why {got:?}")`.
- Full-pipeline tests use `crate::test_support::TempProject` (`::new(name)` + `.write(path, text)`, `::with_source(name, src)` for `src/main.sr` alone, or `::with_files(name, types, src)` to add `types/main.srd`). Don't add another temp-project helper. For source in and diagnostics out, use `driver::test_helpers::check_source(types, source)` with `codes` or `has_code`, or `check_codes(types, source)` for the codes alone.

## Writing Struck

The mistakes that cost the most when porting Rust to `compiler/`. Check with `target/debug/struck check --root compiler`, not the `struck` on PATH. The editor reformats a file when it is saved, so read it again before an edit. A `continuation.stale` result means a file changed while the check ran: run it again.

- **Early exits.** There is no `break`, `continue`, `loop`, `?` or prefix `*`.
  - A `let … else` block must leave, with `return` or a `panic`.
  - Inside a loop, use a flag (`let mut more = true; while (more && …) { …; more = Option.isSome(this.takeSymbol(Symbol.Comma)); }`) or a test in the condition (`while (Option.isSome(f())) { let x = Option.unwrap(f()); … }`).
  - In place of `continue`, use an `else` branch. In place of a deep `break`, use a helper method that returns `Option`.
  - `|> try` works only in a function that returns an `Option` or a `Result`.
- **Views and moves.**
  - An `is` binding is a read view (02 §06.01.06).
  - To take the value: `if (Option.isSome(x)) { let v = Option.unwrap(move x); … }`, a `match` on an owned value, or a `let … else` on an owned place.
  - A `mut` binding in a pattern is a writable view, never an owned value. Bind plainly, then `let mut v = x;`.
  - A `match`, `let … else` or `is` on a field of a read value moves its bindings (O0010). Bind the field first: `let kind: View<ExpressionKind> = expression.kind;`, then `match (kind)`.
  - Out of a view, a `String` moves with `.clone()`. The syntax-tree types implement no `Clone`: read them in place, or rebuild the node from its `Copy` fields.
  - To take a part out of a place you can only change, swap something in: `let old = Mem.replace(mut node.kind, ExpressionKind.Placeholder);`.
  - A tuple pattern on a view binds views of its parts: `if (entry is (module, declaration))` reads both, with no `.clone()` of the tuple.
- **Marks.**
  - An argument to a `move` parameter is written `move x` (`this.error(code, message, move range)`, `Vec.push(mut v, move x)`), except a temporary, which takes no mark.
  - `match (move x)` and `return move x` are no forms: write `match (x)` and `return x`.
  - A parameter that is drained is `move mut`.
- **Types.**
  - A string literal is `str`: a `String` parameter takes `String.from("…")`.
  - A local that holds a `str` from a call is a view (O0004): make it a `String`.
  - A function that returns a view writes its return type out: behind a type alias it gives O0005 (row 365).
  - A variant value types as its own variant, so give the type when a local is assigned another variant later, or when a literal lists several variants: `let mut form: VariantForm = VariantForm.Named;`, `let operators: Vec<(Symbol, BinaryOperator)> = Vec.from([…]);`.
  - A `for` over an array literal needs the literal bound first: `let prefixes: Array<str, 3> = […];`. So does a `for` over a call's result (T0015): `let names = privateTypes(); for (let name in names)`.
  - A nominal type is built with `.from` (`NodeId.from(n)`).
  - A `dyn Fn` states its effects: `dyn Fn(mut Parser) -> Option<T> @effects(alloc)`.
  - A free function passed to a `dyn Fn` parameter is bound to a local first (`let classify = orOperator; f(classify)`): a bare name gives O0004 (row 355). A method path (`Parser.parseUnary`) passes as it is.
  - A `Box<T>` reads as its `T`, and there is no way to take the `T` out.
- **Library gaps.** There is no `usize.max()`. `usize.from` takes no `u32` (T0059): a byte offset becomes a `usize` with `usize.fromLossy`. There is no `Vec.truncate`, `Vec.pop` or `Option.take`: use `Vec.remove`. Consume a `Vec` with `for (let x in Vec.drain(mut v))`. There is no `Result.unwrapErr`: `match` on the result.
- **Tables.** There is no `static`: a Rust `const` table becomes a function that returns it (`manifestFields()`), and an `include_str!` an `Asset.bytes("stl/…")` of a file the manifest's `assets` lists.
- **Tests.** `struck test` starts no process, so a test can't run `git` (`Command` gives `NotFound`), and it can't catch a panic: name what replaces such a test in a comment line that starts with the Rust test's camel-case name (`// rejectsAPanic: not ported, …`). A test that checks source uses `driver:test_helpers` (`checkCodes`, `checkSource`, `checkRoot`), which runs the resolver and the type checker. `struck test <file>` checks the whole project first, so one broken test file stops every run.
- **Modules.**
  - Every method in `src/<path>.sr` needs its signature in an `impl` block of `types/<path>.srd` (R0014).
  - A submodule (`parser:records`) can't read a private field of its parent's type (R0024): make the field `pub`.
  - A function from another module is imported: `import lexer:part_format(partFormat);`, `import parser(maxNesting);`. No parameter or local may have an imported name (R0010).
- **Syntax.**
  - A statement `match` ends with `};`.
  - `{` in a string literal is `\{`.
  - Words such as `table`, `copy`, `loop`, `clone`, `export`, `schema`, `nominal` and `parallel` are keywords and can't name a local, a method or a file (`parallels.tests.sr`).
  - `_` is no pattern, so a `match` has no catch-all arm: use `is` and `if`/`else`.

## Docs to update with code

| Change | Also update |
| --- | --- |
| Parser rule | `docs/design/06-syntax/` |
| Type rule | `docs/design/01-foundation/` |
| Ownership rule | `docs/design/02-memory/` |
| FFI/layout rule | `docs/design/04-compiler/` |
| Standard library abstraction | `docs/design/02-memory/` |
| New, renamed or removed design page | The folder's `index.md` and `docs/SUMMARY.md` |
| Keyword, literal or operator syntax | `editors/vscode/syntaxes/struck.tmLanguage.json` |

## Fuzzing

`src/sai/fuzz_tests.rs` (64 cases by default in `cargo test`, spread over every core). Long run: `scripts/fuzz.sh` (60 s: one release process per core, each running cases until the time is up; `scripts/fuzz.sh 600` for ten minutes, `SEED=<n>` for other cases). It prints how many cases ran, and for a failure the seed and the first failing cases. After a stack overflow, the inputs that were running are in `struck-fuzz-case-<seed>-<case>.txt` in the system temp directory.
