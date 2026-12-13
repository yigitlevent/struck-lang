# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-245"></a>245 | Large `Array.filled` and `Vec.from` unroll in lowering | — | `let b: Array<u8, 4096> = Array.filled(0u8); let v = Vec.from(b);` lowers to 4,096 stores and 4,096 `push` calls (`array_call` and `vec_from_array` in `src/lower/collections.rs`), about 2.5 MB of LLVM text; `struck build --mode release` then spends minutes in clang -O2. Both should lower to a loop past a small length (or a `memset` and one copy into a buffer of the right capacity). The program it builds is correct (04 §11.02); only build time grows with the length. | 1 day | Low | Medium | A buffer of a few kilobytes makes a release build take minutes. |
