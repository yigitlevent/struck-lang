# Performance

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-16"></a>16 | Vector types and alignment controls | — | Explicit vector types and alignment controls. | 1–2 weeks | High | Medium | Hand-written SIMD where auto-vectorization fails. |
| <a id="row-15"></a>15 | Deterministic parallel reductions | — | Validate reductions against the specified tree, independent of the worker count (03 §10.02). | 3–5 days | Medium | Medium | Results must not change with the machine. |
| <a id="row-17"></a>17 | Auto-vectorization and reports | [16](#row-16) | Automatic vectorization, with vectorization and dispatch reports in `struck inspect performance`. | 2 weeks | High | Medium | Programmers see why a loop didn't vectorize. |
