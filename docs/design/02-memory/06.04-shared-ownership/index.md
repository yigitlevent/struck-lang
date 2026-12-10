# §06.04 Shared ownership

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

Exclusive ownership and borrowing are preferred. Reference counting is never implicit. Shared mutable state always goes through one of the types below. Locks are not poisoned, because a panic aborts the process ([03 §09.05](../../03-functional/09.05-error-handling-and-panic-model.md)).

```struck
@effects(alloc) let main(): i32 {
  let shared = Rc.new(Cell.new(1));
  let other = shared.clone();
  Cell.set(other, 5);
  return Cell.get(shared); // 5: both owners see the change
}
```

## The types

The 1.0 standard library provides:

| Type | Purpose | Shareable across threads |
| --- | --- | --- |
| `Rc<T>` | Shared ownership, non-atomic count; read-only access | No |
| `Arc<T>` | Shared ownership, atomic count; read-only access | Yes, when `T` is `Send` and `Sync` |
| `Weak<T>` | Non-owning handle to an `Rc` value; breaks cycles | No |
| `WeakArc<T>` | Non-owning handle to an `Arc` value; breaks cycles | Yes, when `T` is `Send` and `Sync` |
| `Cell<T>` | Interior mutability for `Copy` values by get/set; never hands out references | No |
| `RefCell<T>` | Interior mutability with borrow flags checked at run time; a conflicting borrow panics (aborts) | No |
| `Mutex<T>`, `RwLock<T>` | Interior mutability across threads; `lock` is a `block` effect and returns a guard that borrows the lock | Yes |
| `Atomic*` | Lock-free integer and `bool` atomics; not an effect | Yes |

What `Send` and `Sync` mean is in [03 §10.01](../../03-functional/10.01-concurrency-safety/index.md). Each page below says which of its types have them.

## Pages

1. [Reference counting](./06.04.01-reference-counting.md): `Rc`, `Weak`, `Arc` and `WeakArc`.
2. [Cells](./06.04.02-cells.md): `Cell`, `RefCell` and the `RefCell` guards.
3. [Atomics and locks](./06.04.03-atomics-and-locks.md): the `Atomic*` types, `Mutex` and `RwLock`.

## See also

- [§06.05 Destruction](../06.05-destruction.md): when a shared value is destroyed, and why a cycle is not.
- [§08.02 Standard library layers](../08.02-standard-library-layers.md): the `concurrent` layer.
