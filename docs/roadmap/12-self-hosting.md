# Self-hosting

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-338"></a>338 | No Rust left | [352](06-targets.md#row-352), [353](06-targets.md#row-353) | The Linux ARM64, Windows x86-64 and macOS ARM64 releases are built from `compiler/` too, each after the same byte check, and Intel macOS releases stop. The test runners, the fuzzer and `tests/all/` (about 5,000 lines) move to `compiler/tests/`, checked against the Rust runners on every fixture. Then `Cargo.toml` and `src/` are deleted, and release-please versions `compiler/` as the `struck` component. | 3–4 weeks | High | Low | One compiler to maintain, and the same language on every target. |
| <a id="row-366"></a>366 | A faster native build of the compiler | [338](#row-338) | `struck build --root compiler --mode release` takes 201 s: about 78 s checking (28 s of it analysis; the rest loads the project more than once and goes through a SAI session and snapshot that a build doesn't need), about 31 s lowering, IR passes and LLVM text, and about 91 s in one `clang -O2` process. Cut it to at most 60 s in `compiler/`: `clang` on several parts of the module at once, the check overhead removed from the build, then the largest part left. | 2–3 days | Medium | None | Each change to the compiler waits minutes before it can be built and tested. |
