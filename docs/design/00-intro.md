# Struck design documents

Struck is a compiled systems programming language in which ownership, functional transformations and data-oriented storage form one programming model. These pages are its reference: the code follows them.

## The language in brief

```struck-types
table Player {
  id: u32;
  health: f32;
}
```

```struck
let isAlive(h: f32): bool { return h > 0.0; }

// Borrows the table, reads one column, and runs as one fused loop with no allocation.
let totalHealth(players: Table<Player>): f32 {
  return players.health
    |> Slice.filter(isAlive)
    |> Vec.map((h: f32) => { return h; })
    |> Vec.sum();
}
```

| Idea | What it means | Where |
| --- | --- | --- |
| Ownership | Every value has one owner. A parameter states whether it reads, writes or takes its argument, the checker proves every use at compile time, and there is no garbage collector. | [§06.01](./02-memory/06.01-ownership-and-borrowing/index.md) |
| Tables | A `table` stores each field as its own column (structure of arrays). It is the main collection. | [§07.01](./02-memory/07.01-soa-first-collections.md) |
| Pipelines | `\|>` chains `map`, `filter` and the other steps. A chain that meets the fusion rule runs as one loop and allocates nothing. | [§09.04](./03-functional/09.04-pipelines-and-transformations/index.md) |
| Effects | A signature states what a function may do: allocate, panic, do IO, change state, block, or use unsafe code. | [§09.03](./03-functional/09.03-pure-functions-and-effects/index.md) |
| Schemas and code | `types/*.srd` files hold types and signatures. `src/*.sr` files hold the bodies. | [§15.12](./06-syntax/15.12-modules-visibility-and-imports.md) |
| Compiler as the source of truth | The compiler answers questions about a program through a versioned interface (SAI), for tools and coding agents. | [§11.03](./04-compiler/11.03-semantic-analysis-and-the-agent-interface/index.md) |

## The seven documents

| Document | Sections | What it holds |
| --- | --- | --- |
| [01 Design foundation](./01-foundation/index.md) | §01 to §05 | The goals, one line for every design decision, and the type system: algebraic data types, traits, generics. |
| [02 Memory, data and the standard library](./02-memory/index.md) | §06 to §08 | Ownership and borrowing, allocation, shared ownership, destruction, tables and the other collections, the collection API, the standard library's layers. |
| [03 Functional model and concurrency](./03-functional/index.md) | §09 to §10 | Function values, closures, effects, pipelines and fusion, errors and panics, `Send` and `Sync`, threads, parallel loops. |
| [04 Compiler, targets and FFI](./04-compiler/index.md) | §11 to §12 | The compiler's stages, the native backend and its typed IR, SAI and its schemas, optimizations, targets, and the C boundary. |
| [05 AI-native design and developer tooling](./05-tooling/index.md) | §13 to §14 | Diagnostics for machines, inspection, tests, and the `struck` command line with the language server. |
| [06 Syntax](./06-syntax/index.md) | §15 | Every form of the language by example, the formatter's rules, and the formal grammar. |
| [07 Performance validation](./07-validation/index.md) | §16 | The measurements that decide open performance questions, with their baselines and thresholds. |

## How to read a page

- A section has a number, such as §06.01. A section with several pages is a folder, and its pages have a third number, such as §06.01.04.
- Code cites a section as `02 §06.01`: the document's number, then the section's.
- Most pages have the same form: one sentence, an example, the rules, the diagnostics the rules give, and links to related pages.
- A concept is explained on one page. Other pages link to it.
