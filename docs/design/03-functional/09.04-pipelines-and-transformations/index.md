# §09.04 Pipelines and transformations

[03 Functional](../index.md) · [Design documents](../../00-intro.md)

The `|>` operator chains calls, and pipeline and transformation semantics are **hybrid**: eager by default, laziness opt-in through one named type, `Sequence<T>`. This section is the home of pipeline fusion.

```struck-sketch
let result = players
  |> Vec.filter(isAlive)
  |> Vec.map(calculateScore)
  |> Vec.sum();
```

The language guarantees allocation-free execution only for the guaranteed fusion cases, not for every pipeline. Its semantics and API make materialization visible (every step's return type is a collection), and `Sequence<T>` is the documented escape hatch for one-pass processing.

## Pages

1. [The pipeline operator](./09.04.01-the-pipeline-operator.md): what `|>` desugars to, the `$` slot and reference stages.
2. [Eager pipelines and guaranteed fusion](./09.04.02-eager-pipelines-and-guaranteed-fusion.md): the three conditions under which a chain always runs as one pass, and what the checker and interpreter do.
3. [The operations](./09.04.03-the-operations.md): the `Slice.*`, `Vec.*` and `Sequence.*` steps and consumers, and the order of a float `sum`.
4. [`Sequence<T>`: opt-in laziness](./09.04.04-sequence-t-opt-in-laziness.md): one-pass evaluation by construction, its borrow rules, and why the design is hybrid.

## See also

- [§09.03 Pure functions and effects](../09.03-pure-functions-and-effects/index.md): the effects fusion depends on.
- [02 §07.06 Standard collection API](../../02-memory/07.06-standard-collection-api/index.md): the signatures.
- [11.2 Backend strategy](../../04-compiler/11.02-backend-strategy/index.md): how a fused chain is compiled.
