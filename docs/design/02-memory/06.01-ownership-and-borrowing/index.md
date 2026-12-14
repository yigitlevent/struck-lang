# §06.01 Ownership and borrowing

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

The language adopts an ownership-based memory model inspired by Rust. Every value has one owner, and a non-`Copy` value moves. A parameter states how the function uses its argument: it reads it, writes it in place (`mut`) or takes it (`move`), and a call marks the arguments it changes or takes. A value that views another is one of four library types. The checker proves that nothing outlives what it views, with no reference types, no lifetime syntax and no run-time checks.

```struck
let find(registry: Slice<Named>, name: str): Option<View<Named>> {
  return Slice.find(registry, (entry: Named) => { return entry.name == name; });
}

let remember(mut history: Vec<Named>, move entry: Named) {
  Vec.push(mut history, move entry);
}
```

```struck-types
type Named = { name: String; }
```

A citation of "§06.01 rule N" names a rule of [Borrow lifetimes](./06.01.01-borrow-lifetimes.md), numbered 1 to 9.

## Pages

1. [Ownership](./06.01.02-ownership.md): the ownership rules, bindings in patterns, `Copy` and `Clone`, and why leaking is safe.
2. [Moves](./06.01.03-moves.md): how the checker follows moves through every path of a function.
3. [Parameter modes](./06.01.06-parameter-modes.md): read, `mut` and `move` parameters, the marks at a call, and lending an argument for a call.
4. [What a method call lends](./06.01.08-what-a-method-call-lends.md): the fields of the receiver a method's body uses.
5. [Places](./06.01.04-places.md): what a place is, which places are disjoint, and whether a `let` from a place views it or moves it.
6. [Views](./06.01.07-views.md): `str`, `Slice<T>`, `Row<T>` and `View<T>`, the four types that view another value.
7. [Borrow lifetimes](./06.01.01-borrow-lifetimes.md): the numbered rules 1 to 9, each with an accepted and a rejected example.
8. [Worked examples](./06.01.05-worked-examples.md): longer examples of the borrow lifetime rules.

## See also

- [§06.02 Mutability](../06.02-mutability.md): which places can be written.
- [§06.05 Destruction](../06.05-destruction.md): when owned values are destroyed.
- [§07.04 Safety requirements](../07.04-safety-requirements/index.md): the split APIs that give disjoint parts of a collection.
