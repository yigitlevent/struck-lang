# §15.15 Formatting

[06 Syntax](../index.md) · [Design documents](../../00-intro.md)

The official formatter defines the canonical layout of `.sr` and `.srd` files. The goldens in [`tests/fixtures/format/`](../../../../tests/fixtures/format) pin its input and output for most of these cases.

1. [The formatter](./15.15.01-the-formatter.md): no options, the same tree out as in, the seven token changes, and the 100-column width.
2. [Declarations](./15.15.02-declarations.md): imports, record and union types, attributes, and `impl` and `trait` members.
3. [Statements and expressions](./15.15.03-statements-and-expressions.md): bodies, statements, `match`, pipelines and `?:`, blank lines and comments.
