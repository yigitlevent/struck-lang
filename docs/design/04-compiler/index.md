# 04 Compiler, targets and FFI

[Design documents](../00-intro.md)

This folder describes how the compiler is built: its stages, the typed IR and the native backend, the semantic model that agents query, and the optimization passes. It also covers the targets Struck compiles for and the C boundary.

## §11 Compilation architecture

- [§11.01 Compiler pipeline](./11.01-compiler-pipeline/index.md): the stages from lexer to semantic model, the type checker phases, check time, module layering, error recovery and the reference interpreter.
- [§11.02 Backend strategy](./11.02-backend-strategy/index.md): the native backend contract, the typed IR, lowering and native runs, artifacts and symbols, and debug information.
- [§11.03 Semantic analysis and the agent interface](./11.03-semantic-analysis-and-the-agent-interface/index.md): the Struck Agent Interface, its protocol and operation schemas, the `layout.inspect` schema and layout rules, and the version history.
- [§11.04 Optimization priorities](./11.04-optimization-priorities/index.md): the optimization passes over the typed IR and the performance report.

## §12 Native and WebAssembly targets

- [§12.01 Target priorities](./12.01-target-priorities.md): the targets in order of priority, and the target table.
- [§12.02 Browser WebAssembly](./12.02-browser-webassembly.md): what a browser build provides.
- [§12.03 WASI](./12.03-wasi.md): what a WASI build provides.
- [§12.04 Cross-compilation interface](./12.04-cross-compilation-interface.md): `--target`, and which targets carry the C-layout guarantee.
- [§12.05 C compatibility and FFI](./12.05-c-compatibility-and-ffi.md): bridging types, `@repr(C)`, `extern` blocks, the unsafe boundary and linking.
- [§12.06 Tables across the C ABI](./12.06-tables-across-the-c-abi.md): a table's columns record, row views and handles in C.
