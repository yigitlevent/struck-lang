# Struck Lang — Agent Guide

The work still to do is in [GitHub issues](https://github.com/yigitlevent/struck-lang/issues). Writing Struck code (`compiler/`, `packages/`, `examples/`): read [compiler/AGENTS.md](compiler/AGENTS.md) "Writing Struck" first.

## Commands

| When | Command |
| --- | --- |
| Between steps (~5 min) | `scripts/quick.sh [<conformance id prefix>,…]`: every test of `compiler/` but the sweeps, plus the conformance fixtures named |
| Once per finished item, before a commit | `quick.sh` with the touched fixtures, plus the touched area's sweep files in one run (`struck test --native --root compiler tests/native` or a file; lowering: `scripts/bless.sh --verify`); `scripts/fuzz.sh 60` after a change to the parser, resolver, type checker, ownership or SAI. The PR's CI runs the rest: the fixed point, format, every test (split over nine jobs by `scripts/ci-tests.sh`), the packages, the extension (nothing on Windows, [#176](https://github.com/yigitlevent/struck-lang/issues/176)). On the release PR it skips the tests of `compiler/` |
| A change that reaches every test (stl, runtime, `lower/`, `llvm/`, `native/`) | `scripts/full.sh [--staged]` in the background: builds the snapshot's compiler, then suite + 60 s fuzz, in `target/full-run/`; `--status` prints its progress |
| Before `dev` merges into `main` | `scripts/fuzz.sh 600` and `scripts/heavy.sh timeout 1800 scripts/test-all.sh --slow`: CI runs no fuzz cases and no 20 s check |
| Whole suite | `scripts/heavy.sh timeout 1800 scripts/test-all.sh [--slow]`; `--slow` also fails a test outside a sweep over 20 s |
| Some tests | `struck test --native --root compiler [path] [--skip <text>]… [--shard <i>/<n>]` (`STRUCK_TEST_THREADS=<n>`, `STRUCK_TEST_TRACE=1`); the compiler is `target/fixed/stage2` |
| Format | `struck fmt --check --root compiler` (`struck fmt` writes it; the pre-commit hook checks the staged projects) |
| Check time | `STRUCK_CHECK_TIMES=1 struck check --root compiler`; stay under 60 s, compare with 04 §11.01 "Check time" |
| The compiler builds itself | `scripts/fixed-point.sh [first compiler]`: stages 1–3 of `compiler/` in `target/fixed/`, stages 2 and 3 compared (04 §11.01.01). The first compiler is the argument, else `$STRUCK`, else the release `scripts/bootstrap.json` pins (downloaded, checksum checked) |
| Pin a new first compiler | `scripts/pin-release.sh <version>`: downloads the release's Linux archive, checks it against the release's `SHA256SUMS` and writes `scripts/bootstrap.json` |
| Fuzz | `scripts/fuzz.sh [seconds]` (`SEED=<n>` for other cases); after a stack overflow the inputs are in `struck-fuzz-case-<seed>-<case>.txt` in the temp dir |

Re-pinning after an intended change (review every changed pin):

| Pins | Command |
| --- | --- |
| Lowering goldens (`tests/fixtures/ir/source/*.ir`) | `scripts/bless.sh` (`conformance` or `all` adds conformance, ~100 s); `--verify` re-runs the changed files' tests |
| Conformance diagnostics, facts, effects, runs | `scripts/bless.sh conformance` |
| Interpreter test runs (`compiler/tests/interp/runs.txt`) | delete the changed program's line, then `STRUCK_BLESS=1 struck test --native --root compiler <its test file>` adds its pin |

Add `STRUCK_CONFORMANCE_ONLY=<id prefix>,…` to check or bless only some fixtures. `STRUCK_NO_CACHE=1` rebuilds every cached native test program.

## Heavy runs

- A run on every core (full suite, all conformance, run pins, docs examples) goes through `scripts/heavy.sh`, which takes turns with other heavy runs. Put `timeout` after it so the wait doesn't count. `bless.sh` and `fuzz.sh` take the lock themselves; `quick.sh` and filtered runs skip it. `--status` says who holds it.
- A test that loops over fixtures or cases (a sweep) runs them with `driver:test_helpers.eachInParallel`, never a plain loop, and sits in a `*.sweep.tests.sr` file so `quick.sh` skips it.

## Layout

- `compiler/` is the one compiler, a Struck project (`struck.json` named `struck`). `compiler/src/<stage>.sr` + `compiler/src/<stage>/`: lexer → parser → project → resolver → typecheck → ownership → effects → ffi/layout; `driver` runs them all. `sai/` + `jsonrpc/` serve the semantic model. Then `lower/` → `llvm/` → `native/` (IR, LLVM text, `clang`); the C runtime is `compiler/assets/runtime/struck_rt.c`. `interp/` runs tests over the IR, with Struck versions of the runtime's functions. `command_line/` is the CLI, `lsp/` the language server. `compiler/types/` holds each module's types; `compiler/tests/` its tests.
- `target`, `effect`, `ir/layout` and `runtime` depend on no stage. `compiler/tests/layering.tests.sr` fails on a dependency cycle between top-level modules: put shared items in a module below both.
- `compiler/src/project/known.sr`: the one table of what the compiler knows about prelude operations by name. Never a name list in a stage.
- `compiler/assets/stl/{types,src}/core/<layer>.{srd,sr}`: the stl, one file per layer (`core`, `alloc`, `collections`, `io`, `concurrent`), joined into the one module `core`. Every stl name is ambient: no `import`.
- `docs/design/`: the language reference and the source of truth; code follows it. `docs/learn/` is the book; `docs/SUMMARY.md` must list every page.
- `docs/plan/NN-name.md`: the plan for some issues, deleted when they're done; not in git and not on the docs site.
- Fixtures: `tests/fixtures/conformance/<concern>/{valid,invalid}/` + `manifest.json`; `tests/fixtures/ir/` (IR goldens, `source/` for lowering); `tests/fixtures/format/<name>/`; `tests/fixtures/benchmarks/<workload>/`.
- `packages/<name>/`: library packages; one names another by `url` and `version`, never by path. `editors/vscode/`: the extension. `branding/`: the icon's only copy in git.

## Rules

- **Issues:** each states its prerequisites, estimate and why it matters. Start one only when its prerequisites are done. Write its plan first as `docs/plan/NN-name.md`; per step: Do → Tests first → Docs → Acceptance. When done, move the decisions into `docs/design/` and delete the plan; the commit says `Closes #N`. An issue never mentions a plan; a plan or outline cites an issue as a link (`[#60](https://github.com/yigitlevent/struck-lang/issues/60)`). Don't start one labeled `maybe`: it is an idea, neither planned nor turned down. The closed ones labeled `undecided` are what Struck leaves out, each with its reason: look there before proposing a feature.
- **Open items:** nothing deferred lives only in a plan: open a GitHub issue, with prerequisites and estimate.
- **Bugs found along the way:** fix one then if it's about an hour (one cause, one place, failing test first) and say so. Otherwise open a GitHub issue (`gh issue create`) with the smallest program, the code it gives and the section it breaks, labeled `bug`, its `area: …` labels, and any of `diagnostics`, `formatter`, `vscode`, `self-hosting`, `breaking`, `needs repro` that apply.
- **Test-first:** every new rule starts as a failing test. No conformance golden may break unless the change intends it.
- **New syntax:** the plan says first whether the parser can desugar it into existing tree forms. If yes: desugar in the parser, keep the written span, and pin a diagnostic inside the form. If no: one plan step per stage (typecheck, ownership, lowering, LLVM, SAI).
- **New inference rule:** the plan names the type-checker phase and, if deferred, its list (04 §11.01 "Type checker phases"). In `infer_expression`, `infer_call` and `check_statement`, a new form gets its own method, never an inline arm.
- **Diagnostics:** `this.error(code, message, range)`. One code = one rule, registered in `compiler/src/diagnostic/catalog.sr`. Prefixes: L lexer, P parse, R resolution, T type, O ownership, U unsafe, A ABI, B layout, F FFI, M manifest, V failed test, W warning.
- **Names as values:** an effect is an `effect::Effect`, never a string. Build and split member keys with `SymbolKey::member` / `split_member`, never `format!` or `split`.
- **Comments:** cite a design section (`04 §11.02`) or nothing, never a plan or phase (`compiler/tests/comments.tests.sr`).
- **Keywords:** only in `compiler/src/lexer/helpers.sr`. **SAI:** every feature exposes its model; an entry point that checks outside source runs on `driver:onLargeStack`.
- **Releases:** Conventional Commits; the type sets the bump (`fix:` patch, `feat:` minor, `feat!:` major) for the component whose folder the commit changes (`struck`: the root, `compiler/` and the rest; `editors/vscode/`, `packages/color/`, `packages/cli/`). The `struck` version is also the version of `compiler/` (its `struck.json` and `compilerVersion()`, between `x-release-please` markers). Every archive is built from `compiler/`: Linux x86-64 and ARM64 are the LLVM text `scripts/fixed-point.sh`'s stage 2 (stage 1 from the pinned release) writes for them, linked statically; Windows is the fixed point on that machine, started from the LLVM text stage 2 writes (04 §11.01.01), and is off for now in CI and releases ([#176](https://github.com/yigitlevent/struck-lang/issues/176)). No macOS archive is built ([#175](https://github.com/yigitlevent/struck-lang/issues/175)). A compiler release pins itself as the first compiler: the release workflow commits `scripts/bootstrap.json` to `dev`; a bootstrap pre-release is cut and pinned by running the `Bootstrap pre-release` workflow by hand (04 §11.01.01). Never bump a version or edit a `CHANGELOG.md` by hand.

## Design pages

`compiler/tests/docs.tests.sr` checks names, form and length; its failures say what to fix. What it can't tell you:

- A page states the design: no time words (`today`, `yet`, `planned`), no links to a plan. One home per concept; link to it from the others.
- Code blocks `struck`, `struck-types`, `struck-tests` are checked (`STRUCK_DOCS_ONLY=<path text>,…` for some pages). A line comment starting with a code (`// T0040: …`) is a pin: the block must give exactly its pins. Blocks share the page's pin-free type and impl blocks; after the language, `id=<name>`, `uses=<name>`, `alone` and `file=<path>` change that.
- An illustration no check can run is a `struck-sketch` block.
- Code cites sections as `02 §06.01`, optionally with a quoted heading; renaming a cited heading fails the test.

## Code style

- Tests of module `m` go in `compiler/tests/m.tests.sr`, or a `compiler/tests/m/` folder by concern past 1,500 lines; helpers in `compiler/src/m/test_helpers.sr`. Names `acceptsX` / `rejectsX`; asserts `assert(cond)`.
- Full-pipeline tests write their project with `driver:test_helpers` (`freshRoot`, `writeFile`). Source in, diagnostics out: `checkSource` / `checkCodes`.

## Docs to update with code

| Change | Also update |
| --- | --- |
| Parser rule | `docs/design/06-syntax/` |
| Type rule | `docs/design/01-foundation/` |
| Ownership rule or stl abstraction | `docs/design/02-memory/` |
| FFI/layout rule | `docs/design/04-compiler/` |
| New, renamed or removed design page | The folder's `index.md` and `docs/SUMMARY.md` |
| Keyword, literal or operator syntax | `editors/vscode/syntaxes/struck.tmLanguage.json` |
