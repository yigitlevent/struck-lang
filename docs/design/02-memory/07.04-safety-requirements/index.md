# §07.04 Safety requirements

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

Tables and collections stay memory-safe without per-column loops or manual index proofs: columns keep equal lengths, overlapping mutable access is rejected, safe APIs split a collection into disjoint parts, and every operation that changes length or order has a fixed effect on indices, handles and destruction.

1. [Safety rules](./07.04.01-safety-rules.md): the requirements, splitting, the known risk of dynamic index disjointness, and iteration.
2. [Length- and order-changing operations](./07.04.02-length-and-order-changing-operations.md): `push` to `clear` on `Vec` and `Table`, their `try` forms, and the destruction order.
3. [Examples](./07.04.03-examples.md): accepted and rejected code for splitting, iteration and table operations.
