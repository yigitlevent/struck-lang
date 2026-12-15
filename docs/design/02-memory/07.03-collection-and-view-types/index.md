# §07.03 Collection and view types

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

The standard abstractions for collections and views. Owning containers (`Array`, `Vec`, `String`, `Box`, `Table`) take an allocator parameter with a default ([§06.03](../06.03-allocation.md)); views (`str`, `Slice`, `Row`, `RowMut`, `Sequence`) hold a loan and never own their elements. Every operation takes its container as a read, `mut` or `move` parameter, so the borrow checker keeps views valid.

```struck
let total(xs: Slice<i32>): i32 {
  let mut sum = 0;
  for (let x in xs) { sum = sum + x; }
  return sum;
}
```

## Pages

1. [The standard types](./07.03.01-the-standard-types.md): the collection and view types, the types with no size of their own and the coercions.
2. [Indexing](./07.03.02-indexing.md): `usize` indexes, sub-slices, bounds checks and text ranges.
3. [Operations and callbacks](./07.03.03-operations-and-callbacks.md): how operations take their container, and call-scoped views in callbacks.
4. [References in containers](./07.03.04-references-in-containers.md): containers that hold borrows, and what the checker tracks.
5. [Maps and heterogeneous collections](./07.03.05-maps-and-heterogeneous-collections.md): the maps and sets, their iteration order and seeds, and what `Vec<Shape>` costs.
6. [Queues and bit sets](./07.03.06-queues-and-bit-sets.md): `Deque`, `PriorityQueue`, `BitSet` and `Reverse`.

## See also

- [§07.02 Column and row access](../07.02-column-and-row-access/index.md)
- [§07.06 Standard collection API](../07.06-standard-collection-api/index.md): every operation's signature
