# Not planned

[Roadmap](00-index.md)

What Struck leaves out, in one table so nothing is proposed again without a new argument. None gets a row. *Status* says why an item is here:

- **Not needed**: a feature of another language whose job something in Struck does. Found by asking what a Rust project and a TypeScript project would need if they were written in Struck.
- **Rejected**: considered and turned down.
- **Deferred**: may come later; the reason states what a later design must keep.
- **Dropped**: a draft that was removed.

| Item | Status | Why |
| --- | --- | --- |
| A catch-all arm in `match` | Not needed | Or-patterns (06 §15.05.02) let variants share an arm while each is still named. Text and codes become a union with literal variants where they enter the program: `tryFromText` and `tryFromRepr` (06 §15.05.01). |
| Default parameter values | Not needed | The surveyed code uses them only to pass a database handle or a fake of it. A parameter does that. |
| A function composition operator, `>>` | Not needed | A lambda whose body is one expression composes in one line, `(x) => g(f(x))`, and a pipeline composes at a call ([06 §15.08.01](../design/06-syntax/15.08-function-calls-pipelines-and-lambdas/15.08.01-calls-and-lambdas.md)). No lambda in the examples, the prelude or the benchmarks only composes two named functions. |
| `break` and `continue` | Not needed | The index loops that needed them were written because a method call borrowed the whole record; a call lends only the fields the method uses ([02 §06.01.08](../design/02-memory/06.01-ownership-and-borrowing/06.01.08-what-a-method-call-lends.md)). `find`, `any` and `takeWhile` cover the rest ([03 §09.04.03](../design/03-functional/09.04-pipelines-and-transformations/09.04.03-the-operations.md)). |
| A package that loads `.env` files | Not needed | Reading the environment ([02 §07.06.10](../design/02-memory/07.06-standard-collection-api/07.06.10-process-and-environment.md)) and decoding into a record with invariants ([#140](https://github.com/yigitlevent/struck-lang/issues/140)) does it. |
| Implicit `context` that passes an allocator and logger to every call (Odin) | Rejected | Struck rejects implicit scoped allocators: which allocator a container uses can't be checked statically ([02 §06.03](../design/02-memory/06.03-allocation.md)). |
| Zero-initialization of every value by default (Odin) | Rejected | A zeroed owned value (a `Box`, a `Vec`) is not a valid value, so default zeros conflict with ownership and destructors. |
| `using`, which brings a record's fields into scope (Odin) | Rejected | Hides where a name comes from, so code can't be read locally ([06 §15.01](../design/06-syntax/15.01-design-principles.md)). |
| Duck-typed `comptime` generics (Zig) | Rejected | A type error shows up only when the generic is used, not where it is declared; Struck checks generic bodies against trait bounds, and SAI reports those bounds. Globals computed during compilation ([01 §04.01](../design/01-foundation/04.01-syntax.md)) take the value half of `comptime` only. |
| `ReleaseFast`, a build mode without safety checks (Zig) | Rejected | A program must mean the same thing in every build mode ([04 §11.04.09](../design/04-compiler/11.04-optimization-priorities/11.04.09-build-modes.md)). |
| `async` and `await` | Deferred | Struck has no async syntax ([03 §10.04](../design/03-functional/10.04-tasks-and-cancellation.md)). A blocking call is a plain call, and row 209 covers waiting on several sources. Syntax waits until task and IO workloads justify it, and must keep "no mandatory runtime". |
| Trait specialization | Deferred | Deferred by [01 §05.04](../design/01-foundation/05.04-traits-and-dispatch/index.md). Must keep implementations unique and coherent under the orphan rule. |
| Refinement types | Deferred | Possible ([01 §05.02](../design/01-foundation/05.02-type-features.md)); would build on nominal types ([01 §05.07](../design/01-foundation/05.07-nominal-types.md)) and their invariants ([#140](https://github.com/yigitlevent/struck-lang/issues/140)). Must not change type checking of programs without refinements. |
| Advanced tooling facilities | Deferred | Listed in [05 §13.11](../design/05-tooling/13.11-advanced-and-distinctive-facilities.md). Change plans rest on the impact analysis of SAI `change.analyze` ([04 §11.03.21](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.21-schema-change-analyze.md)); optimization suggestions are row 122. Must not add AI-specific syntax. |
| A `Try` trait that both `Result` and `Option` implement, so `tryFold` and `tryForEach` take a lambda that returns either | Dropped | A rare need: an `Option` stop is written with `okOr` first, and let-else ([06 §15.10](../design/06-syntax/15.10-control-flow.md#let-else)) covers the common case. |
| Explicit lifetimes: named lifetime parameters on functions and types, so a user type can hold a view | Dropped | What a returned view views is inferred from the body (06 §15.03), and the design keeps that. Lifetime parameters can be added later without breaking code ([02 §06.01.01](../design/02-memory/06.01-ownership-and-borrowing/06.01.01-borrow-lifetimes.md)). |
| Layout-independent row access: one trait over `Vec<P>` and `Table<P>`, or a tool that rewrites accesses when a `Vec` becomes a `Table` | Dropped | Never decided. Layout is a design decision made up front, and no project was found that had to change it late. T0067 stays an error. |
| Measuring each language change by rewriting `examples/calculator/` and counting its lines and tokens | Dropped | A process note, not work. Row 70 measures the same for tests. |
| A guide tip: a token union with a nested payload-free union (`TokenKind = \| Number \| Name \| Symbol { symbol: Symbol }`) keeps each exhaustive `match` to three arms instead of twelve | Dropped | A writing tip, not work. |
| The codebase review's verdict of 2026-12-08, a table of how far each design goal was met | Dropped | A snapshot of one day. Its open findings are rows 20, 72, 231 and 341. |
