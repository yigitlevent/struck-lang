# 07 Performance validation

[Design documents](../00-intro.md)

The design fixes semantics; it does not guess numbers. Each item below needs measurements or a prototype before a gate, threshold or backend choice is set. Until a measurement exists, the conservative rule named in each page applies.

## §16 Performance validation

- [§16.01 Struck-versus-Rust suite](./16.01-struck-versus-rust-suite.md): the benchmark workloads, how a baseline runs, and the recorded baselines.
- [§16.02 Heterogeneous collections](./16.02-heterogeneous-collections.md): whether `Vec<Shape>` is allowed, with measurements against grouped storage and tables of unions.
- [§16.03 Dynamic index disjointness](./16.03-dynamic-index-disjointness.md): which pairs of dynamic indexes the borrow checker proves disjoint.
- [§16.04 Capture-copy warning threshold](./16.04-capture-copy-warning-threshold.md): the size at which copying a closure's captures warns.
- [§16.05 WebAssembly backend](./16.05-webassembly-backend.md): whether LLVM's WebAssembly backend suffices.
- [§16.06 Tasks and executors](./16.06-tasks-and-executors.md): whether an executor of tasks is worth keeping, and what it must be.

See also: [Memory and data](../02-memory/index.md) · [Compiler and targets](../04-compiler/index.md) · Previous: [Syntax](../06-syntax/index.md)
