# Self-hosting

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-366"></a>366 | A faster native build of the compiler | — | `struck build --root compiler --mode release` takes 201 s: about 78 s checking (28 s of it analysis; the rest loads the project more than once and goes through a SAI session and snapshot that a build doesn't need), about 31 s lowering, IR passes and LLVM text, and about 91 s in one `clang -O2` process. Cut it to at most 60 s in `compiler/`: `clang` on several parts of the module at once, the check overhead removed from the build, then the largest part left. | 2–3 days | Medium | None | Each change to the compiler waits minutes before it can be built and tested. |
