# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-241"></a>241 | Messages print a view or a read parameter's type with `&` | — | Three FFI messages write `&` before the type (`src/ffi/checkers.rs`, the B0001 "requires a deterministic C layout" and "must point at a `@repr(C)` record" messages and "cannot cross the C ABI"), a form no Struck program can write (02 §06.01.06 rule 6, P0001). The user sees it: `extern "C" { import let bad(v: Vec2): i32; }` with `type Vec2 = { x: i32; y: i32; }` is B0001 "parameter `&Vec2` requires a deterministic C layout" (`ffi-invalid-by-value-record-parameter`, `ffi-invalid-record-without-repr-c`). `layout::type_name` also prints `&T`: check each caller whose text reaches a message. `display_type` already prints a view as `View<T>` or `ViewMut<T>` (02 §06.01.07). Print a read or `mut` parameter as its written type with its mode (`v: Vec2`, `mut v: Vec2`). Test: a `rejects_…` in `src/ffi/tests.rs` that pins the B0001 message as "parameter `v: Vec2` …", then re-pin the conformance messages it moves. | 1 day | Low | Medium | A message names a type the way the program writes it, so the user can find it in their code. |
