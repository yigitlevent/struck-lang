# 03 Functional model and concurrency

[Design documents](../00-intro.md)

This folder covers Struck's functional programming model and its concurrency. Functions and closures are values with static types, effects say what a function may do, and pipelines run eagerly with guaranteed fusion. Concurrency builds on ownership: `Send` and `Sync`, scoped threads, `parallel for`, SIMD and tasks.

## §09 Functional programming model

- [§09.01 First-class functions](./09.01-first-class-functions.md): functions and methods as values, `Fn` bounds, `dyn Fn` and the `$` placeholder.
- [§09.02 Closures](./09.02-closures.md): closure types, how a closure captures, call-once closures and returning closures.
- [§09.03 Pure functions and effects](./09.03-pure-functions-and-effects/index.md): the six effects, `@effects`, and how effects pass through calls, generics, closures and `dyn`.
- [§09.04 Pipelines and transformations](./09.04-pipelines-and-transformations/index.md): the `|>` operator, guaranteed fusion, the collection operations and `Sequence<T>`.
- [§09.05 Error handling and panic model](./09.05-error-handling-and-panic-model.md): `Option`, `Result` and `try`, unused results, abort on panic, and `never`.

## §10 Concurrency, parallelism and SIMD

- [§10.01 Concurrency safety](./10.01-concurrency-safety/index.md): `Send` and `Sync`, threads, scoped threads, and what a `parallel for` body must have.
- [§10.02 Data parallelism](./10.02-data-parallelism.md): `parallel for`, its sources, the iteration rule, how it runs, and deterministic reductions.
- [§10.03 SIMD](./10.03-simd.md): automatic vectorization, vector types, alignment and intrinsics.
- [§10.04 Tasks and cancellation](./10.04-tasks-and-cancellation.md): an optional executor, cooperative cancellation through tokens, and task failures as `Result`.
