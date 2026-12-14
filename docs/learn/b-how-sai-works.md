# B. How SAI works

SAI, the Struck Agent Interface, is the compiler's answer service: a program sends a question as JSON and gets the compiler's answer as JSON. This appendix explains what the interface offers, what happens inside it when you ask, and how to write a client. Appendix A shows the commands that use it, and the schema of every operation is in [04 §11.03](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md).

All the outputs below come from a project named `shelf`, with this record and this function:

```struck-types
type Book = { pages: i32; stars: i32; }
```

```struck
let totalPages(books: Slice<Book>): i32 {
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

## What SAI does

SAI has 27 operations besides `sai.initialize`. Each one is a question with a fixed set of parameters and a fixed shape of answer. They fall into four groups.

| Group | Operations | You ask |
| --- | --- | --- |
| Inspect | `symbol.resolve`, `symbol.inspect`, `type.inspect`, `layout.inspect`, `symbol.graph`, `module.imports`, `project.describe`, `context.render`, `performance.inspect` | What is this? How is it stored? What reaches what? |
| Check | `code.check`, `code.explain`, `test.run`, `test.list`, `change.analyze` | What is wrong? What does this code mean? What does a change break? |
| Change | `code.fix`, `code.format`, `refactor.rename`, `signature.change` | Make this edit, and prove it right. |
| Editor queries | `symbol.at`, `symbol.references`, `scope.names`, `symbol.outline`, `signature.help`, `symbol.search`, `symbol.implementations`, `tokens.classify`, `hints.list` | What is under the cursor? What can I write here? |

`sai.initialize` opens a session. The table gives the version that added each operation: [04 §11.03.02](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.02-operations.md).

The operations that change files (`code.fix`, `code.format`, `refactor.rename`, `signature.change`) write them, or with `dry_run` return the edits and write nothing, which is what an editor wants. Every edit they make is one the compiler checked, not a guess about the text.

## The compiler's model

A check of a program passes it through stages, and each stage learns something that the text doesn't say:

| Stage | What it learns |
| --- | --- |
| Lexer and parser | The tokens and the shape of each file. |
| Resolver | What each name refers to, and which module each declaration belongs to. |
| Type checker | The type of every expression, the mode of every parameter, and what a result views. |
| Ownership | Where each value is moved, borrowed or destroyed. |
| Effects | What each function may do: allocate, panic, do IO. |
| Layout | The size, alignment and field offsets of each type. |

The stages run as queries. A query is one fact, such as "the effects of `totalPages`", computed from the facts it needs and remembered. When you ask for one thing, the compiler works out only what that answer needs, and when a file changes, only the facts that depend on it are worked out again.

SAI is a way to read these facts. It does not scan the text again or guess: `struck check`, the hover in your editor and a coding agent all read the same facts, so they cannot disagree. This is the rule that no tool re-derives meaning from the source text, and it is why a feature of the language is finished only when SAI can answer a question about it ([04 §11.01.01 "One source of truth"](../design/04-compiler/11.01-compiler-pipeline/11.01.01-stages.md)).

## A request from start to end

Here is one `symbol.inspect`: what is `totalPages`? The request is one line of JSON:

```json
{"jsonrpc":"2.0","id":2,"method":"symbol.inspect","params":{"symbol":{"module":"main","name":"totalPages","kind":"function"}}}
```

Four things happen:

1. **The envelope is read.** `jsonrpc`, `id` and `method` are JSON-RPC's, and the `id` comes back in the answer. `params` is an object of named fields, never a list. A field the operation doesn't know is an error.
2. **The symbol is resolved.** `module`, `name` and `kind` name one declaration. If none matches, the answer is the error `symbol.not_found`. If the name matches two, it is `symbol.ambiguous`, and the details list the candidates.
3. **The facts are collected.** The compiler loads the project, runs the stages the question needs, and reads the type, the modes, the effects and the place in the file.
4. **The answer is shaped.** The result has the fixed fields of `symbol.inspect`, and `meta` is added, as for every result.

The answer, with the types shortened:

```json
{"jsonrpc":"2.0","id":2,"result":{
  "symbol":{"module":"main","name":"totalPages","kind":"function"},
  "type":{"kind":"function",
          "parameters":[{"kind":"reference","mutable":false,"target":{"kind":"named","module":"core","name":"Slice","arguments":[…]}}],
          "result":{"kind":"primitive","name":"i32"}},
  "signature":{"parameters":[{"name":"books","type":{…},"passing":"shared_borrow","mode":"read"}],
               "result":{"kind":"primitive","name":"i32"}},
  "ownership":{"parameters":[{"name":"books","mode":"shared_borrow"}],"result_mode":"owned"},
  "effects":{"status":"known","names":[]},
  "effects_declared":false,
  "constraints":[],
  "declaration":{"path":"src/main.sr","start_byte":0,"end_byte":139},
  "meta":{"truncated":false,"continuation":null,"snapshot":"e2f5a2e98f675639703b48904f592a84"}}}
```

Read it as the answers to the questions of chapters 5 and 10:

| Field | It says |
| --- | --- |
| `ownership.parameters` | `books` is a shared borrow: the function reads it, and the caller keeps it. |
| `effects` | `known`, and `names` is empty: the function is pure, and `effects_declared: false` says the compiler computed that from the body. |
| `declaration` | The bytes of the function in `src/main.sr`. Positions are byte offsets. |
| `meta` | Whether the answer was cut (`truncated`), how to get the rest (`continuation`), and the `snapshot` it was computed from. |

`effects.status` is `unknown` for a function in a module that has errors, and for a few other cases that [04 §11.03.08](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.08-schema-symbol-inspect.md) lists. An unknown set is never reported as empty.

## The protocol

The transport is JSON-RPC 2.0 over standard input and output: `struck --stdio` reads one JSON object per line, answers with one JSON object per line, and takes the working directory as the project root. A client's first request is `sai.initialize`:

```sh
struck --stdio
{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.45.0"]}}
```

The compiler answers with the version it picked, its own version, the operations it serves and the budgets it allows:

```json
{"jsonrpc":"2.0","id":1,"result":{
  "schema_version":"1.45.0",
  "compiler_version":"0.4.0",
  "methods":["sai.initialize","symbol.resolve","symbol.inspect","type.inspect","layout.inspect",
             "code.check","code.explain","code.fix","code.format","refactor.rename", … ,"signature.change"],
  "limits":{"default_output_budget":{"max_bytes":262144,"max_items":200},
            "maximum_output_budget":{"max_bytes":4194304,"max_items":2000}},
  "meta":{"truncated":false,"continuation":null,"snapshot":"e2f5a2e98f675639703b48904f592a84"}}}
```

The rules every request follows:

| Rule | Why |
| --- | --- |
| `params` is an object of named fields. | A position in a list has no name to check. |
| A required field that is missing is an error. | No operation fills in a default behind your back. |
| A field the operation doesn't know is an error. | A misspelled option is not silently ignored. |
| A client sends an optional field only if the version it negotiated has it. | The compiler can be older than the client. |
| A client ignores fields in an answer that it doesn't know. | The compiler can be newer than the client. |

`sai.initialize` may also carry `client` (a name and version, for the compiler's own logs) and `project_root`. When `project_root` is left out, the session's root is the working directory of `struck --stdio`.

## Sessions and snapshots

A session is one run of `struck --stdio`: it has one project root, set at the start. Every request is about that project.

The files can change while the session runs: you edit, or `code.fix` writes. So that a client can tell which state an answer is about, every result carries a `snapshot`, a hash of the sources on disk, any overlays, and the compiler's version. Two answers with the same snapshot were computed from the same project.

A client that is about to act on an answer can pass `expected_snapshot` in the next request. If the project has changed since, the request fails instead of answering about a different project:

```json
{"jsonrpc":"2.0","id":6,"method":"code.check","params":{"expected_snapshot":"abc"}}
```

```json
{"jsonrpc":"2.0","id":6,"error":{"code":-32000,"message":"SAI operation failed",
  "data":{"sai_code":"snapshot.mismatch",
          "details":{"expected":"abc","current":"e2f5a2e98f675639703b48904f592a84"}}}}
```

An edit to a file moves the snapshot. A `code.fix` or `refactor.rename` result gives the snapshot of the project after its own edits, so the next request can name it.

### Overlays

`code.check` accepts `sources`: files given as text instead of read from disk. An editor sends the text in its open buffer this way, so the diagnostics are about what you typed and not about what you saved. An overlay replaces the file of the same path for that one request and is never written. Asking about a program that doesn't exist on disk:

```json
{"jsonrpc":"2.0","id":6,"method":"code.check","params":{"sources":[{"path":"src/main.sr","source":"let main() { let x: i32 = \"a\"; }\n"}]}}
```

```json
[{"code":"T0002","severity":"error","message":"expression context expected `i32`, found `str`",
  "rule":"type.mismatch","primary":{"path":"src/main.sr","start_byte":26,"end_byte":29},
  "related":[],"repairs":[]}, …]
```

That list is the `diagnostics` of the result. It also holds a second diagnostic, R0005, because the test file in `tests/` calls `totalPages`, which the overlay doesn't declare.

## Budgets and continuations

An answer about a large project can be large. Two limits keep it bounded: `max_bytes` for the whole result and `max_items` for the entries of its top-level lists. `sai.initialize` reports the defaults and the maximum. A request may lower either with `output_budget`, and the compiler never raises it.

When a list is cut, `meta.truncated` is `true` and `meta.continuation` is an opaque token. Asking for at most two safety facts of `shelf`:

```json
{"jsonrpc":"2.0","id":2,"method":"code.check","params":{"output_budget":{"max_items":2}}}
```

```json
{"jsonrpc":"2.0","id":2,"result":{"diagnostics":[],"safety_facts":[ … 2 items … ],
  "extern_items":[],"checked_files":[],
  "meta":{"truncated":true,"continuation":"7b226d6574686f64223a22…","snapshot":"e2f5…"}}}
```

To get the rest, repeat the same method and parameters and add the token:

```json
{"jsonrpc":"2.0","id":3,"method":"code.check","params":{"output_budget":{"max_items":200},"continuation":"7b226d6574686f64223a22…"}}
```

The answer has the remaining 44 items and `"truncated":false`. Three rules hold:

1. **A continuation belongs to its snapshot.** If a file changed in between, the token is stale and the request fails with `continuation.stale`, whose `details.snapshot` is the current snapshot. Ask the question again from the start.
2. **The order of the pieces is fixed.** When `code.check` has to cut, it keeps `diagnostics` first, then `safety_facts`, `extern_items` and `checked_files`. What matters most is never the part that is dropped.
3. **A budget too small to hold anything is refused.** `{"max_bytes":10}` fails with `-32602` and the message `output budget is too small to hold the result metadata`, not with an answer that can't advance.

## Errors

A request can fail in four ways, and they look different on purpose:

| Failure | `error.code` | When |
| --- | --- | --- |
| Not JSON | `-32700` | The line is not valid JSON. The `id` is `null`. |
| Not a known method | `-32601` | The method name is not an operation. |
| Invalid parameters | `-32602` | A field is missing, unknown or the wrong type. `data.message` says which. |
| The operation failed | `-32000` | The request was fine, but the answer is an error. `data.sai_code` says which. |

An unknown field:

```json
{"jsonrpc":"2.0","id":3,"error":{"code":-32602,"message":"Invalid params",
  "data":{"message":"unknown field `colour`, expected one of `module`, `name`, `output_budget`, `continuation`, `expected_snapshot`"}}}
```

A name that doesn't exist:

```json
{"jsonrpc":"2.0","id":4,"error":{"code":-32000,"message":"SAI operation failed",
  "data":{"sai_code":"symbol.not_found","details":{"module":"main","name":"nothing"}}}}
```

Code the client can branch on is `data.sai_code`, a stable namespaced name such as `symbol.not_found`, `snapshot.mismatch`, `continuation.stale`, `rename.collision` or `sai.unsupported_version`. `details` has fields that depend on the code. The list is in [04 §11.03.04](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.04-errors.md).

A mistake in your source is not an error of the request. `code.check` of a broken program is a successful answer whose `diagnostics` list the mistakes: the question was answered. The same holds for `code.explain` of a real code. Only `code.explain` of a code that isn't in the catalog fails, with `diagnostic.not_found`.

## Schemas and versions

The schema is versioned with semver: `1.45.0` is major 1, minor 45. A client names the versions it can speak, and `sai.initialize` picks the highest one both sides know. If there is none, the answer is `sai.unsupported_version` and lists what the compiler serves.

| A change | Version | Allowed within a major version? |
| --- | --- | --- |
| A new operation | minor | Yes. |
| A new optional request field | minor | Yes. |
| A new field in an answer | minor | Yes: a client ignores fields it doesn't know. |
| A required field added, a field removed, or a field's meaning changed | major | No. A client sees it as a new major version. |

So write a client to read the fields it needs and ignore the rest, and send an optional field only when the version it negotiated has it. [04 §11.03.13](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.13-changelog.md) is the history: which version added which operation, field or code.

## How the commands and the language server use it

The `struck` commands and the language server are clients. They call the same operations in the same process, and nothing in them knows more than SAI says. `struck --stdio` and `struck --lsp` are two ways to reach the operations from outside.

| You do | The client | Calls |
| --- | --- | --- |
| `struck check` | the command | `code.check` |
| `struck fmt`, `struck fix` | the command | `code.format`, `code.fix` |
| `struck explain O0001` | the command | `code.explain` |
| `struck api diff` | the command | `change.analyze` |
| Rest the pointer on a name | the language server | `symbol.at` |
| Type a `.` and see names | the language server | `scope.names` |
| Rename a function | the language server | `refactor.rename` with `dry_run` |
| See a type after a `let` | the language server | `hints.list` |
| Ask a coding agent to fix a build | an agent over `struck --stdio` | `code.check`, then `code.fix` |

Appendix A has the command for each operation. An agent follows the same loop as you: check, read the diagnostics with their repairs, apply what is proven, and ask `symbol.inspect` about the rest.

## Writing your own client

A client has three steps: start `struck --stdio`, send `sai.initialize`, then send questions, one line each. This script asks what `totalPages` does with its argument and whether it has effects. Run it from the project folder, so that the folder is the project root:

```python
import json
import subprocess

server = subprocess.Popen(
    ["struck", "--stdio"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
)


def call(id, method, params):
    request = {"jsonrpc": "2.0", "id": id, "method": method, "params": params}
    server.stdin.write(json.dumps(request) + "\n")
    server.stdin.flush()
    return json.loads(server.stdout.readline())


hello = call(1, "sai.initialize", {"supported_schema_versions": ["1.45.0"]})
print("schema", hello["result"]["schema_version"])

answer = call(2, "symbol.inspect", {
    "symbol": {"module": "main", "name": "totalPages", "kind": "function"},
})
info = answer["result"]
print("effects:", info["effects"]["names"] or "none")
for parameter in info["ownership"]["parameters"]:
    print("parameter", parameter["name"], "is", parameter["mode"])

server.stdin.close()
server.wait()
```

It prints:

```text
schema 1.45.0
effects: none
parameter books is shared_borrow
```

To make it robust:

1. **Check for `error`.** An answer has `result` or `error`, never both. Read `error["data"]["sai_code"]` and branch on it.
2. **Keep `meta.snapshot`.** Pass it as `expected_snapshot` before you apply an edit, so you never edit a state you did not read.
3. **Follow continuations.** While `meta.truncated` is true, repeat the request with `meta.continuation`.
4. **Ignore what you don't know.** Read the fields you need and leave the others.
5. **Use `struck explain` for the diagnostics.** A diagnostic's `rule` names the rule, and `code.explain` gives its cause and repairs.

## See also

- [04 §11.03 Semantic analysis and the agent interface](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md): the protocol, the schemas and the version history.
- [05 §13.06 Struck Agent Interface (SAI)](../design/05-tooling/13.06-struck-agent-interface-sai.md): what SAI is for.
- [04 §11.01 Compiler pipeline](../design/04-compiler/11.01-compiler-pipeline/index.md): the stages and the queries.
- Appendix A: the commands, and the operation behind each.
