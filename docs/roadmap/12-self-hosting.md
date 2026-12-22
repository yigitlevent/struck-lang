# Self-hosting

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-366"></a>366 | A faster native build of the compiler | — | `struck build --root compiler --mode release` takes 74 s on 24 threads, with `clang` already on several parts of the module at once (04 §11.02.01 "Compiling in parts"). A check of the same project is 19 s of it. Cut it to at most 60 s: time each part of a build first, then remove what a build does beyond one check, and then the largest part left. | 2–3 days | Medium | None | Each change to the compiler waits minutes before it can be built and tested. |
