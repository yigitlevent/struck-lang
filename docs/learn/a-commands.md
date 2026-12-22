# A. The `struck` commands

This appendix lists every `struck` command with one real example and the SAI operation behind it. Every output below comes from a project named `shelf`, which holds one record, one function and one test:

```struck-types
type Book = { pages: i32; stars: i32; }
```

```struck
export let totalPages(books: Slice<Book>): i32 {
  let mut total = 0;

  for (let book in books) {
    total += book.pages;
  }

  return total;
}

let main() {
  let mut books: Vec<Book> = Vec.new();
  Vec.push(mut books, Book { pages: 412; stars: 5 });
  Vec.push(mut books, Book { pages: 188; stars: 4 });
  let pages = totalPages(books);
  print("{pages} pages");
}
```

The test is in `tests/main.tests.sr`:

```sh
cat tests/main.tests.sr
```

```text
test "totalPages adds the pages" {
  let mut books: Vec<Book> = Vec.new();
  Vec.push(mut books, Book { pages: 10; stars: 1 });
  Vec.push(mut books, Book { pages: 20; stars: 2 });
  assert(totalPages(books) == 30);
}
```

## The commands at a glance

Each command is an adapter over the SAI operation in the second column. Appendix B explains what an operation is, and the operations themselves are in [04 §11.03.02 Operations](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.02-operations.md).

| Command | What it does | SAI operation |
| --- | --- | --- |
| `struck init NAME` | Creates a project folder | none |
| `struck check` | Prints the diagnostics | `code.check` |
| `struck fmt` | Lays the files out in the canonical style | `code.format` |
| `struck fix` | Applies every proven repair | `code.fix` |
| `struck test` | Checks, then runs the tests | `test.run` |
| `struck build` | Checks, then compiles | none (the check is `code.check`'s) |
| `struck run SCRIPT` | Runs a script of `struck.json` | none |
| `struck explain CODE` | Explains a diagnostic code | `code.explain` |
| `struck explain symbol NAME` | Explains a symbol | `symbol.inspect` |
| `struck context` | Prints declarations with the facts they don't write | `context.render` |
| `struck inspect graph` | Prints the symbol graph | `symbol.graph` |
| `struck inspect performance` | Prints what a native build does at each place | `performance.inspect` |
| `struck api diff` | Says what a change does to the API | `change.analyze` |
| `struck --stdio` | Serves SAI as JSON-RPC | all of them |
| `struck --lsp` | Serves editors | all the editor queries |

Four options work the same everywhere:

| Option | Meaning |
| --- | --- |
| `--root DIR` | The project root. The working directory is the default. |
| `--json` | Print the SAI result as one JSON object, for a program to read. |
| `--help` | Print the command's options. |
| `--version` | Print the compiler's version, on `struck` alone. It prints `struck 0.6.0`. <!-- x-release-please-version --> |

`struck` with no command prints the help and exits with 2.

## `struck init`

Creates a folder with a manifest, `types/main.srd`, `src/main.sr`, `tests/main.tests.sr`, the agent guide `AGENTS.md`, a lock file and an `assets/` folder. Chapter 1 lists them.

```sh
struck init shelf
```

```text
created shelf: run `cd shelf && struck check`
```

It asks SAI nothing: before it runs there is no project to ask about. See [05 §14.01.01](../design/05-tooling/14.01-command-line-interface/14.01.01-struck-init.md).

## `struck check`

Checks every file and prints each diagnostic as `path:line:column: severity[CODE]: message`, then a summary line. It builds nothing.

```sh
struck check
```

```text
no errors
```

With an error in the project, the exit status is 1:

```text
src/main.sr:3:3: error[P0001]: expected `;` after binding declaration
tests/main.tests.sr:5:10: error[R0005]: name `totalPages` is not declared
2 errors
```

The second error follows from the first: the file with the syntax error gave no `totalPages`. Read the first error first.

| Option | Effect |
| --- | --- |
| `--json` | The SAI `code.check` result: `diagnostics`, `safety_facts`, `extern_items`, `checked_files` and `meta`. |
| `--format` | Also lists each file that is not formatted, as `path: not formatted`, and exits 1 for any. |

The first diagnostic in `--json` is:

```json
{"code":"P0001","severity":"error","message":"expected `;` after binding declaration",
 "rule":"syntax.unexpected_token",
 "primary":{"path":"src/main.sr","start_byte":33,"end_byte":38},
 "related":[],"repairs":[]}
```

`code.check` also runs every test that has no effects, so a failing pure test is a diagnostic of `check` (code V). Exit statuses: 0 with no errors (warnings don't count), 1 with errors, 2 when the root is not a folder. See [05 §14.01.02](../design/05-tooling/14.01-command-line-interface/14.01.02-struck-check-and-struck-fmt.md).

## `struck fmt`

Rewrites the project's `.sr` and `.srd` files in the canonical style and prints each file it changed. A second run prints nothing.

```sh
struck fmt --check
```

```text
src/main.sr: not formatted
```

```sh
struck fmt
```

```text
src/main.sr
```

| Option | Effect |
| --- | --- |
| `--check` | Writes nothing, lists the files that are not formatted and exits 1 if there are any. |
| `PATHS` | Formats only these files. |

A file with a syntax error is left alone. Exit statuses: 0 when every file is formatted or was written, 1 for `--check` finding a file or for a syntax error, 2 for any other SAI error. The operation is `code.format`; an editor calls it with `dry_run` to get the edits without writing. See [06 §15.15 Formatting](../design/06-syntax/15.15-formatting/index.md).

## `struck fix`

Applies every diagnostic's repair when the compiler proved exactly one, round after round until none is left. A diagnostic with two possible repairs is a choice, and `fix` leaves it to you.

A function that writes `@effects` above a body, where the compiler computes the effects itself, gets the warning W0006:

```text
src/main.sr:1:1: warning[W0006]: `totalPages` has a body, so its effects are computed; `@effects` here is not needed
no errors, 1 warning
```

```sh
struck fix
```

```text
src/main.sr: fixed
1 fixed, 0 left
```

The repair deleted the attribute, and `struck check` is clean again. `struck fix` never guesses: what it writes, the compiler proved. The operation is `code.fix`, which returns the edits, the diagnostics it fixed and a fresh check. See [04 §11.03.10](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.10-schemas-code-fix-code-format-refactor-rename.md).

## `struck test`

Checks the project, then runs every test in the reference interpreter, on one worker thread per core.

```sh
struck test
```

```text
ran 1 · failed 0 · not run 0
```

A failing `assert` shows both sides:

```text
FAIL tests/main.tests.sr:1 "totalPages adds the pages"
  assert(totalPages(books) == 31)
         left:  30
         right: 31

ran 1 · failed 1 · not run 0
```

| Option | Effect |
| --- | --- |
| `PATH` | Runs only the tests in this file or folder. |
| `--json` | The SAI `test.run` result. |
| `--native` | Runs every test natively. |
| `--link FILE`, `-l LIB` | What native tests link, as for `struck build`. |

```json
{"diagnostics":[],"tests":[{"name":"totalPages adds the pages","path":"tests/main.tests.sr","line":1,"outcome":"passed"}],"ran":1,"failed":0,"not_run":0}
```

A test that calls C runs natively: `struck test` builds the tests with `clang`, links the files of `--link` and the libraries of `-l`, and runs each test in a process of its own. `--native` runs every test that way, at full speed and without the interpreter's limit of 10,000 nested calls. Exit status 0 when every test that ran passed, 1 after a check error or a failed test. `struck test` does not list tests without running them: that is the SAI operation `test.list`. Chapter 14 is about tests, and [05 §14.01.03](../design/05-tooling/14.01-command-line-interface/14.01.03-struck-test.md) has the full output rules.

## `struck build`

Checks the project and, with no errors, compiles it with `clang` into `.out/<target>/<mode>/<name>`.

```sh
struck build
```

```text
built /home/me/shelf/.out/x86_64-unknown-linux-gnu/debug/shelf
```

A second run with nothing changed prints `up to date` and the same path, because the build writes a `.stamp` file beside the program that records what it was built from.

| Option | Effect |
| --- | --- |
| `--mode debug\|release\|small` | `debug` is the default: no optimization, with debug information. `release` optimizes for speed and `small` for size. |
| `--target TRIPLE` | The target instead of the manifest's. A triple the compiler doesn't support is A0002. |
| `--emit exe\|obj` | An executable, or an object file for a C program to link. |
| `--out PATH` | Where to write the artifact. |
| `--link FILE`, `-l LIB` | A C source or object, or a library, to link. Chapter 17 shows them. |
| `--clean` | Removes `.out/` first. |
| `--json` | One object: `diagnostics`, `errors`, `artifact`, `rebuilt`. |

```json
{"diagnostics":[],"errors":[],"artifact":"/home/me/shelf/.out/x86_64-unknown-linux-gnu/debug/shelf","rebuilt":false}
```

Compiling is not an SAI operation: SAI answers questions about a program, and `build` makes one. The check before it is the one `code.check` runs. See [05 §14.01.05](../design/05-tooling/14.01-command-line-interface/14.01.05-struck-build.md).

## `struck run`

Runs a script from the `scripts` of the nearest `struck.json`, in that file's folder, with the extra arguments passed on. `struck init` writes two scripts: `check` and `start`.

```sh
struck run start
```

```text
up to date /home/me/shelf/.out/x86_64-unknown-linux-gnu/debug/shelf
600 pages
```

`start` is `struck build && ./.out/x86_64-unknown-linux-gnu/debug/shelf`. The command exits with the script's status. A name the manifest doesn't have gives:

```text
struck run: `struck.json` has no script `nothing`; it has check, start
```

and exit status 1. `run` uses no SAI operation. See [05 §14.01.04](../design/05-tooling/14.01-command-line-interface/14.01.04-struck-explain-and-struck-run.md).

## `struck explain`

With a code, it prints the rule behind a diagnostic:

```sh
struck explain O0001
```

```text
O0001: Use of moved value
rule: ownership.use_after_move

The value or overlapping field was moved and has not been reinitialized.
```

An unknown code gives `struck explain: `X9999` isn't a diagnostic code in the catalog` and exit status 1. The operation is `code.explain`; the `--json` result has `code`, `summary`, `rule`, `cause` and `repairs`.

With `symbol` and a name, it explains a symbol of the project or of the library:

```sh
struck explain symbol totalPages
```

```text
main:totalPages(books: Slice<main:Book>): i32
effects: none
```

`--examples` adds a usage example that the compiler checked, the mistakes a call can make, and related symbols:

```sh
struck explain symbol Vec.push --examples
```

```text
core:Vec.push(mut v: Vec<T, A>, move x: T): unit
effects: alloc
constraints: A: Allocator

example:
  let mut v: Vec<i32> = Vec.new();
  let x: i32 = 0;
  Vec.push(mut v, x);

common mistakes:
  T0005 type.call_arity: Incorrect argument count
  T0002 type.mismatch: Type mismatch
  T0083 type.argument_mark: an argument's mark doesn't match its parameter's mode
  …
```

`explain symbol` is `symbol.inspect`, whose `--json` result also has the ownership of each parameter and the places in the body that allocate or capture. See [05 §14.01.04](../design/05-tooling/14.01-command-line-interface/14.01.04-struck-explain-and-struck-run.md).

## `struck context`

Prints declarations as written, with what the compiler worked out above each one, as comments. Give one of a path, `--symbol`, `--module` or `--changed`:

```sh
struck context --module main
```

```text
// src/main.sr
export let totalPages(books: Slice<Book>): i32 {
  let mut total = 0;

  for (let book in books) {
    total += book.pages;
  }

  return total;
}

// @effects(alloc, io), computed
let main() {
  …
}

// types/main.srd
type Book = {
  pages: i32;
  stars: i32;
}
```

The comment `// @effects(alloc, io), computed` is the fact the text doesn't say. `--changed [REVISION]` prints only the declarations that changed since a git revision, `HEAD` by default. Without any selector the command prints `struck context: give one of a path, `--symbol`, `--module` and `--changed`` and exits 2. The operation is `context.render`. See [05 §13.04](../design/05-tooling/13.04-semantic-context-and-inspection-api.md).

## `struck inspect graph`

Prints the symbol graph: which symbols call, use or contain which. Give a symbol, a file, a folder or `--module`, or nothing for the whole project:

```sh
struck inspect graph totalPages --format dot
```

```text
digraph struck {
  "main:main" -> "main:totalPages" [label="call"];
  "main:totalPages" -> "core:Slice" [label="type_use"];
  "main:totalPages" -> "main:Book" [label="type_use"];
  "main:totalPages" -> "main:Book" [label="field pages"];
  "test:main:test \"totalPages adds the pages\"" -> "main:totalPages" [label="call"];
}
```

The test is a node too, so you can see what covers a function. The default `--format` is `json`, SAI's form, which starts with a summary:

```json
{"summary":{"nodes":9,"edges":15,"kinds":{"call":5,"field":5,"type_use":5}},"edges":[ … ]}
```

| Option | Effect |
| --- | --- |
| `--depth N` | How many edges away from the target to go. |
| `--direction in\|out\|both` | Which way to follow edges. |
| `--edges call,import,…` | Only these kinds: `call`, `value`, `type-use`, `field`, `implements`, `variant`, `instantiation`, `import`. |

The operation is `symbol.graph`.

## `struck inspect performance`

Builds the program natively and lists what it does at each place, so you can see allocations, moves and calls without reading assembly.

```sh
struck inspect performance
```

```text
Performance of `main` at -O0

Guaranteed (46)
  move 21 · static call 18 · allocation 7
  main.main (15)
    static call: `Vec.new<Book>` (src/main.sr:12:30)
    move: a `Vec<Book>` (src/main.sr:12:3)
    move: a `main.Book` (src/main.sr:13:3)
    …
```

`--entry NAME` picks another entry function than `main`, `--level -O0|-O2` the optimization level, and `--json` prints the report as data. The operation is `performance.inspect`. Chapter 18 uses it. See [05 §13.05](../design/05-tooling/13.05-performance-inspection.md).

## `struck api diff`

Compares the project with another state of it and says, for each symbol, what changed and whether it breaks the code of other packages. The other state is two git revisions (`main..feature`), one revision against the files on disk (`main`), or a folder (`--base-root DIR`).

Take a copy of `shelf`, then add a parameter to the exported `totalPages`:

```sh
struck api diff --base-root ../shelf-old
```

```text
breaking   main:totalPages signature (parameter_changed)
breaking   main:totalPages ownership (ownership_changed)
2 changes, 2 breaking: the API is broken
```

The word in parentheses is the compatibility rule that decided. The same change to a function that isn't `export`ed is `compatible` by the rule `private`. The exit status is 0 when the API is compatible, 1 when a change breaks it, and 2 for a usage error or a base the command can't read. The operation is `change.analyze`; `--json` gives the full `before` and `after` of each change. Chapter 15 shows how to read it. See [05 §13.07](../design/05-tooling/13.07-semantic-diff-and-impact-analysis.md).

## `struck --stdio`

Serves SAI as newline-delimited JSON-RPC on standard input and output, with the working directory as the project root. This is how a coding agent or your own script asks questions. Appendix B explains the protocol and gives a script.

```sh
struck --stdio
{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.45.0"]}}
```

## `struck --lsp`

Serves the Language Server Protocol on standard input and output, for editors. Each editor request turns into SAI calls: diagnostics are `code.check`, hover is `symbol.at`, rename is `refactor.rename`, completion is `scope.names`. The VS Code extension in `editors/vscode/` starts it for you. `--lsp` cannot be combined with `--stdio` or `--version`. See [05 §14.01.06](../design/05-tooling/14.01-command-line-interface/14.01.06-the-language-server.md).

## See also

- [05 §14.01 Command-line interface](../design/05-tooling/14.01-command-line-interface/index.md): the rules of every command.
- [04 §11.03 Semantic analysis and the agent interface](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md): the operations' schemas.
- Appendix B: how SAI works.
