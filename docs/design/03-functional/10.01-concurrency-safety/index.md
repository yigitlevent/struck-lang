# §10.01 Concurrency safety

[03 Functional](../index.md) · [Design documents](../../00-intro.md)

Concurrency builds on ownership and borrowing. Two prelude traits, `Send` and `Sync`, say what may cross a thread boundary, and the checker treats threads as borrows. Shared mutable state requires synchronization or another statically safe mechanism.

```struck-types
type Point = { x: f32; y: f32; }
```

```struck
let needSend<T: Send>(move t: T): unit {}

let main(): i32 {
  needSend(Point { x: 1.0; y: 2.0; });
  let n = 3;
  let f = move () => { return n; };
  needSend(move f);
  return 0;
}
```

## Pages

1. [`Send` and `Sync`](./10.01.01-send-and-sync.md): the two capabilities, and which types have them.
2. [Capabilities of `dyn` types](./10.01.02-capabilities-of-dyn-types.md): `dyn Trait + Send + Sync`.
3. [Manual capabilities](./10.01.03-manual-capabilities.md): `unsafe when Send` and `unsafe when Sync`.
4. [Threads](./10.01.04-threads.md): `Thread.spawn`, `JoinHandle.join`.
5. [`parallel for` shares its body](./10.01.05-parallel-for-shares-its-body.md): what a parallel loop's body must be `Sync` and `Send` for.
6. [Scoped threads](./10.01.06-scoped-threads.md): `Thread.scope`, threads that borrow from the stack.
7. [Channels](./10.01.07-channels.md): `Channel.bounded`, `Sender` and `Receiver`, values moved between threads.

## The types

| Type | What it is | Page |
| --- | --- | --- |
| `Send`, `Sync` | Compiler-known capability bounds | [`Send` and `Sync`](./10.01.01-send-and-sync.md) |
| `JoinHandle<T>` | A spawned thread; `join` gives its result | [Threads](./10.01.04-threads.md) |
| `Thread.scope`'s `s` | Starts threads that borrow from the frame | [Scoped threads](./10.01.06-scoped-threads.md) |
| `Mutex<T>`, `MutexGuard<T>` | A lock and the guard `lock` gives | [`Send` and `Sync`](./10.01.01-send-and-sync.md) |
| `RwLock<T>`, `ReadGuard<T>`, `WriteGuard<T>` | A readers-writer lock and its guards | [`Send` and `Sync`](./10.01.01-send-and-sync.md) |
| `Sender<T>`, `Receiver<T>` | The two ends of a channel | [Channels](./10.01.07-channels.md) |
| `Condvar` | A thread waits with a mutex's guard until another notifies | [02 §06.04.03 "Condition variables"](../../02-memory/06.04-shared-ownership/06.04.03-atomics-and-locks.md#condition-variables) |
| `AtomicBool`, `AtomicI32` and the other atomics | Values changed by one atomic instruction | [`Send` and `Sync`](./10.01.01-send-and-sync.md) |
| `Arc<T>`, `WeakArc<T>` | Shared ownership with atomic counts | [`Send` and `Sync`](./10.01.01-send-and-sync.md) |

## Diagnostics

| Code | When |
| --- | --- |
| T0079 | A type lacks a `Send` or `Sync` bound it needs |
| P0022 | A name other than `Send` or `Sync` follows `+` in a `dyn` type |
| T0080 | `when Send` or `when Sync` without `unsafe`, or `unsafe` on another section or on a block |
| O0005 | A spawned closure borrows, or a scoped thread borrows what ends before the join |
| O0004 | Two scoped threads write one local, or the scope writes a local a thread borrows |

## See also

- [§10.02 Data parallelism](../10.02-data-parallelism.md): `parallel for` and deterministic reductions.
- [§09.02 Closures](../09.02-closures.md): captures, `move`, closures called once.
- [§09.03 Pure functions and effects](../09.03-pure-functions-and-effects/index.md): `alloc` and `block`.
- [02 §06.01 Ownership and borrowing](../../02-memory/06.01-ownership-and-borrowing/index.md).
- [02 §06.04 Shared ownership](../../02-memory/06.04-shared-ownership/index.md): `Rc`, `Arc`, `Cell`.
