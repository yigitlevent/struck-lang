# 15. The compiler as a tool

In this chapter you use what the compiler knows, in daily work. You ask it about a symbol, read its diagnostics as data, let it apply repairs, formatting and renames that it has proven safe, and compare two states of a project. Then you set it up for a coding agent.

## One interface, many users

Chapter 1 said that the commands, the editor's hover and a coding agent get the same answers from the same place. That place is SAI, the Struck Agent Interface. Each question is an **operation** with a name, such as `code.check`, and each operation takes a JSON object and returns one.

Each user of SAI is a thin layer over it:

| You use | It asks SAI |
| --- | --- |
| `struck check` | `code.check` |
| `struck fix` | `code.fix` |
| `struck fmt` | `code.format` |
| `struck explain symbol NAME` | `symbol.inspect` |
| `struck context` | `context.render` |
| `struck test` | `test.run` |
| `struck api diff` | `change.analyze` |
| Hover in the editor (`struck --lsp`) | `symbol.at` |
| Rename in the editor, or from an agent | `refactor.rename` |
| An agent (`struck --stdio`) | Any of them |

So there is no second implementation that could disagree. When a command says a function is pure, an agent that asks `symbol.inspect` hears the same, and the editor shows the same hover.

The program for this chapter keeps scores. Its types:

```struck-types
type Score = {
  pub player: i32;
  pub points: i32;
}
```

Its code, with a test:

```struck id=tally
export let total(scores: Slice<Score>): i32 {
  let mut sum = 0;

  for (let score in scores) {
    sum += score.points;
  }

  return sum;
}

export let record(mut scores: Vec<Score>, move score: Score): unit {
  Vec.push(mut scores, move score);
}

let main() {
  let mut scores: Vec<Score> = Vec.new();
  record(mut scores, Score { player: 1; points: 12 });
  record(mut scores, Score { player: 2; points: 31 });
  let sum = total(scores);
  print("total {sum}");
}
```

```struck-tests uses=tally
test "total adds the points" {
  let mut scores: Vec<Score> = Vec.new();
  record(mut scores, Score { player: 1; points: 12 });
  record(mut scores, Score { player: 2; points: 31 });
  assert(total(scores) == 43);
}
```

`struck run start` prints `total 43`. Note that `total` and `record` are `export`ed with their result types written, which an exported function needs (T0001).

## Inspecting a symbol

`struck explain symbol` prints a function's signature as the compiler sees it, with the effects it computed:

```sh
struck explain symbol total
struck explain symbol record
struck explain symbol main
```

```text
main:total(scores: Slice<main:Score>): i32
effects: none
main:record(mut scores: Vec<main:Score>, move score: main:Score): unit
effects: alloc
main:main(): unit
effects: alloc, io
```

The names are qualified with their module: `main:total`. `record` allocates because `Vec.push` may grow the list. `main` calls it and prints, and nobody wrote that down (chapter 10).

`--json` gives the full answer, the result of `symbol.inspect`. Here is `record`, trimmed to the parts that this book has taught:

```json
{
  "symbol": { "module": "main", "name": "record", "kind": "function" },
  "ownership": {
    "parameters": [
      { "name": "scores", "mode": "mutable_borrow" },
      { "name": "score", "mode": "value" }
    ],
    "result_mode": "unit"
  },
  "effects": { "status": "known", "names": ["alloc"] },
  "effects_declared": false
}
```

`mutable_borrow` is `mut` and `value` is `move` (chapters 5 and 6). `effects_declared: false` says that the compiler computed the effects from the body. A function that you gave an `@effects` states them, and says `true` (chapter 10). The same answer has the type, the position of the declaration and every method the body calls.

`struck context` prints a declaration as written, with what the text doesn't hold put in comments. It is the question to ask before changing a function that you didn't write:

```sh
struck context --symbol record
```

```text
// src/main.sr
// @effects(alloc), computed
export let record(mut scores: Vec<Score>, move score: Score): unit {
  Vec.push(mut scores, move score);
}
```

The editor's hover is the same question, put by position. Over the `total` in `total(scores)` it sends `symbol.at` with the file and the byte offset of the pointer, and gets the symbol back with its type:

```json
{ "method": "symbol.at", "params": { "path": "src/main.sr", "offset": 429 } }
```

```json
{ "target": { "name": "total", "kind": "function",
              "range": { "path": "src/main.sr", "start_byte": 428, "end_byte": 433 },
              "symbol": { "module": "main", "name": "total", "kind": "function" } } }
```

(The reply also has the type, as in `symbol.inspect`.)

## Diagnostics as data

A diagnostic is a line of text for you and an object for a tool. To see one, write the type of `Score` with `export`, as if it were a function:

```struck-types
export type Score = { // P0007
  pub player: i32;
  pub points: i32;
}
```

```sh
struck check
```

```text
types/main.srd:1:8: error[P0007]: `export` is not allowed on type declarations
1 error
```

`struck check --json` prints the same result as one line of JSON. This is it, with `safety_facts`, the list of what the ownership checker saw, left out and the lines broken:

```json
{
  "diagnostics": [
    {
      "code": "P0007",
      "severity": "error",
      "message": "`export` is not allowed on type declarations",
      "rule": "module.forbidden_export",
      "primary": { "path": "types/main.srd", "start_byte": 7, "end_byte": 11 },
      "related": [],
      "repairs": [
        {
          "label": "delete `export`",
          "certainty": "proven",
          "edits": [
            { "range": { "path": "types/main.srd", "start_byte": 0, "end_byte": 7 },
              "replacement": "" }
          ]
        }
      ]
    }
  ],
  "checked_files": ["src/main.sr", "struck.json", "tests/main.tests.sr", "types/main.srd"],
  "meta": { "truncated": false, "continuation": null, "snapshot": "5c3e794b54ed7ee4554dafd55c93170b" }
}
```

| Field | Meaning |
| --- | --- |
| `code`, `rule` | The code you know (chapter 1) and the name of the rule it breaks. |
| `primary` | The text it is about, as a byte range of a file. Tools use bytes, not lines, so a range is exact. |
| `related` | Other places that belong to it, such as the private declaration of an R0004. |
| `repairs` | Edits that would remove the error, each with a `certainty`. |
| `snapshot` | A hash of the project's state. Two answers with the same snapshot are about the same text. |

`proven` means the compiler has shown that the edit fixes this diagnostic and changes nothing else. The other value, `suggested`, is a likely fix that the compiler has not proven, and `struck fix` never applies it.

## Edits the compiler proves

Three operations change files, and each checks its edit before it writes.

**`struck fix`** applies every proven repair that a diagnostic has alone:

```sh
struck fix
```

```text
types/main.srd: fixed
1 fixed, 0 left
```

`export` is gone from the first line of `types/main.srd`, and `struck check` prints `no errors`. A diagnostic with several proven repairs is a choice, and `struck fix` leaves it to you.

**`struck fmt`** lays the files out in the one official style, and prints the files it changed. A file in another layout:

```struck
export let total(scores: Slice<Score>): i32 {
  let mut sum = 0;
  for (let score in scores) { sum += score.points; }
  return sum;
}
```

`struck check` accepts it. `struck check --format` doesn't, because formatting is part of what a team agrees on:

```text
src/main.sr: not formatted
no errors
```

`struck fmt` prints `src/main.sr`, and the loop is spread over three lines with a blank line before it and one before `return`, as in the chapter's program. The formatter checks that its output parses to the same tree as its input, so it never changes what a program means.

**Rename** has no command. It is an edit that you ask your editor for, or an agent asks SAI for, because it needs a symbol and not a word. To rename `total` to `sumPoints` everywhere, the request is:

```json
{ "method": "refactor.rename",
  "params": { "symbol": { "module": "main", "name": "total", "kind": "function" },
              "new_name": "sumPoints" } }
```

The answer lists the three edits it wrote: the declaration, the call in `main` and the call in the test:

```json
{ "edits": [
    { "range": { "path": "src/main.sr", "start_byte": 11, "end_byte": 16 }, "replacement": "sumPoints" },
    { "range": { "path": "src/main.sr", "start_byte": 428, "end_byte": 433 }, "replacement": "sumPoints" },
    { "range": { "path": "tests/main.tests.sr", "start_byte": 192, "end_byte": 197 }, "replacement": "sumPoints" } ],
  "snapshot": "7daba6c4877b9ab01a5e85de43036fdf" }
```

A text search for `total` would also find a local variable and the word in a string. The rename changes only what the checker resolved to this function, in every file, and `import` lines too. It checks the renamed project before it writes, and refuses when the result would be wrong. Renaming `total` to `record` is `rename.collision`, and to `let` is `rename.invalid_name`. The first, trimmed:

```json
{ "error": { "code": -32000, "message": "SAI operation failed",
             "data": { "sai_code": "rename.collision",
                       "details": { "new_name": "record" } } } }
```

Nothing is written when it refuses. With `"dry_run": true` it returns the edits without writing them, which is how an editor shows a preview.

## `struck api diff`

A rename is safe inside your project and not outside it. Another project that imports `total` breaks when it is gone. `struck api diff` compares the exported names of two states of the project and says which changes break the people who use them.

Keep a copy of the project before the change, then compare:

```sh
struck api diff --base-root ../tally-v1
```

```text
compatible main:sumPoints added (export_added)
breaking   main:total removed (export_removed)
2 changes, 1 breaking: the API is broken
```

With `--base-root` the base is a folder. With a git repository, a revision is the base: `struck api diff v1.0` compares the revision with the files on disk, and `struck api diff v1.0..v1.1` compares two revisions. The command exits with 1 when a change is breaking.

Each change has a rule: `export_added` and `export_removed`, `parameter_changed` when a signature differs, `ownership_changed` when a parameter's mode differs, and a few more. Add a function and the list grows by a compatible line:

```text
compatible main:best added (export_added)
compatible main:sumPoints added (export_added)
breaking   main:total removed (export_removed)
3 changes, 1 breaking: the API is broken
```

`--json` has the same list, and an `impact` part that says who is hurt. For the removed `total` it lists where the base project calls it:

```json
{ "symbol": { "module": "main", "name": "total", "kind": "function" },
  "call_sites": [ { "path": "src/main.sr", "start_byte": 428, "end_byte": 433 },
                  { "path": "tests/main.tests.sr", "start_byte": 192, "end_byte": 197 } ],
  "symbols": [ { "module": "main", "name": "main", "kind": "function" } ],
  "tests": [ { "module": "test:main", "name": "total adds the points" } ],
  "modules": ["main", "test:main"] }
```

An agent that was told to change `total` reads that before it does, and so knows which tests to run.

## Working with a coding agent

An agent that writes Struck needs two things: the rules of the language, and a way to ask the compiler. A project gives it both.

**`AGENTS.md`.** `struck init` writes it into the project. Coding agents read a file with this name at the start of a session. It holds the commands, the layout of a project, short guides to records, `match`, ownership and tests, and what to do when a check fails. Four lines of its commands part:

```text
- `struck check`: check the project. Run it after every change and fix every error before going on.
- `struck check --json`: the same check as JSON, with each diagnostic's code, rule, range and repairs.
- `struck fmt`: lay out every `.sr` and `.srd` file in the one official style; `struck check --format` fails on a file that isn't.
- `struck explain <CODE>`: what a diagnostic code means and how to fix it, such as `struck explain O0001`.
```

The file is yours: add what is true of your project, such as which module to read first.

**`struck --stdio`.** It serves SAI on standard input and output. One request is one line of JSON, one reply is one line, and the project is the working directory. Start with `sai.initialize`, which names the versions the client understands:

```sh
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.45.0"]}}' \
  '{"jsonrpc":"2.0","id":2,"method":"symbol.inspect","params":{"symbol":{"module":"main","name":"record","kind":"function"}}}' \
  '{"jsonrpc":"2.0","id":3,"method":"symbol.inspect","params":{"symbol":{"module":"main","name":"nope","kind":"function"}}}' \
  | struck --stdio
```

The first reply names the schema and the operations (shortened here):

```json
{ "jsonrpc": "2.0", "id": 1,
  "result": { "schema_version": "1.45.0", "compiler_version": "0.4.0",
              "methods": ["sai.initialize", "symbol.resolve", "symbol.inspect", "code.check", "…"],
              "limits": { "default_output_budget": { "max_bytes": 262144, "max_items": 200 } } } }
```

The second is the `symbol.inspect` of `record` that you saw above, and the third is an error, with a code the client can act on:

```json
{ "jsonrpc": "2.0", "id": 3,
  "error": { "code": -32000, "message": "SAI operation failed",
             "data": { "sai_code": "symbol.not_found",
                       "details": { "module": "main", "name": "nope" } } } }
```

An agent can also check text that isn't saved. `code.check` takes `sources`, files as the agent holds them, and answers as if they were on disk. Here the `12` in `main` is replaced by `"12"`:

```json
{ "diagnostics": [
    { "code": "T0002", "severity": "error",
      "message": "expression context expected `i32`, found `str`",
      "rule": "type.mismatch",
      "primary": { "path": "src/main.sr", "start_byte": 354, "end_byte": 358 },
      "related": [], "repairs": [] } ],
  "checked_files": ["src/main.sr", "struck.json", "tests/main.tests.sr", "types/main.srd"] }
```

A good loop for an agent is the one a person follows: change a file, `struck check --json`, apply a proven repair or read the rule with `struck explain CODE`, and run `struck test --json` when the check is clean. Ask `struck context` and `symbol.inspect` before a change, and `struck api diff` after it. Every answer carries its `snapshot`, so the agent knows which state of the files it is about.

The results are limited in size: a big answer is cut, with `"truncated": true` and a `continuation` to ask for the rest. Appendix B explains it.

## For Rust programmers

`rust-analyzer` answers an editor's questions, `cargo fix` applies the repairs of rustc, `cargo semver-checks` compares two versions of a crate, and `cargo test` and `cargo fmt` are the other tools. In Struck they are one interface, so a repair that `struck fix` applies, a rename and an agent's query all rest on the same checked model, and every one of them is available as JSON.

## Exercise

1. In a project of your own, write `export` before a `type` and run `struck check --json`. Find the `repairs` entry, then run `struck fix` and read the file.
2. Run `struck explain symbol` on three of your functions. Which of them allocates? Write what you expected before you look.
3. Copy the project to another folder. In the first, add a parameter to an exported function and run `struck api diff --base-root` with the copy. Which rules fire?
4. Send `sai.initialize` and a `symbol.inspect` of one of your functions to `struck --stdio` with `printf`, as above.
5. Add a line to your `AGENTS.md` that names the module an agent should read first.

## See also

- [05 §13.06 Struck Agent Interface (SAI)](../design/05-tooling/13.06-struck-agent-interface-sai.md): what SAI is and who uses it.
- [04 §11.03 Semantic analysis and the agent interface](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md): every operation, with its schema.
- [04 §11.03.10 Schemas: `code.fix`, `code.format`, `refactor.rename`](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.10-schemas-code-fix-code-format-refactor-rename.md): the edits and the `rename.*` errors.
- [05 §13.07 Semantic diff and impact analysis](../design/05-tooling/13.07-semantic-diff-and-impact-analysis.md): `struck api diff`.
- [05 §14.01 Command-line interface](../design/05-tooling/14.01-command-line-interface/index.md): every `struck` command.
- [05 §14.01.07 The guide `struck init` writes](../design/05-tooling/14.01-command-line-interface/14.01.07-the-guide-struck-init-writes.md): `AGENTS.md`.
