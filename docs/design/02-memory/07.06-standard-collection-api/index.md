# §07.06 Standard collection API

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

These pages give the signatures the `alloc` and `collections` layers declare (and `core`'s byte order and `io`'s readers, writers and process), in `.srd` form, one page per type family. An operation that is not listed here does not exist.

```struck
let main(): i32 {
  let mut v: Vec<i32> = Vec.new();
  Vec.push(mut v, 1);
  Vec.push(mut v, 2);
  let doubled = Slice.map(v, (x: i32) => { return x * 2; });
  let mut text = String.from("ab");
  String.push(mut text, "c");
  let past = Vec.get(v, 5);
  return if (Option.isSome(past)) { 0 } else { doubled[1] };
}
```

## Conventions

1. Every function is called qualified (`Vec.push(mut v, x)`) and pipes.
2. A result that views an argument is inferred from the function's body ([§06.01.07](../06.01-ownership-and-borrowing/06.01.07-views.md)), as for any function.
3. `F: Fn(…)` parameters are call-scoped callbacks ([§07.03 "Callbacks"](../07.03-collection-and-view-types/index.md)).
4. Operations marked *aborts* abort when their stated condition fails ([03 §09.05](../../03-functional/09.05-error-handling-and-panic-model.md)).
5. An allocating operation also has a `try` form returning `Result<…, AllocError<V>>`, where `AllocError<V> = { pub value: V; }` gives back what could not be stored and the container is unchanged.
6. In the tables, the Effects column names `alloc` for an operation that allocates, and "`drop` effects" for one that destroys elements it is given: it has the effects of their `drop` at the call. "none" means neither.

## Pages

1. [Memory types](./07.06.01-memory-types.md): the private `RawBuffer`, `RawTable` and `RawHandles`, and the fields of `Vec`, `String` and `Table`.
2. [Allocators and `Box`](./07.06.02-allocators-and-box.md): `Allocator`, `Global`, `Arena`, `AllocError` and the `Box` constructors.
3. [`Vec` and `Array`](./07.06.03-vec-and-array.md): the `Vec` operations, `Array` and indexing.
4. [`Slice` and `Sequence`](./07.06.04-slice-and-sequence.md): slice access, splitting and the sequence creators.
5. [`String`, `str` and `Show`](./07.06.05-string-str-and-show.md): text operations, the `Show` trait and string literals with parts.
6. [`Table`](./07.06.06-table.md): the table operations, handles and union tables.
7. [Transformations](./07.06.07-transformations.md): `map`, `filter`, `zip` and the other eager steps, for `Slice` and `Vec`.
8. [Bytes and encodings](./07.06.08-bytes-and-encodings.md): hex, Base64 and Base32, and integers read and written in a byte order.
9. [Readers and writers](./07.06.09-readers-and-writers.md): the `Reader` and `Writer` traits, `ByteReader` and the buffered adapters.
10. [Process and environment](./07.06.10-process-and-environment.md): the arguments, the environment variables and the exit code.
11. [Math](./07.06.11-math.md): square roots, powers, logarithms, trigonometry, `abs`, `min`, `max` and `clamp`.
12. [Hashing and checksums](./07.06.12-hashing-and-checksums.md): `Crc32`, `Hash64` and `Sha256`, at once or in pieces, and the `Hash` trait.
13. [Random numbers](./07.06.13-random-numbers.md): `Random`, a seeded generator with the same numbers on every target.
14. [Fixed decimals and padding](./07.06.14-fixed-decimals-and-padding.md): `toFixed`, and `String.padLeft` and `padRight` for columns.
15. [Text operations](./07.06.15-text-operations.md): trimming, splitting, searching, slicing by bytes, replacing, ASCII case and number parsing.
16. [`Deque`, `PriorityQueue` and `BitSet`](./07.06.16-deque-priority-queue-and-bit-set.md): the ring buffer, the binary heap, the bit set and `Reverse`.
17. [Maps and sets](./07.06.17-maps-and-sets.md): `UnorderedMap`, `OrderedMap`, `UnorderedSet` and `OrderedSet`.
18. [Small vectors](./07.06.18-small-vectors.md): `Vector2D`, `Vector3D` and `Vector4D` over a float.
19. [Network addresses](./07.06.19-network-addresses.md): `IpAddress`, `SocketAddress`, their text, and `NetError`.
20. [Time](./07.06.20-time.md): `Duration`, `Instant`, `Thread.sleep`, and the UTC calendar: `Date`, `Time` and `DateTime`.
21. [Files](./07.06.21-files.md): `File`, whole-file reads and writes, `writeAtomic`, and an open file with a position.
22. [JSON](./07.06.22-json.md): `Json`, reading a text into one with its errors, and writing it on one line, indented or canonical.
23. [Paths and directories](./07.06.23-paths-and-directories.md): `Path`, `Directory`, listing and making folders, and the user's folders.
24. [Child processes](./07.06.24-child-processes.md): `Command`, running a program and reading its output, `Child` and its pipes.

## See also

- [§07.04 Safety requirements](../07.04-safety-requirements/index.md): what each length- or order-changing operation does to indices, handles and destruction
- [§08.02 Standard library layers](../08.02-standard-library-layers/index.md): the layer of each prelude name, and `Option` and `Result`
- [03 §09.04 Pipelines and transformations](../../03-functional/09.04-pipelines-and-transformations/index.md)
