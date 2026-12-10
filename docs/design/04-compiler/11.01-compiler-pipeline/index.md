# §11.01 Compiler pipeline

[04 Compiler](../index.md) · [Design documents](../../00-intro.md)

The compiler turns a project into a checked semantic model and a native build through twelve logical stages. The stages are queries, not batch passes. This section lists the stages, the order of the type checker's phases, what a check costs, how the compiler's modules depend on each other, how errors are contained, and the reference interpreter that runs tests.

## Pages

1. [Stages](./11.01.01-stages.md): the twelve stages in order, the one semantic representation every tool reads, and the query-based architecture behind them.
2. [Type checker phases](./11.01.02-type-checker-phases.md): the phases of `TypeChecker::check`, what each needs and produces, and the deferred lists.
3. [Check time](./11.01.03-check-time.md): the measured time of a check, per pass, and its limits on pure tests.
4. [Module layering](./11.01.04-module-layering.md): which top-level modules may depend on which, the two passes after type checking, and names held as values.
5. [Error recovery](./11.01.05-error-recovery.md): files with syntax errors, and what an error switches off in the later passes.
6. [Reference interpreter](./11.01.06-reference-interpreter.md): the tree-walking interpreter that runs tests, and its limits.
