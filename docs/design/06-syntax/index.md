# 06 Syntax

[Design documents](../00-intro.md)

This folder is the home of Struck's surface syntax. Each page shows a form by example, then gives its rules and the diagnostic codes it produces. It ends with the formatter's canonical layout and the formal grammar.

## §15 Syntax

- [§15.01 Design principles](./15.01-design-principles.md): readable, explicit and regular forms; ambiguity is a diagnostic.
- [§15.02 Core syntax directions](./15.02-core-syntax-directions.md): one table of the decisions every file follows.
- [§15.03 Blocks, records, and declarations](./15.03-blocks-records-and-declarations.md): braces and semicolons, `let`, naming, no shadowing, `_`, borrows, `from` and `drop`.
- [§15.04 Functions as values and their performance](./15.04-functions-as-values-and-their-performance.md): function values, `dyn Fn`, `$` partial application and the cost of each use.
- [§15.05 Types, variants, and exhaustive matching](./15.05-types-variants-and-exhaustive-matching/index.md): records, the five variant forms, numeric codes, adopted schema variants, patterns, or-patterns, guards and tuples.
- [§15.06 Type methods and `impl`](./15.06-type-methods-and-impl.md): `impl` blocks, the `this` receiver, call forms, and signatures in `.srd` with bodies in `.sr`.
- [§15.07 Traits](./15.07-traits.md): trait declarations, default bodies, bounds, impls, `Send` and `Sync`, and `dyn` traits.
- [§15.08 Function calls, pipelines, and lambdas](./15.08-function-calls-pipelines-and-lambdas/index.md): parentheses, the turbofish, evaluation order, `|>`, lambdas and types at boundaries.
- [§15.09 Explicit conversions](./15.09-explicit-conversions/index.md): `from`, `fromLossy` and `tryFrom`, float to integer, number types and literal typing, overflow and wrapping arithmetic, and strings.
- [§15.10 Control flow](./15.10-control-flow.md): `if`, `match`, `for` and `while`, and the loop forms.
- [§15.11 Expression precedence](./15.11-expression-precedence.md): the operator precedence table and the nesting limit.
- [§15.12 Modules, visibility, and imports](./15.12-modules-visibility-and-imports.md): the `types/`, `src/` and `tests/` trees, exports, imports and the prelude.
- [§15.13 Foreign declarations](./15.13-foreign-declarations.md): `extern "C"` blocks, `unsafe` and the C bridge.
- [§15.14 Errors and warnings](./15.14-errors-and-warnings.md): how diagnostics read, and `Option` and `Result` for failure.
- [§15.15 Formatting](./15.15-formatting/index.md): the one official formatter and its canonical layout.
- [§15.16 Formal grammar](./15.16-formal-grammar.md): the EBNF grammar of the syntax (reference).
- [§15.17 Block nesting](./15.17-block-nesting.md): how deeply a function's blocks may nest, W0003 and P0027.
