# Struck

Struck is a compiled systems programming language. It has no garbage collector, the compiler proves memory safety at compile time, and ownership, pipelines and table-shaped data form one programming model.

```struck
// Reads the list. The caller keeps it.
let best(entries: Slice<Entry>): i32 {
  let mut top = 0;
  for (let entry in entries) {
    if (entry.score > top) { top = entry.score; }
  }
  return top;
}
```

## Where to start

| If you want to | Read |
| --- | --- |
| Learn the language step by step | [Learning Struck](./learn/intro.md) |
| Look up how a feature works | [The design documents](./design/00-intro.md) |
| Read the compiler and the standard library | [The repository on GitHub](https://github.com/yigitlevent/struck-lang) |

## The design documents

The design documents are the language reference: the compiler follows them.

| Document | What it holds |
| --- | --- |
| [01 Design foundation](./design/01-foundation/index.md) | The goals, the design decisions, and the type system. |
| [02 Memory, data and the standard library](./design/02-memory/index.md) | Ownership and borrowing, allocation, destruction, tables and the other collections. |
| [03 Functional model and concurrency](./design/03-functional/index.md) | Function values, closures, effects, pipelines and fusion, errors, threads. |
| [04 Compiler, targets and FFI](./design/04-compiler/index.md) | The compiler's stages, the native backend, SAI, targets and the C boundary. |
| [05 AI-native design and developer tooling](./design/05-tooling/index.md) | Diagnostics, inspection, tests, the `struck` command line and the language server. |
| [06 Syntax](./design/06-syntax/index.md) | Every form of the language by example, the formatter, and the grammar. |
| [07 Performance validation](./design/07-validation/index.md) | The measurements that decide performance questions. |
