# Bugs

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-282"></a>282 | A predicate over a sequence of sub-slices | — | `Slice.chunks(v, 1) \|> Sequence.find((run) => Slice.len(run) == 1)` gives T0037 (`closure(View<Slice<i32>>) -> bool` does not satisfy `F: Fn(Slice<i32>) -> bool`), then T0003 and T0002; `Sequence.filter` and a written `(run: Slice<i32>)` do the same, and so do `windows` and `groupBy`. A predicate gets a view of `T` (03 §09.04.03), and a view of a `Slice<T>` is the `Slice<T>` itself (`typecheck::generics::view_of`), but the element type in the declared `Sequence<Slice<T>>` stays the unsized `Slice` while the closure's parameter is the view. Make the two agree, and add a conformance fixture with `find` and `filter` over `chunks`. A `for` loop over the same sequence is accepted. | 1 day | Medium | Medium | A chain over sub-slices can't filter or search them. |
