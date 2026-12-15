# 02 Memory, data and the standard library

[Design documents](../00-intro.md)

This folder holds Struck's memory model: ownership and borrowing, mutability, allocation, shared ownership and destruction. It describes the data-oriented collections, with tables as the main data structure, the collection and view types and their API. It ends with the runtime and the layers of the standard library.

## §06 Memory model

- [§06.01 Ownership and borrowing](./06.01-ownership-and-borrowing/index.md): owners, moves, places, parameter modes, views and borrow lifetimes.
- [§06.02 Mutability](./06.02-mutability.md): immutable by default, and when a place is writable.
- [§06.03 Allocation](./06.03-allocation.md): the allocator model, `Global` and `Arena`, out of memory, removed allocations and allocation sites.
- [§06.04 Shared ownership](./06.04-shared-ownership/index.md): `Rc`, `Arc`, their weak handles, `Cell`, `RefCell`, atomics, `Mutex` and `RwLock`.
- [§06.05 Destruction](./06.05-destruction.md): destruction order, and destructors, which may not allocate or block.
- [§06.06 Raw pointers](./06.06-raw-pointers.md): `Pointer` and `PointerMut`, their unsafe operations and how they cross to C.

## §07 Data-oriented architecture

- [§07.01 SoA-first collections](./07.01-soa-first-collections.md): `table` declarations, row types, `@flatten`, `@handles` and tables of a union.
- [§07.02 Column and row access](./07.02-column-and-row-access/index.md): columns, flattened fields, row views, handles and sub-tables, and what each borrows.
- [§07.03 Collection and view types](./07.03-collection-and-view-types/index.md): `Array`, `Vec`, `String`, `Slice`, `Table` and the views; indexing, callbacks and references in containers.
- [§07.04 Safety requirements](./07.04-safety-requirements/index.md): length- and order-changing operations, destruction order, splitting and iteration.
- [§07.05 AoS support](./07.05-aos-support.md): when a collection uses AoS, and the layout of unions, references, containers and closures.
- [§07.06 Standard collection API](./07.06-standard-collection-api/index.md): the signature of every collection operation, in `.srd` form.

## §08 Runtime and standard library

- [§08.01 No mandatory runtime](./08.01-no-mandatory-runtime.md): no garbage collector, virtual machine or managed scheduler; freestanding environments.
- [§08.02 Standard library layers](./08.02-standard-library-layers/index.md): `core`, `alloc`, `collections`, `io`, `platform`, `wasm`, `concurrent`, `net` and `json`; the prelude; one toolchain install.
- [§08.03 Portability](./08.03-portability.md): portable functionality apart from target-specific capabilities.
