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
| Effects | The compiler works out what each function may do (allocate, panic, do IO) and checks it where a signature states it. |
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
let record(mut entries: Vec<Entry>, move entry: Entry) {
  Vec.push(mut entries, move entry);
}

let main() {
  let mut entries: Vec<Entry> = Vec.new();
  let ada = Entry { name: String.from("Ada"); score: 12 };
  record(mut entries, move ada);
  record(mut entries, Entry { name: String.from("Grace"); score: 31 });
  let top = best(entries);
  print("best score: {top}");
}
```

It prints `best score: 31`. Three things to notice:

1. **The call shows what happens to each argument.** `record(mut entries, move ada)` changes `entries` and takes `ada`. `best(entries)` has no mark, so it only reads.
2. **Types and code live in separate files.** The first block is `types/main.srd`, and the second is `src/main.sr`.
3. **The compiler infers effects.** `record` allocates, and `main` also prints; neither says so, and SAI reports it.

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

The sidebar lists every chapter. Start with [chapter 1, A first project](01-a-first-project.md). Six appendices follow the chapters: the [`struck` commands](a-commands.md), [how SAI works](b-how-sai-works.md), [the diagnostics you will meet](c-diagnostics.md), notes [for Rust programmers](d-for-rust-programmers.md) and [for C programmers](e-for-c-programmers.md), and a [glossary](f-glossary.md).

## How to read a chapter

- **Type the examples yourself.** Every example is a complete program that `struck check` accepts, unless the text says it is rejected.
- **Read the errors.** Some examples are wrong on purpose. The chapter shows the diagnostic's code, such as O0001, and `struck explain O0001` prints its rule.
- **Ask the compiler.** An "Ask the compiler" section gives a question to run on your own code.
- **Do the exercise at the end.** It takes about ten minutes and uses only what the chapter taught.

The book teaches. The design documents in `docs/design/` are the reference: each chapter ends with links to the pages that give the full rules.
