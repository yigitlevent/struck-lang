# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-277"></a>277 | M0007 for a method in a layer left out | — | A method declared in a later layer on a type of an earlier one gives T0006, not M0007: with `"stl": ["core", "alloc", "collections"]`, `let mut random = Random.fromEntropy();` reports "type `core:Random` has no qualified variant or method `fromEntropy`" (02 §08.02.01: a name of a layer left out is M0007, naming the layer to add). `LAYERS` in `src/project/known.rs` keys types only; it needs `Type.method` keys for such methods, and the T0006 at a prelude member of a disabled layer becomes M0007. The same holds for `u8.read` and the other `collections` methods on integer types. | 2–3 hours | Low | Low | The error says what to add to `struck.json` instead of claiming the method doesn't exist. |
