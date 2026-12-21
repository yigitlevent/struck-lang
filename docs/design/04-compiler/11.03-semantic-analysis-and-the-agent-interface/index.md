# §11.03 Semantic analysis and the agent interface

[04 Compiler](../index.md) · [Design documents](../../00-intro.md)

The compiler is the source of truth for AI agents, not merely a binary producer. Its semantic model is served through the Struck Agent Interface (SAI): a stable, versioned JSON-RPC interface whose operations answer what a symbol is, what a type looks like in memory, which diagnostics a project has, and how to fix, format or rename code. This section is the home of SAI's operations and schemas.

## Pages

1. [Overview](./11.03.01-overview.md): what SAI is, the protocol contract, compatibility, and the principle of no AI-specific syntax.
2. [Operations](./11.03.02-operations.md): the table of SAI operations and where each one's schema is.
3. [Sessions, snapshots and budgets](./11.03.03-sessions-snapshots-and-budgets.md): the session root, result `meta`, snapshots, continuations, output budgets, overlays and result order.
4. [Errors](./11.03.04-errors.md): JSON-RPC and SAI errors, and every `sai_code` with its details.
5. [Shared schema types](./11.03.05-shared-schema-types.md): `ModulePath`, `SourceRange`, `SymbolRef`, `TypeExpr`, `Diagnostic` and the other types operations share.
6. [Safety facts schema](./11.03.06-safety-facts-schema.md): the ownership, borrow and destruction facts `code.check` returns.
7. [Schemas: `sai.initialize`, `symbol.resolve`, `type.inspect`](./11.03.07-schemas-sai-initialize-symbol-resolve-type-inspect.md): opening a session, resolving a name, describing a type.
8. [Schema: `symbol.inspect`](./11.03.08-schema-symbol-inspect.md): a symbol's type, ownership, effects, constraints, closures and other sites.
9. [Schemas: `code.check`, `code.explain`](./11.03.09-schemas-code-check-code-explain.md): checking a project and explaining a diagnostic.
10. [Schemas: `code.fix`, `code.format`, `refactor.rename`](./11.03.10-schemas-code-fix-code-format-refactor-rename.md): the operations that change files.
11. [Schemas: `symbol.at`, `symbol.references`, `scope.names`, `symbol.outline`](./11.03.11-schemas-symbol-at-symbol-references-scope-names-symbol-outline.md): cursor and file queries for editors.
12. [Schema: `layout.inspect`](./11.03.12-schema-layout-inspect.md): a type's memory layout, the layout rules and their errors.
13. [Changelog](./11.03.13-changelog.md): the version history of the SAI schema.
14. [Schema: `signature.help`](./11.03.14-schema-signature-help.md): the signature of the call at a cursor, for editors.
15. [Schemas: `symbol.search`, `symbol.implementations`](./11.03.15-schemas-symbol-search-symbol-implementations.md): finding a declaration by name, and a trait's impls, for editors.
16. [Schema: `tokens.classify`](./11.03.16-schema-tokens-classify.md): what each name in a file resolves to, for semantic highlighting.
17. [Schema: `hints.list`](./11.03.17-schema-hints-list.md): the inferred types and pipeline facts an editor shows beside the code.
18. [Schema: `module.imports`](./11.03.18-schema-module-imports.md): a module's imports, exports, and the modules it reaches and that reach it.
19. [Schema: `symbol.graph`](./11.03.19-schema-symbol-graph.md): the project as a graph of symbols and kinded edges.
20. [Schema: `performance.inspect`](./11.03.20-schema-performance-inspect.md): the performance report of an entry function's native build.
21. [Schema: `change.analyze`](./11.03.21-schema-change-analyze.md): the semantic diff between a base state and the current one.
22. [Schemas: `test.run`, `test.list`](./11.03.22-schemas-test-run-test-list.md): running the tests a selection keeps, and listing them.
23. [Schema: `project.describe`](./11.03.23-schema-project-describe.md): the package facts, modules and entry points of the project.
24. [Schema: `context.render`](./11.03.24-schema-context-render.md): the declarations of a path, module, symbol or change, with the facts they don't write.
25. [Schema: `signature.change`](./11.03.25-schema-signature-change.md): changing a function's parameters and every call of it.
26. [`symbol.inspect` usage](./11.03.26-symbol-inspect-usage.md): a checked usage example, the mistakes a call can make and the related symbols.
27. [Schema: `run.watch`](./11.03.27-schema-run-watch.md): one cycle of the watch loop: check, run `main`, run the tests a change reaches.
