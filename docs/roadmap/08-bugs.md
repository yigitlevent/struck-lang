# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-247"></a>247 | A generic call typed by a read parameter gets a view | — | `read::<i32>(make())`, with `let read<T>(x: T): unit` and `let make<T: Zero>(): T`, gives T0037 "`View<i32>` does not satisfy the bound `T: Zero` of `make`": `read`'s parameter wants `&i32`, and the call that has no argument to fix its `T` takes that whole type instead of reading through it, as a literal does (02 §06.01.06, 06 §15.09). Fix: in the type checker's call inference, read a shared reference through when the expected type is the only source of a result that is a bare type parameter. | 1 day | Medium | Medium | A generic function that a call types from its context, such as `Math.pi()`, can't be passed to a parameter that reads its argument without a turbofish. |
| <a id="row-245"></a>245 | Large `Array.filled` and `Vec.from` unroll in lowering | — | `let b: Array<u8, 4096> = Array.filled(0u8); let v = Vec.from(b);` lowers to 4,096 stores and 4,096 `push` calls (`array_call` and `vec_from_array` in `src/lower/collections.rs`), about 2.5 MB of LLVM text; `struck build --mode release` then spends minutes in clang -O2. Both should lower to a loop past a small length (or a `memset` and one copy into a buffer of the right capacity). The program it builds is correct (04 §11.02); only build time grows with the length. | 1 day | Low | Medium | A buffer of a few kilobytes makes a release build take minutes. |
