# §14.01 Command-line interface

[05 Tooling](../index.md) · [Design documents](../../00-intro.md)

The `struck` command checks, formats, tests, builds and runs a project, and serves the semantic model to agents and editors.

```sh
$ struck --version
struck 0.1.0
$ struck --version extra
error: the subcommand 'extra' cannot be used with '--version'
$ echo $?
2
```

## Rules for every command

1. Every command takes `--help`.
2. `struck --version` prints the version.
3. `--version` with anything else (`--version extra`, `--version --stdio`) is a usage error: exit 2.
4. `struck` with no arguments prints the help to standard error and exits 2.
5. Each command maps to one or more SAI operations ([§11.03](../../04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md)). The CLI is an adapter like every other: third-party tools depend on the SAI schema, not on the CLI flags.

## Commands

| Command | What it does |
| --- | --- |
| `struck init <name>` | Creates a project folder ([page](./14.01.01-struck-init.md)) |
| `struck check [--root <dir>] [--json]` | Checks the project and prints its diagnostics (SAI `code.check`) ([page](./14.01.02-struck-check-and-struck-fmt.md)) |
| `struck check --format` | Also lists the files that are not formatted ([page](./14.01.02-struck-check-and-struck-fmt.md)) |
| `struck fmt [--root <dir>] [--check] [paths…]` | Lays out files in the canonical style (SAI `code.format`) ([page](./14.01.02-struck-check-and-struck-fmt.md)) |
| `struck fix [--root <dir>]` | Applies each proven repair, round after round until none is left, and prints the files it changed (SAI `code.fix`) ([§11.03.10](../../04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.10-schemas-code-fix-code-format-refactor-rename.md)) |
| `struck test [--root <dir>] [path] [--json]` | Checks the project and runs its tests ([page](./14.01.03-struck-test.md)) |
| `struck explain <code> [--json]`, `struck explain symbol <name> [--examples] [--root] [--json]` | Explains a diagnostic code (SAI `code.explain`), or a symbol with a checked usage example (SAI `symbol.inspect`) ([page](./14.01.04-struck-explain-and-struck-run.md)) |
| `struck run <script> [args…]` | Runs a script of the manifest ([page](./14.01.04-struck-explain-and-struck-run.md)) |
| `struck build` | Checks the project and compiles it ([page](./14.01.05-struck-build.md)) |
| `struck inspect performance` | Prints the performance report ([§13.05](../13.05-performance-inspection.md)) |
| `struck inspect graph [target] [--module <m>] [--depth <n>] [--direction in\|out\|both] [--edges <kinds>] [--format json\|dot]` | Prints the symbol graph of a symbol, a module, a file or the project (SAI `symbol.graph`) ([§13.04](../13.04-semantic-context-and-inspection-api.md)) |
| `struck api diff <base>[..<head>] [--base-root <dir>] [--json]` | Prints what changed between two git revisions, a revision and the files on disk, or another folder and the project, each change with its compatibility rule; exits 0 when the API is compatible, 1 when a change breaks it, 2 on a usage error or a base it can't read (SAI `change.analyze`) ([§13.07](../13.07-semantic-diff-and-impact-analysis.md)) |
| `struck context [path] [--symbol <name>] [--module <m>] [--changed [<revision>]] [--json]` | Prints the declarations of a file or folder, a symbol, a module, or what changed since a git revision (`HEAD` by default), as Struck source; exits 2 on a usage error (SAI `context.render`) ([§13.04](../13.04-semantic-context-and-inspection-api.md#project-context)) |
| `struck inspect layout "Table<Player>"` | Prints a type's layout ([§13.04](../13.04-semantic-context-and-inspection-api.md)) |
| `struck doc` | Generates documentation ([§14.02](../14.02-ecosystem.md)) |
| `struck doc search "mutable table access"` | Searches the documentation ([§13.10](../13.10-documentation-for-llm-retrieval.md)) |
| `struck bench` | Runs benchmarks ([§14.02](../14.02-ecosystem.md)) |
| `struck optimize suggest src/physics.sr` | Suggests optimizations for a file ([§13.11](../13.11-advanced-and-distinctive-facilities.md)) |
| `struck --stdio` | Serves SAI as newline-delimited JSON-RPC, the working directory as the project root |
| `struck --lsp` | Serves the Language Server Protocol on stdio, for editors ([page](./14.01.06-the-language-server.md)) |

## Pages

- [`struck init`](./14.01.01-struck-init.md): the files a new project gets.
- [The guide `struck init` writes](./14.01.07-the-guide-struck-init-writes.md): the `AGENTS.md` for agents writing Struck.
- [`struck check` and `struck fmt`](./14.01.02-struck-check-and-struck-fmt.md): diagnostics, the format check and the formatter.
- [`struck test`](./14.01.03-struck-test.md): running tests and reading failures.
- [`struck explain` and `struck run`](./14.01.04-struck-explain-and-struck-run.md): a code's explanation and the manifest's scripts.
- [`struck build`](./14.01.05-struck-build.md): options, artifacts and the stamp, `--json`, exit statuses.
- [The project manifest](./14.01.08-the-project-manifest.md): the fields of `struck.json` and the M codes.
- [The language server](./14.01.06-the-language-server.md): what each editor request maps to, projects, the VS Code client.

## See also

- [§13.06 Struck Agent Interface](../13.06-struck-agent-interface-sai.md)
- [§11.03 Semantic analysis and SAI](../../04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md)
- [§14.02 Ecosystem](../14.02-ecosystem.md)
