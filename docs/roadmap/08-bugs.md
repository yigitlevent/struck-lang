# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-241"></a>241 | A `Fn(str)` value doesn't satisfy a `Fn(View<str>)` bound | — | `let main(): usize { let names: Vec<str> = Vec.from(["ab"]); let c = Slice.map(names, String.len); return c[0]; }` is T0037 “`Fn(str) -> usize` does not satisfy the bound `F: Fn(View<str>) -> usize` of `map`”. 02 §06.01.07 rule 4 says `View<str>` and `str` name the same type, so the bound holds. The checker keeps `View<str>` as a reference to `str` when it substitutes `T = str` into `View<T>`, and compares it with the bare `str` of `String.len`'s parameter; the substitution should give `str`, as it gives `Slice<T>` for `View<Slice<T>>`. | 0.5–1 day | Low | Medium | `names \|> Slice.map(String.len)`, the plain way to take lengths, checks. |
