# §11.04 Optimization priorities

[04 Compiler](../index.md) · [Design documents](../../00-intro.md)

This section lists what the optimizer works on, the compiler's own passes over the typed IR, and the performance report that shows what each pass did.

## Priorities

- Inlining.
- Dead-code elimination.
- Constant folding and propagation.
- Loop optimization.
- Vectorization.
- Pipeline fusion (guaranteed for the cases in [03 §09.04](../../03-functional/09.04-pipelines-and-transformations/index.md), optional elsewhere).
- Allocation elimination where provably safe.
- Data-layout-aware optimization where semantics permit.

Predictable behavior wins over speculative optimization. Externally observable layout and allocation guarantees are respected.

## Pages

1. [How the passes run](./11.04.01-how-the-passes-run.md): where the passes sit, their remarks, the optimization levels and how they are tested.
2. [Constant folding and propagation](./11.04.02-constant-folding-and-propagation.md): what is computed at compile time and what is left to the program.
3. [Dead code](./11.04.03-dead-code.md): jump threading, unreachable blocks and unused assignments.
4. [Inlining](./11.04.04-inlining.md): which direct calls are replaced by the callee's body.
5. [Allocation elimination](./11.04.05-allocation-elimination.md): when a `Box` becomes a local.
6. [Ranges](./11.04.06-ranges.md): overflow checks that the operands' ranges prove can't fail.
7. [Loops](./11.04.07-loops.md): moved statements, bounds checks tested before a loop, and delayed overflow checks.
8. [Performance report](./11.04.08-performance-report.md): the four sections of a build's performance facts.
9. [Build modes](./11.04.09-build-modes.md): `debug`, `release` and `small`, and what a mode changes.
