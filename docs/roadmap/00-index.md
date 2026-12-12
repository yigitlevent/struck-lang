# Roadmap

[Design documents](../design/00-intro.md)

The work still to do, in order. The design documents in [`docs/design/`](../design/) say what the language is; the area pages the table below links say what is left to build and in which order. Finished work is not listed: what it built is in the design documents and the code.

## Contents

[Columns and rules](#columns-and-rules) explains the columns and how rows are ordered; [Validation and future work](#validation-and-future-work) links the work that has no row. Each area ([Language](01-language.md), [Standard library](02-standard-library.md), [Official packages](03-official-packages.md), [Concurrency](04-concurrency.md), [Performance](05-performance.md), [Targets](06-targets.md), [Tooling](07-tooling.md), [Bugs](08-bugs.md)) is a page with one or more tables; [Maybe](09-maybe.md) lists ideas that are neither rows nor turned down; [Not planned](10-not-planned.md) lists what Struck leaves out on purpose.

| Area | Table | What it holds | Rows |
| --- | --- | --- | --- |
| Language | [Syntax](01-language.md#syntax) | New surface forms and literals. | 3 |
| Language | [Types and inference](01-language.md#types-and-inference) | Type rules, what inference decides, traits and new kinds of type. | 6 |
| Language | [Ownership and borrowing](01-language.md#ownership-and-borrowing) | What a borrow covers, what a closure captures, and the view types. | 3 |
| Language | [Tables and layout](01-language.md#tables-and-layout) | Table types, the bytes of a record, and types keyed by a union. | 5 |
| Language | [Compile time and reflection](01-language.md#compile-time-and-reflection) | What the compiler computes or embeds before the program runs, and code that reads a type's fields. | 3 |
| Language | [Errors and panics](01-language.md#errors-and-panics) | What a program reports and cleans up when it fails, and how far a failure reaches. | 3 |
| Language | [Compiler gaps](01-language.md#compiler-gaps) | Places where the compiler does less than the design says, or the two disagree. | 3 |
| Standard library | [Numbers and math](02-standard-library.md#numbers-and-math) | Arithmetic traits and types, `Math`, conversions and statistics. | 7 |
| Standard library | [Vectors and geometry](02-standard-library.md#vectors-and-geometry) | Small vectors, matrices, quaternions and shapes. | 3 |
| Standard library | [Text and data formats](02-standard-library.md#text-and-data-formats) | Text operations, formatting, Unicode, regular expressions, CSV and JSON. | 6 |
| Standard library | [Collections](02-standard-library.md#collections) | Maps, sets, queues and more sequence operations. | 3 |
| Standard library | [Hashing, random numbers and cryptography](02-standard-library.md#hashing-random-numbers-and-cryptography) | Checksums, generators, identifiers and the cryptographic primitives. | 4 |
| Standard library | [Files, console and processes](02-standard-library.md#files-console-and-processes) | Readers and writers, files, paths, the console, the process and its children. | 8 |
| Standard library | [Time](02-standard-library.md#time) | Instants, durations, dates and time zones. | 2 |
| Standard library | [Network](02-standard-library.md#network) | Addresses, sockets and the poller. | 4 |
| Official packages | [Data format packages](03-official-packages.md#data-format-packages) | Configuration and document formats, binary formats, serialization, compression and archives. | 8 |
| Official packages | [Network and web packages](03-official-packages.md#network-and-web-packages) | URLs, TLS, QUIC, HTTP, WebSocket, email and port mapping. | 8 |
| Official packages | [Database packages](03-official-packages.md#database-packages) | SQLite and PostgreSQL. | 2 |
| Official packages | [Command-line packages](03-official-packages.md#command-line-packages) | Argument parsing, logging and the terminal. | 3 |
| Official packages | [Graphics and interface packages](03-official-packages.md#graphics-and-interface-packages) | Color, images, the GPU, text, 2D drawing, web views and browser components. | 7 |
| Official packages | [Game and simulation packages](03-official-packages.md#game-and-simulation-packages) | Grids, noise, spatial structures and Steam. | 4 |
| Concurrency | [Concurrency](04-concurrency.md) | Message passing, tasks, signals, atomics and thread tools. | 6 |
| Performance | [Performance](05-performance.md) | Optimizations the compiler guarantees or reports, and the benchmark thresholds that check them. | 9 |
| Targets | [Targets](06-targets.md) | More native targets, WebAssembly, JavaScript interop and the platform layer. | 8 |
| Tooling | [Semantic model and agents](07-tooling.md#semantic-model-and-agents) | SAI operations, what the model holds, and the adapters agents use. | 3 |
| Tooling | [Testing](07-tooling.md#testing) | What `struck test` runs, generates, reports and measures. | 7 |
| Tooling | [Commands and distribution](07-tooling.md#commands-and-distribution) | The package manager, the remaining commands, the debugger, installers, self-hosting and the icon's files. | 7 |
| Tooling | [Interop](07-tooling.md#interop) | Declarations written from or for C, Rust and TypeScript. | 3 |
| Tooling | [Compiler internals](07-tooling.md#compiler-internals) | Check time, the interpreter and what lowering covers: no change to the language. | 4 |
| Tooling | [Editor and formatting](07-tooling.md#editor-and-formatting) | Editor features served over the semantic model, other editors, and formatter rules. | 2 |
| Bugs | [Bugs](08-bugs.md) | Defects with no feature to fix them in. | 3 |
| **Total** | | | **145** |

## Columns and rules

**Columns.** *Preq.* lists the rows that must be done first, each linked to its row; *Estimate* is working time for one person, tests and docs included; *Complexity* is the size of the work and how much existing code it changes (Low, Medium, High, Very high); *Impact* is how much it changes what a Struck programmer can write or do (None, Low, Medium, High).

**Rules.**

1. A row's number is its ID: it never changes, and a new row takes the next unused number, wherever it is placed. Design documents cite rows by number. A row sits in one table of its area. Prerequisites cross tables: the order of rows is set over all of them, first the rows that need nothing, then the rows that need only those, and so on, and each table keeps that order, so no row needs a row placed after it in its own table. Any row whose prerequisites are done may start; when several in one area can, take the first.
2. When a row is done, what it decided moves into the design documents, and the row is deleted. A row that links a section of the [drafts](11-drafts.md) also deletes that section and its line in that page's index. An idea with no row is a line of [Maybe](09-maybe.md); when it gets a row, its design is written as a section of the drafts and the row links it. An idea that is turned down becomes a line of [Not planned](10-not-planned.md).
   A row that adds surface syntax (rows 44, 59, 93, 94, 211, 228 and 238) starts with one decision: can the parser turn the form into syntax-tree forms that exist already? If yes, the row desugars there, keeps the written span, and pins a diagnostic inside the form with a fixture. If no, the work has one step per stage the form reaches (typecheck, ownership, interpreter, lowering, LLVM, SAI). Each stage costs days, so the answer sets the estimate.
3. Work found along the way that a row won't do becomes a new row, in the table it fits, placed by the same sort.

## Validation and future work

- [Performance validation](../design/07-validation/index.md): benchmarks, prototypes and calibrations that must produce evidence before a gate or threshold is set.
- [Drafts with a roadmap row](11-drafts.md): the designs the rows link.

A feature enters the stable language only if it meets the [design acceptance criteria](../design/01-foundation/02.01-design-goals.md).
