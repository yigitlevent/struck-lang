# Language

[Roadmap](00-index.md)

## Tables and layout

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-206"></a>206 | A record as bytes | — | Three parts. A record states a fixed layout. `bytes()` on it gives a `Slice<u8>` over its memory, and the compiler allows that only when every field is plain data (numbers and arrays of them, no pointer, no hidden padding). Each field's offset is a constant the program can name. The row decides whether `@repr(C)` (04 §12.05) is the layout attribute or a new one is needed. | 1 week | Medium | High | A record is handed to the GPU or written to a file as it is. Two surveyed projects have 13 and 14 such records, each with a derive and field offsets written by hand. |
| <a id="row-210"></a>210 | An array and a bit set keyed by a union | — | `EnumArray<E, T>` holds exactly one `T` for each variant of a union without payloads, so an index is never out of bounds and a literal can't miss a variant; the compiler provides the list of all variants. `EnumSet<E>` holds one bit per variant, in the smallest unsigned integer that fits; it is a different type from the growable `BitSet` of `usize` (02 §07.03.06). Settle the open questions of [draft §Enum-indexed arrays and bit sets](11-drafts.md#enum-indexed-arrays-and-bit-sets-row-210) (literal form, variants with codes, layout), then move the section into 02 §07.03. | 1 week | Medium | Medium | A table keyed by a union can't miss a variant. A surveyed project lists 50 kinds and 42 effects by hand and checks the lists with 3 assertions. |
| <a id="row-243"></a>243 | Test: a dependency's method lends the whole record | — | A conformance project of two packages: a loop over `fleet.ships` that calls a method of a dependency's type, which touches only another field, is refused with O0004, while the same method in the caller's own package is accepted (02 §06.01.08 "The whole record" rule 5). Field lists stop at the package boundary, but with no dependency loaded the rule has no test. | 1 day | Low | Low | The boundary that keeps a dependency's body from breaking its callers is checked. |

## Errors and panics

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-236"></a>236 | Abort cleanup | — | `@abort_cleanup` on a type registers a cleanup routine that the panic report hook runs before the process aborts. The routine may not allocate or block, and has its own restricted context. It never changes what ordinary destructors do and adds no unwinding. Design: [draft §Abort cleanup](11-drafts.md#abort-cleanup-row-236). | 1 week | High | Medium | A log buffer is flushed and a terminal mode restored even when the program panics; after a panic, `packages/terminal` leaves the shell in raw mode without it. |
