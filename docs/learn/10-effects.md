# 10. Effects

In this chapter you learn what a function may do besides compute its result. You see that the compiler works this out for you, where you write it yourself, what a function with no effects allows, and how a callback's effects reach its caller.

## What an effect is

An effect is something a function does that a caller can't see in its parameters and result. There are six:

| Effect | The function may |
| --- | --- |
| `alloc` | ask for memory (not free it: a destructor may release what it owns) |
| `io` | read or write outside the program, such as `print` |
| `state` | change state that others can observe (changing a local doesn't count) |
| `block` | wait: take a lock, join a thread, wait for a channel |
| `unsafe` | do an unsafe operation, or call C |
| `panic` | stop the program with an error, such as `panic("…")` |

A call has the effects of the function it calls, so an effect rises through every caller. Here `boxed` allocates, so `report` does, and so does `main`:

```struck
let boxed(value: i32): i32 {
  let held = Box.new(value);
  return value;
}

let report(n: i32): i32 {
  print("report");
  return boxed(n);
}

let main() {
  let r = report(1);
}
```

`report` has `io` from `print` and `alloc` from `boxed`. `main` has both.

A value that is destroyed runs its `drop`, so a function that holds such a value has the effects of that `drop` (chapter 7). A string with parts, such as `"{n}"`, builds a `String`, so it is `alloc`.

## Effects the compiler computes

You don't write the effects of a function that has a body. The compiler reads the body and the bodies it calls, across the whole project, and recursion needs nothing from you. You read them with `struck context` or the hover of your editor (see Ask the compiler below).

Writing them anyway is a warning, W0006, because the compiler's answer is the one used:

```struck
@effects(alloc) let boxed(value: i32): i32 { // W0006
  let held = Box.new(value);
  return value;
}
```

```text
src/main.sr:1:1: warning[W0006]: `boxed` has a body, so its effects are computed; `@effects` here is not needed
```

`struck format` removes the attribute. An effect name outside the six is P0012.

`panic` is the same: you never state it. A function that calls `panic`, or one that calls such a function, has it.

## Where you write `@effects`

You write `@effects(…)` only where the compiler has no one body to read:

| Place | Why |
| --- | --- |
| A trait's method declaration | every implementation has its own body |
| An `Fn` bound, a function type or a `dyn Fn` | the function isn't known where the type is written |
| A function from C (`extern`) | the body is C; with no `@effects` it has every effect |

A trait method states what every implementation may do, and a call through the trait has exactly that set. Chapter 12 is about traits. Here `Sink.write` says `io`:

```struck-types
trait Sink = {
  @effects(io) let write(this, text: str): unit;
}
type Console = { id: i32; }
impl Console = { when Sink; }
```

```struck
impl Console = {
  when Sink {
    let write(this, text) { print(text); }
  }
}

let send<S: Sink>(sink: S, text: str): unit {
  sink.write(text);
}

let main() {
  send(Console { id: 1 }, "hello");
}
```

It prints `hello`. An implementation with more effects than the trait states is O0018:

```struck
impl Console = {
  when Sink {
    let write(this, text) { let b = Box.new(1); print(text); } // O0018
  }
}
```

```text
src/main.sr:3:37: error[O0018]: `Console.write` has effects trait method `Sink.write` does not declare: alloc
  = src/main.sr:3:37: calls `Box.new` (alloc)
```

## Pure functions and what they allow

A function with no effects is pure: its result depends on its parameters and nothing else happens. `struck context` writes no `@effects` line above it. Everything else is on the pure side of the line, such as arithmetic:

```struck
let double(n: i32): i32 {
  return n * 2;
}

let main() {
  let r = double(4);
}
```

A pure function can go where an effect would be refused. Three places refuse effects:

- a `drop`, which may run when memory is short, refuses `alloc` and `block` (O0008);
- a bound that states `@effects(…)` refuses what it doesn't list (O0016);
- a chain that fuses allows only `panic` and `alloc` (chapter 9).

A `drop` that calls a function that allocates, even through several calls, is O0008. The error names each call on the way, down to the one that allocates:

```struck-types
type Bin = { value: i32; }
impl Bin = { let drop(mut this): unit; }
```

```struck
let make(v: i32): i32 { let b = Box.new(v); return v; }
let step(v: i32): i32 { return make(v); }

impl Bin = {
  let drop(mut this) { let n = step(this.value); } // O0008
}
```

```text
src/main.sr:5:32: error[O0008]: a destructor cannot allocate or block: Bin.drop → step → make → Box.new (alloc)
  = src/main.sr:5:32: calls `step` (alloc)
  = src/main.sr:2:32: calls `make` (alloc)
  = src/main.sr:1:33: calls `Box.new` (alloc)
```

`panic` is allowed in all of them, so a function that may panic still fits. `panic` is never stated, and it counts only `panic` calls: an overflow or a bad index also stops the program, but nearly every function has one, so counting them would make every set say `panic`.

> **For Rust programmers:** the compiler computes this set; there is nothing like `unsafe fn` to write for each effect, and no function colour, such as `async`, that callers must repeat.

## Effects of a callback

A function that takes a function runs it, so it has the effects of the function it was given, at each call. `twice` has no effects of its own:

```struck
let twice<F: Fn(i32) -> i32>(move f: F, x: i32): i32 {
  return f(f(x));
}

let double(n: i32): i32 { return n * 2; }
let loud(n: i32): i32 { print("loud"); return n; }

let calm(): i32 { return twice(double, 4); }
let noisy(): i32 { return twice(loud, 4); }

let main() {
  let a = calm();
  let b = noisy();
}
```

`calm` is pure and `noisy` has `io`. The same holds for a lambda: its effects count where it is called, not where it is written.

A bound can state a limit. `@effects()` asks for a function with no effects, and a function with an effect is O0016 at the call that passes it:

```struck
let apply<F: Fn(i32) -> i32 @effects()>(move f: F, x: i32): i32 {
  return f(x);
}

let double(n: i32): i32 { return n * 2; }
let loud(n: i32): i32 { print("loud"); return n; }

let main() {
  let a = apply(double, 4);
  let b = apply(loud, 4); // O0016
}
```

```text
src/main.sr:9:17: error[O0016]: this callable has effects the `Fn` bound of `F` does not state: io
  = src/main.sr:5:25: calls `print` (io)
```

A callback that is stored in a `Box<dyn Fn(…)>` is a function of unknown body, so the type states its effects too. With none stated, the closure must be pure (O0017). With `@effects(io)` it may print, and the function that only builds the box doesn't have `io`:

```struck
let logger(): Box<dyn Fn(i32) -> i32 @effects(io)> {
  return Box.new((x: i32) => { print("called"); return x; });
}

let main() {
  let log = logger();
  let r = log(1);
}
```

`logger` has `alloc`, from `Box.new`. The `io` is at the call `log(1)`, so `main` has it. A call through a `dyn` may also panic, since no stated set can say `panic`.

```struck
let make(): Box<dyn Fn(i32) -> i32> {
  return Box.new((x: i32) => { print("x"); return x; }); // O0017
}
```

```text
src/main.sr:2:10: error[O0017]: this callable has effects its `dyn Fn` type does not state: io
  = src/main.sr:2:32: calls `print` (io)
```

The standard steps of chapter 9 (`map`, `filter`, `fold`) state no limit, so any function may be passed to them. A step with `io` just means the chain doesn't fuse.

## Ask the compiler

For this program, ask for the effects of each function:

```struck
let boxed(value: i32): i32 {
  let held = Box.new(value);
  return value;
}

let report(n: i32): i32 {
  print("report");
  return boxed(n);
}

let positive(n: i32): i32 {
  if (n < 0) {
    panic("negative");
  }
  return n;
}

let double(n: i32): i32 {
  return n * 2;
}

let main() {
  let r = report(positive(double(1)));
}
```

```sh
struck context src/main.sr
```

It shows each declaration as written, with the computed effects above it. `double` has none, so it has no line:

```text
// src/main.sr
// @effects(alloc), computed
let boxed(value: i32): i32 {
  let held = Box.new(value);
  return value;
}

// @effects(alloc, io), computed
let report(n: i32): i32 {
  print("report");
  return boxed(n);
}

// @effects(panic), computed
let positive(n: i32): i32 {
  if (n < 0) {
    panic("negative");
  }
  return n;
}

let double(n: i32): i32 {
  return n * 2;
}

// @effects(alloc, io, panic), computed
let main() {
  let r = report(positive(double(1)));
}
```

For one function:

```sh
struck explain symbol report
```

```text
main:report(n: i32): i32
effects: alloc, io
  alloc: calls `boxed` at src/main.sr:8:10
  io: calls `print` at src/main.sr:7:3
```

Under the set, each effect names the first call in the body that brings it. `alloc` comes from `boxed`, so ask `struck explain symbol boxed` next, and it names `Box.new`.

With `--json`, the `effects` fact has the names, `"status": "known"`, and one cause per effect, such as:

```json
{ "effect": "io", "what": "calls `print`",
  "range": { "path": "src/main.sr", "start_byte": 105, "end_byte": 120 } }
```

`"effects_declared": false` says the compiler computed the set. An empty `names` list is a pure function, and `"status": "unknown"` means the set can't be known yet, as in a module with errors.

In a place that refuses an effect, the error follows the calls all the way down, as the O0008 above did: it names each call from the `drop` down to `Box.new (alloc)`.

All of this comes from SAI: `struck context` asks `context.render`, and `struck explain symbol` asks `symbol.inspect`.

## Exercise

Write `let label(n: i32): str` that returns `"small"` for a number below 10 and `"big"` otherwise. Check with `struck context` that it has no effects.

Then write `let shout(n: i32): str` that calls `print` and `label`. Ask which effects it has. Last, pass `shout` for the `F` of the `apply` example above and read the error.

## See also

- [03 §09.03.01 The effects and `@effects`](../design/03-functional/09.03-pure-functions-and-effects/09.03.01-the-effects-and-effects.md): the six effects and where to state them.
- [03 §09.03.02 Where effects come from](../design/03-functional/09.03-pure-functions-and-effects/09.03.02-where-effects-come-from.md): calls, function values and drops.
- [03 §09.03.03 Generic functions and bounds](../design/03-functional/09.03-pure-functions-and-effects/09.03.03-generic-functions-and-bounds.md): effects of a callback.
- [03 §09.03.04 Closures and `dyn`](../design/03-functional/09.03-pure-functions-and-effects/09.03.04-closures-and-dyn.md): `dyn Fn` effects.
- [03 §09.03.05 Solving effects and restricted contexts](../design/03-functional/09.03-pure-functions-and-effects/09.03.05-solving-effects-and-restricted-contexts.md): where an effect is refused.
