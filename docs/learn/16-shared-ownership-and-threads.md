# 16. Shared ownership and threads

In this chapter you give one value several owners with `Rc` and `Arc`, learn which values may cross to another thread (`Send` and `Sync`), start threads and share a counter between them, and run a loop over a table on every core with `parallel for`.

## Several owners: `Rc`

Chapter 5 gave every value one owner. Most programs need nothing else. Sometimes two parts of a program must both keep a value alive, and neither one is "the" owner: a configuration read by many modules, or a node that two lists point at. `Rc<T>` is a box with a count of its owners. `Rc.new(value)` makes one, `config.clone()` adds an owner without copying the value, and the value is destroyed when the last owner goes.

```struck-types
type Config = {
  name: String;
  retries: i32;
}
```

```struck
let describe(config: Rc<Config>): i32 {
  return config.retries;
}

let main() {
  let config = Rc.new(Config { name: String.from("fast"); retries: 3 });
  let other = config.clone();
  print("owners: {Rc.strongCount(config)}");
  print("{config.name} retries {describe(other)}");
  let weak = Rc.downgrade(config);
  let seen = match (Weak.upgrade(weak)) {
    | Option.Some { value } => { value.retries }
    | Option.None           => { 0 }
  };
  print("upgrade gave {seen}");
}
```

It prints `owners: 2`, then `fast retries 3`, then `upgrade gave 3`.

- `config.name` and `config.retries` read through the `Rc` to the value, as if it were the value itself.
- `Rc.downgrade(config)` makes a `Weak<Config>`, a handle that does not keep the value alive. `Weak.upgrade` gives `Option<Rc<Config>>`: `None` once the last owner is gone. Use a `Weak` for a link that points back to a parent, so that two values do not keep each other alive.
- `clone` on an `Rc` adds an owner and is not an allocation. It is not the `String.clone` of chapter 5, which copies text.

### The value is shared, so it is read-only

Several owners means several readers, so a write through an `Rc` is T0013:

```struck
let main() {
  let mut config = Rc.new(Config { name: String.from("fast"); retries: 3 });
  config.retries = 4; // T0013
}
```

```text
src/main.sr:3:3: error[T0013]: cannot assign: `config` shares its value with its other owners; use `Rc.getMut` or a `RefCell` to change it
1 error
```

The message names the two ways out.

`Rc.getMut(mut config)` gives `Option<ViewMut<Config>>`: the value when `config` is the only owner, `None` when it is shared.

```struck
let main() {
  let mut config = Rc.new(Config { name: String.from("fast"); retries: 3 });
  let other = config.clone();
  match (Rc.getMut(mut config)) {
    | Option.Some { value } => { value.retries = 9; }
    | Option.None           => { print("shared, can't change"); }
  };
  match (Rc.tryUnwrap(move other)) {
    | Ok ok   => { print("alone"); }
    | Err err => { print("still shared"); }
  };
}
```

It prints `shared, can't change`, then `still shared`. `Rc.tryUnwrap(move rc)` takes the value out when `rc` is the only owner, and gives the `Rc` back in `Err` when it is not.

The other way is to make the value one that changes through a read. `RefCell<T>` does that: it checks at run time that there is one writer or any number of readers, and a conflicting borrow panics. `Rc<RefCell<T>>` is the usual shared, changing value:

```struck-types
type Counter = {
  hits: i32;
}
```

```struck
let record(counter: Rc<RefCell<Counter>>) {
  let mut guard = RefCell.borrowMut(counter);
  guard.hits = guard.hits + 1;
}

let main() {
  let counter = Rc.new(RefCell.new(Counter { hits: 0 }));
  let other = counter.clone();
  record(counter);
  record(other);
  let guard = RefCell.borrow(counter);
  print("hits: {guard.hits}");
}
```

It prints `hits: 2`. A guard from `RefCell.borrow` or `RefCell.borrowMut` borrows its cell, as a view does (chapter 6): it can't outlive the cell. `Cell<T>` does the same job for a `Copy` value such as a number, with `Cell.get` and `Cell.set` and no guard.

A cycle of `Rc`s keeps every value in it alive for ever, since each has an owner. Breaking the cycle with a `Weak` is your job; the compiler can't know where it is meant to end.

> **For Rust programmers:** these are `Rc`, `Weak`, `Cell` and `RefCell`, with Rust's rules. **For C programmers:** `Rc` is a reference count you would keep by hand, with the increments and decrements placed by the compiler.

## `Arc`: shared between threads

`Rc` changes its count without atomic instructions, which is fast and wrong when two threads change it at once. `Arc<T>` has the same functions (`Arc.new`, `clone`, `Arc.strongCount`, `Arc.downgrade` with its `WeakArc`) and changes its count atomically, so it may be shared between threads. It costs a little more per `clone`. Use `Rc` inside one thread and `Arc` between threads.

An `Arc` is read-only too. To change a value that several threads share, put it in a `Mutex` (below): `Arc<Mutex<T>>`.

## `Send` and `Sync`

Two bounds say what may cross a thread boundary:

| Bound | Meaning |
| --- | --- |
| `Send` | the value may move to another thread |
| `Sync` | the value may be shared between threads: a `View` of it may move |

You never write them on a type. The compiler works them out from the parts: a type has a capability when all of its fields have it. A function that needs one states it as a bound, as `Thread.spawn` does.

| Type | `Send` | `Sync` |
| --- | --- | --- |
| Numbers, `bool`, `str` | yes | yes |
| A record, `Vec<T>`, `Box<T>` | when its parts are | when its parts are |
| `Rc<T>`, `Weak<T>` | no | no |
| `Arc<T>` | when `T` is `Send` and `Sync` | when `T` is `Send` and `Sync` |
| `Cell<T>`, `RefCell<T>` | when `T` is | no |
| Atomics (`AtomicI64` and the others) | yes | yes |
| `Mutex<T>` | when `T` is `Send` | when `T` is `Send` |
| A `Mutex` guard | no | no |

`Rc` fails because its count is not atomic. `RefCell` is not `Sync` because its borrow flag changes through a read. Both are the cases where a data race would otherwise be possible, and the error says so. `Arc<RefCell<T>>` is therefore not `Send` either: that is the message you see when you pair them.

```struck
let main() {
  let counter = Arc.new(RefCell.new(Counter { hits: 0 }));
  let worker = Thread.spawn(() => { // T0079
    let mut guard = RefCell.borrowMut(counter);
    guard.hits = 1;
  });
  JoinHandle.join(move worker);
}
```

```text
src/main.sr:3:16: error[T0079]: `closure() -> unit` is not `Send`, which the bound `F: Send` of `spawn` needs: it captures `counter` as `core:Arc<core:RefCell<main:Counter>>`; `core:Arc<core:RefCell<main:Counter>>` is `Send` only when `core:RefCell<main:Counter>` is `Sync`; `RefCell` is not `Sync`: its borrow flag changes without atomics; share it across threads in a `Mutex` or `RwLock`
1 error
```

The message walks down the chain: the closure, what it captures, the part that lacks the capability, and what to use instead. Replace `RefCell` with `Mutex` and the program is accepted.

## Threads

`Thread.spawn(f)` runs the function `f` on a new thread and gives a `JoinHandle<T>`. `JoinHandle.join(move handle)` waits for the thread and gives what `f` returned. Chapter 5's moves are the whole story: a closure written in the call takes what it uses from `main`, so the thread owns it.

```struck
let main() {
  let numbers: Vec<i64> = Vec.new();
  let mut v = numbers;
  Vec.push(mut v, 1);
  Vec.push(mut v, 2);
  Vec.push(mut v, 3);
  let worker = Thread.spawn(() => {
    let mut total: i64 = 0;
    for (let n in v) { total += n; }
    return total;
  });
  let total = JoinHandle.join(move worker);
  print("worker summed {total}");
}
```

It prints `worker summed 6`. The `Vec` moved into the thread, so `main` can't use `v` after the `spawn`, and nothing can race for it.

`spawn` allocates and `join` blocks, so a function that calls them has the `alloc` and `block` effects ([03 §09.03](../design/03-functional/09.03-pure-functions-and-effects/index.md)). A thread that you never join runs on, but the program ends when `main` returns, whatever threads still run: join what you start.

A thread can't keep a borrow, because it may outlive the function that lent the value. A parameter that is only borrowed is therefore rejected, with the repair in the message (O0005):

```struck
let count(items: Vec<i64>): usize {
  let worker = Thread.spawn(() => { return Vec.len(items); }); // O0005
  return JoinHandle.join(move worker);
}
```

```text
src/main.sr:2:29: error[O0005]: a closure that runs on another thread cannot keep `items`: the function only borrows it; take it as a `move` parameter
1 error
```

Write `count(move items: Vec<i64>)` and the thread owns `items`.

### Sharing a changing value: `Arc<Mutex<T>>`

Two threads that add to one counter share one value that changes. The `Arc` shares it, and the `Mutex` lets one thread at a time change it. `counter.lock()` waits for its turn and gives a guard that reads and writes the value; the guard unlocks the mutex when it is dropped, at the end of the block that holds it.

```struck
let main() {
  let counter = Arc.new(Mutex.new(Counter { hits: 0 }));
  let a = counter.clone();
  let b = counter.clone();
  let first = Thread.spawn(() => {
    for (let mut i = 0; i < 1000; i = i + 1) {
      let mut guard = a.lock();
      guard.hits = guard.hits + 1;
    }
  });
  let second = Thread.spawn(() => {
    for (let mut i = 0; i < 1000; i = i + 1) {
      let mut guard = b.lock();
      guard.hits = guard.hits + 1;
    }
  });
  JoinHandle.join(move first);
  JoinHandle.join(move second);
  let guard = counter.lock();
  print("hits: {guard.hits}");
}
```

It prints `hits: 2000`, every run. Each thread owns its own clone of the `Arc`. A lock is never poisoned: a panic ends the whole program, so no thread sees a half-changed value. `RwLock<T>` is the same with `read()` for any number of readers and `write()` for one writer.

A guard unlocks on the thread that took the lock, so a guard is not `Send`, and sending one is T0079.

For a single number, an atomic needs no lock. `AtomicI64.new(0)`, `a.fetchAdd(n)`, `a.load()` and `a.store(n)` each take one instruction and never wait. They are `Send` and `Sync`.

### Scoped threads

An `Arc` is for values that outlive the function. When the threads end before the function does, `Thread.scope` lets them borrow. It joins every thread started in it before it returns:

```struck
let main() {
  let total = AtomicI64.new(0);
  let base: i64 = 100;
  Thread.scope((s) => {
    s.spawn(() => { let old = total.fetchAdd(base); });
    s.spawn(() => { let old = total.fetchAdd(base + 1); });
  });
  print("total {total.load()}");
}
```

It prints `total 201`. Both threads borrow `total` and `base` and only read them, so they may share them. The borrow rules of chapter 6 hold across threads: two threads that write one local are O0004, so a data race is a compile error.

```struck
let main() {
  let mut n: i64 = 0;
  Thread.scope((s) => {
    s.spawn(() => { n = 1; });
    s.spawn(() => { n = 2; }); // O0004
  });
}
```

```text
src/main.sr:5:21: error[O0004]: cannot mutably borrow `n` while it is borrowed
  = src/main.sr:4:21: mutable borrow begins here
1 error
```

To let two threads write one list, split it first: `Slice.splitAtMut(mut v, 1)` gives two halves, and each thread may write its own.

> **For Rust programmers:** `Thread.spawn`, `JoinHandle.join` and `Thread.scope` are `std::thread::spawn`, `join` and `scope`, and `Send` and `Sync` are Rust's. **For C programmers:** this is `pthread_create` and `pthread_join` with the data-race check done by the compiler.

## Parallel loops over a table

Most programs that want threads want one thing: the same work on every row of a big table. Chapter 8's loop over the columns of a table is sequential. Write `parallel for` and the iterations are split among workers, one run of neighbouring rows per worker.

```struck-types
table Particle {
  position: f32;
  velocity: f32;
  mass: f32;
}
```

```struck
let step(mut particles: Table<Particle>, dt: f32) {
  let count = Table.len(particles);
  parallel for (let i in 0..count) {
    particles.position[i] += particles.velocity[i] * dt;
  }
}

let main() {
  let mut particles: Table<Particle> = Table.new();
  for (let mut i: i32 = 0; i < 4; i = i + 1) {
    Table.push(mut particles, Particle { position: 0.0; velocity: 2.0; mass: 1.0 });
  }
  step(mut particles, 0.5);
  step(mut particles, 0.5);
  let moved = particles.position[3];
  print("particle 3 is at {moved}");
}
```

It prints `particle 3 is at 2.0`. `0..count` is the range of indexes from 0 up to, not including, `count`.

The compiler runs the iterations in no order, so it checks that none of them touches what another one does. The rule is short:

- A name declared in the loop body belongs to its iteration.
- Something declared outside may be read by every iteration, as long as nothing in the body writes it. Here `dt` and `particles.velocity` are read-only.
- Something declared outside may be written only at the loop's own index: `particles.position[i]`. Each iteration writes a different row.

Anything else is rejected. A running total is the classic case, since every iteration would write `total`:

```struck
let totalMass(particles: Table<Particle>): f32 {
  let mut total = 0.0;
  parallel for (let i in 0..Table.len(particles)) {
    total += particles.mass[i]; // O0021
  }
  return total;
}
```

```text
src/main.sr:4:5: error[O0021]: `total` is written by every iteration of a `parallel for`, and they run at once; write an outer collection only at the loop index (`c[i] = …`), split it with `Slice.chunksMut` (02 §07.04), or give each iteration its own element and combine them after the loop
1 error
```

Reading `particles.position[i + 1]` beside a write of `particles.position[i]` is O0020: iteration `i` would read what iteration `i + 1` writes.

The loop may also bind a row. `Table.rowsMut` gives each iteration its own `RowMut`, with no index to get wrong:

```struck
let step(mut particles: Table<Particle>, dt: f32) {
  parallel for (let mut row in Table.rowsMut(mut particles)) {
    row.position = row.position + row.velocity * dt;
  }
}

let main() {
  let mut particles: Table<Particle> = Table.new();
  for (let mut i: i32 = 0; i < 4; i = i + 1) {
    Table.push(mut particles, Particle { position: 0.0; velocity: 2.0; mass: 1.0 });
  }
  step(mut particles, 0.5);
  let moved = particles.position[3];
  print("particle 3 is at {moved}");
}
```

It prints `particle 3 is at 1.0`.

Two more rules. A `return` inside the body is T0082, since the iterations run in no order and none can stop the rest. The source must have a length known before the loop starts: a range, `Table.rows`, `Table.rowsMut` or a slice's `chunks`; anything else, a `Vec.drain` for example, is T0081.

`struck inspect performance` lists each accepted loop and how it splits:

```sh
struck inspect performance
```

```text
parallel: `parallel for` split into one run of neighbouring iterations per worker, the first `count % workers` runs one longer; the workers need no scratch memory, and the first parallel loop of a run starts them (04 §11.02) (src/main.sr:2:3)
```

That line is one fact of the report. Chapter 18 reads the whole report.

## Exercise

Write `Arc<Mutex<Vec<i32>>>` code in which three threads each push their own number, then join them and print the length. Then replace `Arc` with `Rc` and read the T0079 message. Last, add a `charge: f32` column to `Particle` and write a `parallel for` that doubles every `charge`; try summing the charges inside the loop and read O0021.

## See also

- [02 §06.04.01 Reference counting](../design/02-memory/06.04-shared-ownership/06.04.01-reference-counting.md): `Rc`, `Arc` and their weak handles.
- [02 §06.04.02 Cells](../design/02-memory/06.04-shared-ownership/06.04.02-cells.md): `Cell` and `RefCell`.
- [02 §06.04.03 Atomics and locks](../design/02-memory/06.04-shared-ownership/06.04.03-atomics-and-locks.md): atomics, `Mutex` and `RwLock`.
- [03 §10.01.01 `Send` and `Sync`](../design/03-functional/10.01-concurrency-safety/10.01.01-send-and-sync.md): the capability table.
- [03 §10.01.04 Threads](../design/03-functional/10.01-concurrency-safety/10.01.04-threads.md) and [§10.01.06 Scoped threads](../design/03-functional/10.01-concurrency-safety/10.01.06-scoped-threads.md).
- [03 §10.02 Data parallelism](../design/03-functional/10.02-data-parallelism.md): the iteration rule of `parallel for`.
- [05 §13.05 Performance inspection](../design/05-tooling/13.05-performance-inspection.md): the concurrency report.
