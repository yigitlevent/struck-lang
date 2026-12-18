# Performance

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-16"></a>16 | Vector types and alignment controls | — | Explicit vector types and alignment controls. | 1–2 weeks | High | Medium | Hand-written SIMD where auto-vectorization fails. |
| <a id="row-15"></a>15 | Deterministic parallel reductions | — | Validate reductions against the specified tree, independent of the worker count (03 §10.02). | 3–5 days | Medium | Medium | Results must not change with the machine. |
| <a id="row-60"></a>60 | Guaranteed in-place updates | — | Consuming forms in the prelude (`Vec.with`, `String.with`); a consuming form on an owned value, a record update of an unused owned base, and a `match` rebuilding the same union compile in place, guaranteed. `symbol.inspect` reports `in_place` or the failed condition; a W-series warning for large copies. Needs a rule as exact as fusion's first. | 2–3 weeks | Very high | High | Functional code gets mutation's speed without asking for it. |
| <a id="row-17"></a>17 | Auto-vectorization and reports | [16](#row-16) | Automatic vectorization, with vectorization and dispatch reports in `struck inspect performance`. | 2 weeks | High | Medium | Programmers see why a loop didn't vectorize. |
