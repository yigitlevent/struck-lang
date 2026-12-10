# §09.03 Pure functions and effects

[03 Functional](../index.md) · [Design documents](../../00-intro.md)

Pure functions are easy to identify and reason about. The compiler computes what each function may do besides compute its result (allocate, do IO, change external state, block, run unsafe code, panic), and code states it only where there is no body to read. Effects pass up the call chain: a call has the callee's effects, a dropped value has its destructor's, and a closure's count where it is called. This section is the home of effects; other documents link here.

```struck-types
type Bin = { value: i32; }
impl Bin = { let drop(mut this): unit; }
```

```struck
let boxed(value: i32): i32 {
  let held = Box.new(value);
  return value;
}

impl Bin = {
  let drop(mut this) { let n = boxed(1); } // O0008: `boxed` has `alloc`
}
```

## Pages

1. [The effects and `@effects`](./09.03.01-the-effects-and-effects.md): the six effects, computed effects, the places where `@effects` is written, and why `panic` is never stated.
2. [Where effects come from](./09.03.02-where-effects-come-from.md): calls, foreign calls, function values, destructors and temporaries.
3. [Generic functions and bounds](./09.03.03-generic-functions-and-bounds.md): effects of generic drops, functions given for `Fn` bounds, and trait methods.
4. [Closures and `dyn`](./09.03.04-closures-and-dyn.md): lambdas, `dyn Fn` and the drop effects a `dyn` states.
5. [Solving effects and restricted contexts](./09.03.05-solving-effects-and-restricted-contexts.md): how effects are solved, what tools see, where an effect is refused, and effects between packages.

## Diagnostics

| Code | When |
| --- | --- |
| P0012 | An effect name outside the six |
| O0008 | A `drop` body has `alloc` or `block` |
| O0014 | A trait's default method body has an effect its signature omits |
| O0016 | A callable passed for an `Fn` bound that states `@effects(…)` has an effect the bound doesn't state |
| O0017 | A callable that becomes a `dyn Fn` has an effect the type doesn't state |
| O0018 | An impl method has an effect its trait method doesn't declare |
| O0019 | A value that becomes an owned `dyn` has destructor effects the `dyn` doesn't state |
| O0023 | A sequence whose steps' functions have effects leaves the function that writes them ([§09.04.04](../09.04-pipelines-and-transformations/09.04.04-sequence-t-opt-in-laziness.md)) |
| W0006 | `@effects` on a function that has a body |

## See also

- [§09.01 First-class functions](../09.01-first-class-functions.md): function values and `dyn Fn`.
- [§09.04 Pipelines and transformations](../09.04-pipelines-and-transformations/index.md): fusion depends on effects.
- [02 §06.05 Destruction](../../02-memory/06.05-destruction.md): destructors.
- [15 Syntax](../../06-syntax/index.md): where `@effects` is written.
