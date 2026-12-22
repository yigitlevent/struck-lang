# Roadmap

[Design documents](../design/00-intro.md)

The work still to do, in order. The design documents in [`docs/design/`](../design/) say what the language is; the area pages the table below links say what is left to build and in which order. Finished work is not listed: what it built is in the design documents and the code.

## Contents

[Columns and rules](#columns-and-rules) explains the columns and how rows are ordered; [Validation and future work](#validation-and-future-work) links the work that has no row. Each area below is a page with one or more tables; [Maybe](09-maybe.md) lists ideas that are neither rows nor turned down; [Not planned](10-not-planned.md) lists what Struck leaves out on purpose. Bugs are [GitHub issues](https://github.com/yigitlevent/struck-lang/issues?q=is%3Aissue+label%3Abug) labeled `bug`. Other work can be a GitHub issue too, and then it has no row: a row that needs one links the issue in *Preq.*

| Area | What it holds | Rows |
| --- | --- | --- |
| [Language](01-language.md) | The bytes of a record, types keyed by a union, a test of what a dependency's method lends, and cleanup when a program fails. | 4 |
| [Standard library](02-standard-library.md) | Matrices, quaternions and shapes, Unicode, regular expressions, cryptography, and non-blocking sockets. | 6 |
| [Official packages](03-official-packages.md) | Data formats, network and web, databases, and graphics and interface packages. | 14 |
| [Concurrency](04-concurrency.md) | Threads that wait in the interpreter, and waiting on several sources. | 2 |
| [Performance](05-performance.md) | Vector types, deterministic reductions, and vectorization with its reports. | 3 |
| [Targets](06-targets.md) | More native targets, WebAssembly, JavaScript interop, the platform layer and shaders. | 10 |
| [Tooling](07-tooling.md) | The semantic model and agents, testing, commands and distribution, interop, and compiler internals. | 33 |
| [Self-hosting](12-self-hosting.md) | How long the compiler takes to build itself. | 1 |
| **Total** | | **73** |

## Columns and rules

**Columns.** *Preq.* lists the rows that must be done first, each linked to its row; *Estimate* is working time for one person, tests and docs included; *Complexity* is the size of the work and how much existing code it changes (Low, Medium, High, Very high); *Impact* is how much it changes what a Struck programmer can write or do (None, Low, Medium, High).

**Rules.**

1. A row's number is its ID: it never changes, and a new row takes the next unused number, wherever it is placed. Design documents cite rows by number. A row sits in one table of its area. Prerequisites cross tables: the order of rows is set over all of them, first the rows that need nothing, then the rows that need only those, and so on, and each table keeps that order, so no row needs a row placed after it in its own table. Any row whose prerequisites are done may start; when several in one area can, take the first.
2. When a row is done, what it decided moves into the design documents, and the row is deleted. A row that links a section of the [drafts](11-drafts.md) also deletes that section and its line in that page's index. An idea with no row is a line of [Maybe](09-maybe.md); when it gets a row, its design is written as a section of the drafts and the row links it. An idea that is turned down becomes a line of [Not planned](10-not-planned.md).
   A row that adds surface syntax (rows 44 and 363) starts with one decision: can the parser turn the form into syntax-tree forms that exist already? If yes, the row desugars there, keeps the written span, and pins a diagnostic inside the form with a fixture. If no, the work has one step per stage the form reaches (typecheck, ownership, interpreter, lowering, LLVM, SAI). Each stage costs days, so the answer sets the estimate.
3. Work found along the way that a row won't do becomes a new row, in the table it fits, placed by the same sort.

## Validation and future work

- [Performance validation](../design/07-validation/index.md): benchmarks, prototypes and calibrations that must produce evidence before a gate or threshold is set.
- [Drafts with a roadmap row](11-drafts.md): the designs the rows link.

A feature enters the stable language only if it meets the [design acceptance criteria](../design/01-foundation/02.01-design-goals.md).
