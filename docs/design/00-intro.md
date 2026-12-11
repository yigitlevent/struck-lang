# Struck design documents

Struck is a compiled systems programming language in which ownership, functional transformations and data-oriented storage form one programming model. These pages are its reference: the code follows them.

## The language in brief

```struck-types
table Player {
  id: u32;
  health: f32;
}
```

```struck
let isAlive(h: f32): bool { return h > 0.0; }

// Borrows the table, reads one column, and runs as one fused loop with no allocation.
let totalHealth(players: Table<Player>): f32 {
  return players.health
    |> Slice.filter(isAlive)
    |> Vec.map((h: f32) => { return h; })
    |> Vec.sum();
}
```

| Idea | What it means | Where |
| --- | --- | --- |
| Ownership | Every value has one owner. A parameter states whether it reads, writes or takes its argument, the checker proves every use at compile time, and there is no garbage collector. | [§06.01](./02-memory/06.01-ownership-and-borrowing/index.md) |
| Tables | A `table` stores each field as its own column (structure of arrays). It is the main collection. | [§07.01](./02-memory/07.01-soa-first-collections.md) |
| Pipelines | `\|>` chains `map`, `filter` and the other steps. A chain that meets the fusion rule runs as one loop and allocates nothing. | [§09.04](./03-functional/09.04-pipelines-and-transformations/index.md) |
| Effects | A signature states what a function may do: allocate, panic, do IO, change state, block, or use unsafe code. | [§09.03](./03-functional/09.03-pure-functions-and-effects/index.md) |
| Schemas and code | `types/*.srd` files hold types and signatures. `src/*.sr` files hold the bodies. | [§15.12](./06-syntax/15.12-modules-visibility-and-imports.md) |
| Compiler as the source of truth | The compiler answers questions about a program through a versioned interface (SAI), for tools and coding agents. | [§11.03](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md) |

## The seven documents

| Document | Sections | What it holds |
| --- | --- | --- |
| [01 Design foundation](./01-foundation/index.md) | §01 to §05 | The goals, one line for every design decision, and the type system: algebraic data types, traits, generics. |
| [02 Memory, data and the standard library](./02-memory/index.md) | §06 to §08 | Ownership and borrowing, allocation, shared ownership, destruction, tables and the other collections, the collection API, the standard library's layers. |
| [03 Functional model and concurrency](./03-functional/index.md) | §09 to §10 | Function values, closures, effects, pipelines and fusion, errors and panics, `Send` and `Sync`, threads, parallel loops. |
| [04 Compiler, targets and FFI](./04-compiler/index.md) | §11 to §12 | The compiler's stages, the native backend and its typed IR, SAI and its schemas, optimizations, targets, and the C boundary. |
| [05 AI-native design and developer tooling](./05-tooling/index.md) | §13 to §14 | Diagnostics for machines, inspection, tests, and the `struck` command line with the language server. |
| [06 Syntax](./06-syntax/index.md) | §15 | Every form of the language by example, the formatter's rules, and the formal grammar. |
| [07 Performance validation](./07-validation/index.md) | §16 | The measurements that decide open performance questions, with their baselines and thresholds. |

## How to read a page

- A section has a number, such as §06.01. A section with several pages is a folder, and its pages have a third number, such as §06.01.04.
- Code cites a section as `02 §06.01`: the document's number, then the section's.
- Most pages have the same form: one sentence, an example, the rules, the diagnostics the rules give, and links to related pages.
- A concept is explained on one page. Other pages link to it.

## Table of contents

### [01 Design foundation](./01-foundation/index.md)

- [§01.01 Executive summary](./01-foundation/01.01-executive-summary.md)
- [§02.01 Design goals](./01-foundation/02.01-design-goals.md)
- [§03.01 Design decisions](./01-foundation/03.01-design-decisions.md)
- [§04.01 Syntax](./01-foundation/04.01-syntax.md)
- [§05.01 Core properties](./01-foundation/05.01-core-properties.md)
- [§05.02 Type features](./01-foundation/05.02-type-features.md)
- [§05.03 Algebraic data types](./01-foundation/05.03-algebraic-data-types.md)
- [§05.04 Traits and dispatch](./01-foundation/05.04-traits-and-dispatch/index.md)
  - [§05.04.01 Traits and impls](./01-foundation/05.04-traits-and-dispatch/05.04.01-traits-and-impls.md)
  - [§05.04.02 Operators](./01-foundation/05.04-traits-and-dispatch/05.04.02-operators.md)
  - [§05.04.03 Coherence and the orphan rule](./01-foundation/05.04-traits-and-dispatch/05.04.03-coherence-and-the-orphan-rule.md)
  - [§05.04.04 Static dispatch](./01-foundation/05.04-traits-and-dispatch/05.04.04-static-dispatch.md)
  - [§05.04.05 `dyn`](./01-foundation/05.04-traits-and-dispatch/05.04.05-dyn.md)
  - [§05.04.06 `when` sections](./01-foundation/05.04-traits-and-dispatch/05.04.06-when-sections.md)
  - [§05.04.07 Derived impls](./01-foundation/05.04-traits-and-dispatch/05.04.07-derived-impls.md)
- [§05.05 Generic type identity](./01-foundation/05.05-generic-type-identity.md)
- [§05.06 Type substitution](./01-foundation/05.06-type-substitution/index.md)
  - [§05.06.01 Instantiation](./01-foundation/05.06-type-substitution/05.06.01-instantiation.md)
  - [§05.06.02 Generic bodies](./01-foundation/05.06-type-substitution/05.06.02-generic-bodies.md)
  - [§05.06.03 Bounds](./01-foundation/05.06-type-substitution/05.06.03-bounds.md)
  - [§05.06.04 Projection types](./01-foundation/05.06-type-substitution/05.06.04-projection-types.md)
  - [§05.06.05 Local inference](./01-foundation/05.06-type-substitution/05.06.05-local-inference.md)
- [§05.07 Nominal types](./01-foundation/05.07-nominal-types.md)

### [02 Memory, data and the standard library](./02-memory/index.md)

- [§06.01 Ownership and borrowing](./02-memory/06.01-ownership-and-borrowing/index.md)
  - [§06.01.01 Borrow lifetimes](./02-memory/06.01-ownership-and-borrowing/06.01.01-borrow-lifetimes.md)
  - [§06.01.02 Ownership](./02-memory/06.01-ownership-and-borrowing/06.01.02-ownership.md)
  - [§06.01.03 Moves](./02-memory/06.01-ownership-and-borrowing/06.01.03-moves.md)
  - [§06.01.04 Places](./02-memory/06.01-ownership-and-borrowing/06.01.04-places.md)
  - [§06.01.05 Worked examples](./02-memory/06.01-ownership-and-borrowing/06.01.05-worked-examples.md)
  - [§06.01.06 Parameter modes](./02-memory/06.01-ownership-and-borrowing/06.01.06-parameter-modes.md)
  - [§06.01.07 Views](./02-memory/06.01-ownership-and-borrowing/06.01.07-views.md)
- [§06.02 Mutability](./02-memory/06.02-mutability.md)
- [§06.03 Allocation](./02-memory/06.03-allocation.md)
- [§06.04 Shared ownership](./02-memory/06.04-shared-ownership/index.md)
  - [§06.04.01 Reference counting](./02-memory/06.04-shared-ownership/06.04.01-reference-counting.md)
  - [§06.04.02 Cells](./02-memory/06.04-shared-ownership/06.04.02-cells.md)
  - [§06.04.03 Atomics and locks](./02-memory/06.04-shared-ownership/06.04.03-atomics-and-locks.md)
- [§06.05 Destruction](./02-memory/06.05-destruction.md)
- [§06.06 Raw pointers](./02-memory/06.06-raw-pointers.md)
- [§07.01 SoA-first collections](./02-memory/07.01-soa-first-collections.md)
- [§07.02 Column and row access](./02-memory/07.02-column-and-row-access/index.md)
  - [§07.02.01 Columns](./02-memory/07.02-column-and-row-access/07.02.01-columns.md)
  - [§07.02.02 Flattened fields](./02-memory/07.02-column-and-row-access/07.02.02-flattened-fields.md)
  - [§07.02.03 Row views](./02-memory/07.02-column-and-row-access/07.02.03-row-views.md)
  - [§07.02.04 Handles](./02-memory/07.02-column-and-row-access/07.02.04-handles.md)
  - [§07.02.05 Tables of a union](./02-memory/07.02-column-and-row-access/07.02.05-tables-of-a-union.md)
  - [§07.02.06 Sorted tables](./02-memory/07.02-column-and-row-access/07.02.06-sorted-tables.md)
- [§07.03 Collection and view types](./02-memory/07.03-collection-and-view-types/index.md)
  - [§07.03.01 The standard types](./02-memory/07.03-collection-and-view-types/07.03.01-the-standard-types.md)
  - [§07.03.02 Indexing](./02-memory/07.03-collection-and-view-types/07.03.02-indexing.md)
  - [§07.03.03 Operations and callbacks](./02-memory/07.03-collection-and-view-types/07.03.03-operations-and-callbacks.md)
  - [§07.03.04 References in containers](./02-memory/07.03-collection-and-view-types/07.03.04-references-in-containers.md)
  - [§07.03.05 Maps and heterogeneous collections](./02-memory/07.03-collection-and-view-types/07.03.05-maps-and-heterogeneous-collections.md)
- [§07.04 Safety requirements](./02-memory/07.04-safety-requirements/index.md)
  - [§07.04.01 Safety rules](./02-memory/07.04-safety-requirements/07.04.01-safety-rules.md)
  - [§07.04.02 Length- and order-changing operations](./02-memory/07.04-safety-requirements/07.04.02-length-and-order-changing-operations.md)
  - [§07.04.03 Examples](./02-memory/07.04-safety-requirements/07.04.03-examples.md)
- [§07.05 AoS support](./02-memory/07.05-aos-support.md)
- [§07.06 Standard collection API](./02-memory/07.06-standard-collection-api/index.md)
  - [§07.06.01 Memory types](./02-memory/07.06-standard-collection-api/07.06.01-memory-types.md)
  - [§07.06.02 Allocators and `Box`](./02-memory/07.06-standard-collection-api/07.06.02-allocators-and-box.md)
  - [§07.06.03 `Vec` and `Array`](./02-memory/07.06-standard-collection-api/07.06.03-vec-and-array.md)
  - [§07.06.04 `Slice` and `Sequence`](./02-memory/07.06-standard-collection-api/07.06.04-slice-and-sequence.md)
  - [§07.06.05 `String`, `str` and `Show`](./02-memory/07.06-standard-collection-api/07.06.05-string-str-and-show.md)
  - [§07.06.06 `Table`](./02-memory/07.06-standard-collection-api/07.06.06-table.md)
  - [§07.06.07 Transformations](./02-memory/07.06-standard-collection-api/07.06.07-transformations.md)
  - [§07.06.08 Bytes and encodings](./02-memory/07.06-standard-collection-api/07.06.08-bytes-and-encodings.md)
- [§08.01 No mandatory runtime](./02-memory/08.01-no-mandatory-runtime.md)
- [§08.02 Standard library layers](./02-memory/08.02-standard-library-layers/index.md)
  - [§08.02.01 Layers](./02-memory/08.02-standard-library-layers/08.02.01-layers.md)
  - [§08.02.02 The prelude](./02-memory/08.02-standard-library-layers/08.02.02-the-prelude.md)
- [§08.03 Portability](./02-memory/08.03-portability.md)

### [03 Functional model and concurrency](./03-functional/index.md)

- [§09.01 First-class functions](./03-functional/09.01-first-class-functions.md)
- [§09.02 Closures](./03-functional/09.02-closures.md)
- [§09.03 Pure functions and effects](./03-functional/09.03-pure-functions-and-effects/index.md)
  - [§09.03.01 The effects and `@effects`](./03-functional/09.03-pure-functions-and-effects/09.03.01-the-effects-and-effects.md)
  - [§09.03.02 Where effects come from](./03-functional/09.03-pure-functions-and-effects/09.03.02-where-effects-come-from.md)
  - [§09.03.03 Generic functions and bounds](./03-functional/09.03-pure-functions-and-effects/09.03.03-generic-functions-and-bounds.md)
  - [§09.03.04 Closures and `dyn`](./03-functional/09.03-pure-functions-and-effects/09.03.04-closures-and-dyn.md)
  - [§09.03.05 Solving effects and restricted contexts](./03-functional/09.03-pure-functions-and-effects/09.03.05-solving-effects-and-restricted-contexts.md)
- [§09.04 Pipelines and transformations](./03-functional/09.04-pipelines-and-transformations/index.md)
  - [§09.04.01 The pipeline operator](./03-functional/09.04-pipelines-and-transformations/09.04.01-the-pipeline-operator.md)
  - [§09.04.02 Eager pipelines and guaranteed fusion](./03-functional/09.04-pipelines-and-transformations/09.04.02-eager-pipelines-and-guaranteed-fusion.md)
  - [§09.04.03 The operations](./03-functional/09.04-pipelines-and-transformations/09.04.03-the-operations.md)
  - [§09.04.04 `Sequence<T>`: opt-in laziness](./03-functional/09.04-pipelines-and-transformations/09.04.04-sequence-t-opt-in-laziness.md)
- [§09.05 Error handling and panic model](./03-functional/09.05-error-handling-and-panic-model.md)
- [§10.01 Concurrency safety](./03-functional/10.01-concurrency-safety/index.md)
  - [§10.01.01 `Send` and `Sync`](./03-functional/10.01-concurrency-safety/10.01.01-send-and-sync.md)
  - [§10.01.02 Capabilities of `dyn` types](./03-functional/10.01-concurrency-safety/10.01.02-capabilities-of-dyn-types.md)
  - [§10.01.03 Manual capabilities](./03-functional/10.01-concurrency-safety/10.01.03-manual-capabilities.md)
  - [§10.01.04 Threads](./03-functional/10.01-concurrency-safety/10.01.04-threads.md)
  - [§10.01.05 `parallel for` shares its body](./03-functional/10.01-concurrency-safety/10.01.05-parallel-for-shares-its-body.md)
  - [§10.01.06 Scoped threads](./03-functional/10.01-concurrency-safety/10.01.06-scoped-threads.md)
- [§10.02 Data parallelism](./03-functional/10.02-data-parallelism.md)
- [§10.03 SIMD](./03-functional/10.03-simd.md)
- [§10.04 Tasks and cancellation](./03-functional/10.04-tasks-and-cancellation.md)

### [04 Compiler, targets and FFI](./04-compiler/index.md)

- [§11.01 Compiler pipeline](./04-compiler/11.01-compiler-pipeline/index.md)
  - [§11.01.01 Stages](./04-compiler/11.01-compiler-pipeline/11.01.01-stages.md)
  - [§11.01.02 Type checker phases](./04-compiler/11.01-compiler-pipeline/11.01.02-type-checker-phases.md)
  - [§11.01.03 Check time](./04-compiler/11.01-compiler-pipeline/11.01.03-check-time.md)
  - [§11.01.04 Module layering](./04-compiler/11.01-compiler-pipeline/11.01.04-module-layering.md)
  - [§11.01.05 Error recovery](./04-compiler/11.01-compiler-pipeline/11.01.05-error-recovery.md)
  - [§11.01.06 Reference interpreter](./04-compiler/11.01-compiler-pipeline/11.01.06-reference-interpreter.md)
- [§11.02 Backend strategy](./04-compiler/11.02-backend-strategy/index.md)
  - [§11.02.01 Native backend contract](./04-compiler/11.02-backend-strategy/11.02.01-native-backend-contract.md)
  - [§11.02.02 Artifacts and symbols](./04-compiler/11.02-backend-strategy/11.02.02-artifacts-and-symbols.md)
  - [§11.02.03 Emission and output](./04-compiler/11.02-backend-strategy/11.02.03-emission-and-output.md)
  - [§11.02.04 Debug information and stack traces](./04-compiler/11.02-backend-strategy/11.02.04-debug-information-and-stack-traces.md)
  - [§11.02.05 Typed IR](./04-compiler/11.02-backend-strategy/11.02.05-typed-ir.md)
  - [§11.02.06 Scalars, evaluation order and globals](./04-compiler/11.02-backend-strategy/11.02.06-scalars-evaluation-order-and-globals.md)
  - [§11.02.07 Records, unions and methods](./04-compiler/11.02-backend-strategy/11.02.07-records-unions-and-methods.md)
  - [§11.02.08 Destruction](./04-compiler/11.02-backend-strategy/11.02.08-destruction.md)
  - [§11.02.09 Two move analyses](./04-compiler/11.02-backend-strategy/11.02.09-two-move-analyses.md)
  - [§11.02.10 Generics and trait calls](./04-compiler/11.02-backend-strategy/11.02.10-generics-and-trait-calls.md)
  - [§11.02.11 Function values and closures](./04-compiler/11.02-backend-strategy/11.02.11-function-values-and-closures.md)
  - [§11.02.12 `dyn` values and vtables](./04-compiler/11.02-backend-strategy/11.02.12-dyn-values-and-vtables.md)
  - [§11.02.13 Operators, `try`, pipelines and prelude methods](./04-compiler/11.02-backend-strategy/11.02.13-operators-try-pipelines-and-prelude-methods.md)
  - [§11.02.14 Boxes, arenas and allocation](./04-compiler/11.02-backend-strategy/11.02.14-boxes-arenas-and-allocation.md)
  - [§11.02.15 `Vec`, `String`, slices and indexing](./04-compiler/11.02-backend-strategy/11.02.15-vec-string-slices-and-indexing.md)
  - [§11.02.16 Primitives and the prelude](./04-compiler/11.02-backend-strategy/11.02.16-primitives-and-the-prelude.md)
  - [§11.02.17 Tables](./04-compiler/11.02-backend-strategy/11.02.17-tables.md)
  - [§11.02.18 Tables of unions and handles](./04-compiler/11.02-backend-strategy/11.02.18-tables-of-unions-and-handles.md)
  - [§11.02.19 Shared blocks, cells and atomics](./04-compiler/11.02-backend-strategy/11.02.19-shared-blocks-cells-and-atomics.md)
  - [§11.02.20 Threads and `parallel for`](./04-compiler/11.02-backend-strategy/11.02.20-threads-and-parallel-for.md)
  - [§11.02.21 Chains and sequences](./04-compiler/11.02-backend-strategy/11.02.21-chains-and-sequences.md)
- [§11.03 Semantic analysis and the agent interface](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md)
  - [§11.03.01 Overview](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.01-overview.md)
  - [§11.03.02 Operations](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.02-operations.md)
  - [§11.03.03 Sessions, snapshots and budgets](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.03-sessions-snapshots-and-budgets.md)
  - [§11.03.04 Errors](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.04-errors.md)
  - [§11.03.05 Shared schema types](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.05-shared-schema-types.md)
  - [§11.03.06 Safety facts schema](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.06-safety-facts-schema.md)
  - [§11.03.07 Schemas: `sai.initialize`, `symbol.resolve`, `type.inspect`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.07-schemas-sai-initialize-symbol-resolve-type-inspect.md)
  - [§11.03.08 Schema: `symbol.inspect`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.08-schema-symbol-inspect.md)
  - [§11.03.09 Schemas: `code.check`, `code.explain`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.09-schemas-code-check-code-explain.md)
  - [§11.03.10 Schemas: `code.fix`, `code.format`, `refactor.rename`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.10-schemas-code-fix-code-format-refactor-rename.md)
  - [§11.03.11 Schemas: `symbol.at`, `symbol.references`, `scope.names`, `symbol.outline`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.11-schemas-symbol-at-symbol-references-scope-names-symbol-outline.md)
  - [§11.03.12 Schema: `layout.inspect`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.12-schema-layout-inspect.md)
  - [§11.03.13 Changelog](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.13-changelog.md)
  - [§11.03.14 Schema: `signature.help`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.14-schema-signature-help.md)
  - [§11.03.15 Schemas: `symbol.search`, `symbol.implementations`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.15-schemas-symbol-search-symbol-implementations.md)
  - [§11.03.16 Schema: `tokens.classify`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.16-schema-tokens-classify.md)
  - [§11.03.17 Schema: `hints.list`](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.17-schema-hints-list.md)
- [§11.04 Optimization priorities](./04-compiler/11.04-optimization-priorities/index.md)
  - [§11.04.01 How the passes run](./04-compiler/11.04-optimization-priorities/11.04.01-how-the-passes-run.md)
  - [§11.04.02 Constant folding and propagation](./04-compiler/11.04-optimization-priorities/11.04.02-constant-folding-and-propagation.md)
  - [§11.04.03 Dead code](./04-compiler/11.04-optimization-priorities/11.04.03-dead-code.md)
  - [§11.04.04 Inlining](./04-compiler/11.04-optimization-priorities/11.04.04-inlining.md)
  - [§11.04.05 Allocation elimination](./04-compiler/11.04-optimization-priorities/11.04.05-allocation-elimination.md)
  - [§11.04.06 Ranges](./04-compiler/11.04-optimization-priorities/11.04.06-ranges.md)
  - [§11.04.07 Loops](./04-compiler/11.04-optimization-priorities/11.04.07-loops.md)
  - [§11.04.08 Performance report](./04-compiler/11.04-optimization-priorities/11.04.08-performance-report.md)
  - [§11.04.09 Build modes](./04-compiler/11.04-optimization-priorities/11.04.09-build-modes.md)
- [§12.01 Target priorities](./04-compiler/12.01-target-priorities.md)
- [§12.02 Browser WebAssembly](./04-compiler/12.02-browser-webassembly.md)
- [§12.03 WASI](./04-compiler/12.03-wasi.md)
- [§12.04 Cross-compilation interface](./04-compiler/12.04-cross-compilation-interface.md)
- [§12.05 C compatibility and FFI](./04-compiler/12.05-c-compatibility-and-ffi.md)
- [§12.06 Tables across the C ABI](./04-compiler/12.06-tables-across-the-c-abi.md)

### [05 AI-native design and developer tooling](./05-tooling/index.md)

- [§13.01 Source-level requirements](./05-tooling/13.01-source-level-requirements.md)
- [§13.02 Semantic budget](./05-tooling/13.02-semantic-budget.md)
- [§13.03 Machine-readable diagnostics](./05-tooling/13.03-machine-readable-diagnostics.md)
- [§13.04 Semantic context and inspection API](./05-tooling/13.04-semantic-context-and-inspection-api.md)
- [§13.05 Performance inspection](./05-tooling/13.05-performance-inspection.md)
- [§13.06 Struck Agent Interface (SAI)](./05-tooling/13.06-struck-agent-interface-sai.md)
- [§13.07 Semantic diff and impact analysis](./05-tooling/13.07-semantic-diff-and-impact-analysis.md)
- [§13.08 Verification contracts](./05-tooling/13.08-verification-contracts.md)
- [§13.09 Verification-oriented workflow](./05-tooling/13.09-verification-oriented-workflow.md)
- [§13.10 Documentation for LLM retrieval](./05-tooling/13.10-documentation-for-llm-retrieval.md)
- [§13.11 Advanced and distinctive facilities](./05-tooling/13.11-advanced-and-distinctive-facilities.md)
- [§13.12 AI integration level](./05-tooling/13.12-ai-integration-level.md)
- [§14.00 Debugging and developer tooling](./05-tooling/14.00-debugging-and-developer-tooling.md)
- [§14.01 Command-line interface](./05-tooling/14.01-command-line-interface/index.md)
  - [§14.01.01 `struck init`](./05-tooling/14.01-command-line-interface/14.01.01-struck-init.md)
  - [§14.01.02 `struck check` and `struck fmt`](./05-tooling/14.01-command-line-interface/14.01.02-struck-check-and-struck-fmt.md)
  - [§14.01.03 `struck test`](./05-tooling/14.01-command-line-interface/14.01.03-struck-test.md)
  - [§14.01.04 `struck explain` and `struck run`](./05-tooling/14.01-command-line-interface/14.01.04-struck-explain-and-struck-run.md)
  - [§14.01.05 `struck build`](./05-tooling/14.01-command-line-interface/14.01.05-struck-build.md)
  - [§14.01.06 The language server](./05-tooling/14.01-command-line-interface/14.01.06-the-language-server.md)
  - [§14.01.07 The guide `struck init` writes](./05-tooling/14.01-command-line-interface/14.01.07-the-guide-struck-init-writes.md)
  - [§14.01.08 The project manifest](./05-tooling/14.01-command-line-interface/14.01.08-the-project-manifest.md)
- [§14.02 Ecosystem](./05-tooling/14.02-ecosystem.md)

### [06 Syntax](./06-syntax/index.md)

- [§15.01 Design principles](./06-syntax/15.01-design-principles.md)
- [§15.02 Core syntax directions](./06-syntax/15.02-core-syntax-directions.md)
- [§15.03 Blocks, records, and declarations](./06-syntax/15.03-blocks-records-and-declarations.md)
- [§15.04 Functions as values and their performance](./06-syntax/15.04-functions-as-values-and-their-performance.md)
- [§15.05 Types, variants, and exhaustive matching](./06-syntax/15.05-types-variants-and-exhaustive-matching/index.md)
  - [§15.05.01 Unions](./06-syntax/15.05-types-variants-and-exhaustive-matching/15.05.01-unions.md)
  - [§15.05.02 Matching and patterns](./06-syntax/15.05-types-variants-and-exhaustive-matching/15.05.02-matching-and-patterns.md)
- [§15.06 Type methods and `impl`](./06-syntax/15.06-type-methods-and-impl.md)
- [§15.07 Traits](./06-syntax/15.07-traits.md)
- [§15.08 Function calls, pipelines, and lambdas](./06-syntax/15.08-function-calls-pipelines-and-lambdas/index.md)
  - [§15.08.01 Calls and lambdas](./06-syntax/15.08-function-calls-pipelines-and-lambdas/15.08.01-calls-and-lambdas.md)
  - [§15.08.02 Pipelines](./06-syntax/15.08-function-calls-pipelines-and-lambdas/15.08.02-pipelines.md)
- [§15.09 Explicit conversions](./06-syntax/15.09-explicit-conversions.md)
- [§15.10 Control flow](./06-syntax/15.10-control-flow.md)
- [§15.11 Expression precedence](./06-syntax/15.11-expression-precedence.md)
- [§15.12 Modules, visibility, and imports](./06-syntax/15.12-modules-visibility-and-imports.md)
- [§15.13 Foreign declarations](./06-syntax/15.13-foreign-declarations.md)
- [§15.14 Errors and warnings](./06-syntax/15.14-errors-and-warnings.md)
- [§15.15 Formatting](./06-syntax/15.15-formatting/index.md)
  - [§15.15.01 The formatter](./06-syntax/15.15-formatting/15.15.01-the-formatter.md)
  - [§15.15.02 Declarations](./06-syntax/15.15-formatting/15.15.02-declarations.md)
  - [§15.15.03 Statements and expressions](./06-syntax/15.15-formatting/15.15.03-statements-and-expressions.md)
- [§15.16 Formal grammar](./06-syntax/15.16-formal-grammar.md)
- [§15.17 Block nesting](./06-syntax/15.17-block-nesting.md)

### [07 Performance validation](./07-validation/index.md)

- [§16.01 Struck-versus-Rust suite](./07-validation/16.01-struck-versus-rust-suite.md)
- [§16.02 Heterogeneous collections](./07-validation/16.02-heterogeneous-collections.md)
- [§16.03 Dynamic index disjointness](./07-validation/16.03-dynamic-index-disjointness.md)
- [§16.04 Capture-copy warning threshold](./07-validation/16.04-capture-copy-warning-threshold.md)
- [§16.05 WebAssembly backend](./07-validation/16.05-webassembly-backend.md)
