# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-249"></a>249 | Formatter: a long chain of a binary operator is never broken | — | `return (0u32.wrappingSub(n & 1) & 0x1DB7_1064) ^ (0u32.wrappingSub(n >> 1 & 1) & 0x3B6E_20C8) ^ …;` (`stl/src/core/core.sr`, the CRC-32 table step) stays on one line past 100 columns, because 06 §15.15.01 lets the width break only bodies, record literals, `match` arms, pipelines and `?:` chains. Fix: add a binary chain to those forms, with the rules of 06 §15.15.03 "Pipelines and `?:`". A chain that doesn't fit breaks before each operator at its loosest precedence, indented once; after `=` or `return` its first operand also starts a line. Then re-format `stl/`. Format goldens pin it. | 1–2 h | Medium | Low | Long arithmetic and bit expressions read as one unbroken line in the standard library and in user code. |
