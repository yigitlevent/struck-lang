# Learning Struck

This book teaches Struck step by step. Each chapter adds one idea, shows it in a small program, and ends with something to try.

## What Struck is

Struck is a compiled systems language. It gives you control over memory with no garbage collector, and the compiler proves at compile time that the program uses memory safely.

Five ideas shape the language. The book takes them in this order:

| Idea | In one sentence |
| --- | --- |
| Ownership | Every value has one owner, and a function says whether it reads, changes or takes each argument. |
| Tables | A `table` stores each field as its own column, which is how fast programs lay out data. |
| Pipelines | `\|>` chains steps such as `map` and `filter`, and the compiler turns the chain into one loop. |
| Effects | A function's signature says what it may do: allocate, panic, do IO. |
| The compiler answers | The compiler tells you, your editor and a coding agent what it knows about the program, through one interface called SAI. |

## A first look

You don't need to understand this program now. By the end of chapter 6 you will know every word in it.

```struck-types
type Entry = { name: String; score: i32; }
```

```struck
// Reads the list. The caller keeps it.
let best(entries: Slice<Entry>): i32 {
  let mut top = 0;
  for (let entry in entries) {
    if (entry.score > top) { top = entry.score; }
  }
  return top;
}

// Changes the list and takes the entry.
@effects(alloc)
let record(mut entries: Vec<Entry>, move entry: Entry) {
  Vec.push(mut entries, move entry);
}

@effects(alloc, io)
let main() {
  let mut entries: Vec<Entry> = Vec.new();
  let ada = Entry { name: String.from("Ada"); score: 12 };
  record(mut entries, move ada);
  record(mut entries, Entry { name: String.from("Grace"); score: 31 });
  let top = best(entries);
  let line = "best score: {top}";
  print(line);
}
```

It prints `best score: 31`. Three things to notice:

1. **The call shows what happens to each argument.** `record(mut entries, move ada)` changes `entries` and takes `ada`. `best(entries)` has no mark, so it only reads.
2. **Types and code live in separate files.** The first block is `types/main.srd`, and the second is `src/main.sr`.
3. **`@effects` states what a function may do.** `record` allocates, and `main` also prints.

## Why the compiler answers questions

Struck infers a lot so that you write little. The program above never says how long `best` borrows the list, or which arguments a result views. The compiler works those out.

So the text of a program doesn't hold everything that is true about it, and you need a way to ask. That way is SAI, the Struck Agent Interface: a set of questions the compiler answers.

| You ask | SAI answers |
| --- | --- |
| What is this name? | Its type, its mode, its effects, and what it views. |
| What is wrong? | Every diagnostic, each with its rule and a repair when one is proven. |
| How is this type stored? | Its size and the place of each field or column. |
| Rename this, format this, fix this | The edits, checked by the compiler. |

Everything goes through it: the `struck` commands, your editor's hover and a coding agent get the same answers from the same place. No tool guesses from the text. That is why much of the work on Struck goes into SAI, and why every feature in this book comes with a way to ask the compiler about it.

Most chapters have a section named "Ask the compiler" that shows the question for that chapter's idea. Chapter 15 shows how to use SAI in daily work, and appendix B explains how it works inside.

## Who this book is for

You have written programs in some language, and you know what a function, a loop and a variable are. You don't need to know Rust, C or anything about memory management. Where Struck does something the way Rust or C does, a short note says so, and you can skip it.

## What you need

| You need | Why |
| --- | --- |
| The `struck` command | It creates, checks, builds and runs projects. Install it from the repository with `./scripts/install.sh`. |
| `clang` on your `PATH` | `struck build` uses it to produce the program. |
| A text editor | `editors/vscode/` adds highlighting for `.sr` and `.srd` files. |

To see that it works:

```sh
struck init hello
cd hello
struck check
```

`struck check` prints `no errors`.

## How the book is organized

The book has four parts. Read the chapters in order: each one uses what the earlier ones taught.

| Part | Chapters | After it you can |
| --- | --- | --- |
| I. Basics | 1 to 4 | Write a small program with your own types and functions. |
| II. Memory | 5 to 8 | Say who owns each value, and store data in lists and tables. |
| III. Abstraction | 9 to 12 | Write pipelines, handle errors and write code for many types. |
| IV. Real programs | 13 to 18 | Split a program into modules, test it, use the compiler as a tool, run it on threads and call C. |

## Contents

Each chapter is one file in this folder, named as shown.

### Part I — Basics

1. **A first project** (`01-a-first-project.md`)
   - What `struck init` writes
   - `struck check`, `struck build` and `struck run`
   - `main`, `print` and text with `{parts}`
   - Reading a diagnostic and `struck explain`
   - Ask the compiler: hover in the editor
2. **Values and bindings** (`02-values-and-bindings.md`)
   - Numbers, `bool` and text
   - `let` and `let mut`
   - What the compiler infers and what you state
   - `if`, `while` and `for`
3. **Functions** (`03-functions.md`)
   - Parameters and results
   - Blocks and expressions that give a value
   - Lambdas
   - Signatures in `types/*.srd`, bodies in `src/*.sr`
4. **Your own types** (`04-your-own-types.md`)
   - Records
   - Unions and their variants
   - `match` and patterns
   - Tuples
   - Methods with `impl` and `this`

### Part II — Memory

5. **Ownership** (`05-ownership.md`)
   - One owner for every value
   - The three modes: read, `mut` and `move`
   - Marks at a call
   - `Copy` and `clone`
   - Use after a move (O0001)
6. **Borrows and views** (`06-borrows-and-views.md`)
   - Lending an argument for a call
   - Many readers or one writer (O0004)
   - The four view types: `str`, `Slice<T>`, `Row<T>` and `View<T>`
   - A function that returns a part of its argument
   - A `let` that views and a `let` that moves
   - Ask the compiler: what a result views, and whether a `let` views or moves
7. **Lists and text** (`07-lists-and-text.md`)
   - `Vec<T>` and `Slice<T>`
   - `String` and `str`
   - Indexing and sub-slices
   - Allocation and `Box<T>`
   - When a value is destroyed, and `drop`
8. **Tables** (`08-tables.md`)
   - Why columns: structure of arrays
   - Declaring a `table`
   - Reading and writing a column
   - Rows: `Row<T>` and `RowMut<T>`
   - When a record in a list is the better choice
   - Ask the compiler: `struck inspect layout`

### Part III — Abstraction

9. **Pipelines** (`09-pipelines.md`)
   - `|>` and the steps: `map`, `filter`, `sum`
   - Function values and closures
   - What a closure captures
   - Fusion: a chain that runs as one loop
   - Ask the compiler: whether a chain fused
10. **Effects** (`10-effects.md`)
    - What an effect is: `alloc`, `panic`, `io` and the others
    - `@effects` on a signature
    - Pure functions and what they allow
    - Effects of a callback
    - Ask the compiler: the effects of a function, and the call that causes each
11. **Errors** (`11-errors.md`)
    - `Option` and `Result`
    - `try`
    - Your own error type
    - Panics, and when to use one
12. **Traits and generics** (`12-traits-and-generics.md`)
    - A generic function
    - Traits and `impl`
    - Bounds
    - Operators: `Add`, `Eq`, `Ord`
    - `dyn` for a choice made at run time

### Part IV — Real programs

13. **Modules and packages** (`13-modules-and-packages.md`)
    - One module per file
    - Visibility and `import`
    - The manifest, `struck.json`
    - Dependencies and the lock file
14. **Tests** (`14-tests.md`)
    - `test` blocks and `assert`
    - `struck test`
    - Tests that `struck check` runs
    - Testing a function that has effects
15. **The compiler as a tool** (`15-the-compiler-as-a-tool.md`)
    - What SAI is: one interface, with the commands, the editor and agents as its users
    - Inspecting a symbol: type, ownership, effects
    - Diagnostics as data: `struck check --json`
    - Edits the compiler proves: `struck fix`, `struck fmt` and rename
    - `struck api diff`: what a change does to the people who use your code
    - Working with a coding agent: `AGENTS.md` and `struck --stdio`
    - Where the details are: appendix B
16. **Shared ownership and threads** (`16-shared-ownership-and-threads.md`)
    - `Rc` and `Arc`
    - `Send` and `Sync`
    - Threads
    - Parallel loops over a table
17. **Calling C** (`17-calling-c.md`)
    - `extern` declarations
    - `@repr(C)` and layout
    - Raw pointers and `unsafe`
    - Linking a C file in `struck build`
18. **A complete program** (`18-a-complete-program.md`)
    - Planning the types first
    - Building it step by step
    - Measuring it and making it faster
    - Where to go next

### Appendices

- **A. The `struck` commands** (`a-commands.md`): every command with one example and the SAI operation behind it.
- **B. How SAI works** (`b-how-sai-works.md`): what the interface is and what happens inside it.
  - What SAI does: the full list of operations, grouped as inspect, check, change and editor queries
  - The compiler's model: what the stages learn about a program, and how SAI reads it
  - A request from start to end: one `symbol.inspect`, from the JSON sent to the JSON returned
  - The protocol: JSON-RPC over `struck --stdio`, and `sai.initialize`
  - Sessions and snapshots: how answers stay consistent while files change
  - Budgets and continuations: why an answer has a size limit, and how to get the rest
  - Errors: what a failed request returns
  - Schemas and versions: what may change between versions and what may not
  - How the `struck` commands and the language server use it
  - Writing your own client: a small script that asks one question
- **C. Diagnostics you will meet** (`c-diagnostics.md`): the common codes, what each one means and the usual repair.
- **D. For Rust programmers** (`d-for-rust-programmers.md`): what is the same, what is different and why.
- **E. For C programmers** (`e-for-c-programmers.md`): the same, from C.
- **F. Glossary** (`f-glossary.md`): every term of the book in one sentence.

## How to read a chapter

- **Type the examples yourself.** Every example is a complete program that `struck check` accepts, unless the text says it is rejected.
- **Read the errors.** Some examples are wrong on purpose. The chapter shows the diagnostic's code, such as O0001, and `struck explain O0001` prints its rule.
- **Ask the compiler.** An "Ask the compiler" section gives a question to run on your own code.
- **Do the exercise at the end.** It takes about ten minutes and uses only what the chapter taught.

The book teaches. The design documents in `docs/design/` are the reference: each chapter ends with links to the pages that give the full rules.
