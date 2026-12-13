# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-268"></a>268 | No test checks the docs' examples | — | Every row before this one was found by hand. Fix: `tests/docs.rs` checks every `struck` block of `docs/learn/` and `docs/design/` with its `struck-types` and `struck-tests` blocks, and compares the codes and lines it gives with the `// XNNNN` comments. A block that needs context names it (an info string such as `struck uses=Vec2`) or is tagged as an illustration (`struck-sketch`) and skipped. | 1 day | Medium | Medium | Without the test the pages drift again with the next change. |
