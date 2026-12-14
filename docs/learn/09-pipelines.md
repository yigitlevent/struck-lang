# 9. Pipelines

In this chapter you chain list operations with `|>`, pass functions and closures as values, and learn what a closure captures. You see when a chain runs as one loop and how to ask the compiler whether it did.

## `|>` and the steps

The pipe `|>` passes the value on its left as the first argument of the call on its right. `x |> f(a)` is `f(x, a)`. A chain reads from top to bottom, as the data flows:

```struck
let isEven(n: i32): bool { return n % 2 == 0; }
let double(n: i32): i32 { return n * 2; }

let main() {
  let numbers = Vec.from([1, 2, 3, 4, 5, 6]);
  let total = numbers
    |> Vec.filter(move $, isEven)
    |> Vec.map(double)
    |> Vec.sum();
  print("{total}");
}
```

It prints `24`. `filter` keeps the even numbers, `map` doubles them, and `sum` adds them up: `4 + 8 + 12`.

The steps come in three kinds:

| Step | What it does |
| --- | --- |
| `map(f)` | Calls `f` on each element and gives a list of the results. |
| `filter(f)` | Keeps the elements for which `f` gives `true`. |
| `sum()` | Adds the elements. Also `count()`, `any(f)`, `all(f)`, `find(f)` and `collect()`. |

`sum`, `count` and the others that end a chain are called consumers. The steps before them only describe the work.

The name before the dot says who owns the elements:

- `Vec.map(...)` takes the `Vec` by value. It consumes the list.
- `Slice.map(...)` reads a `Slice<T>`, so it leaves a `Vec` with its owner.

A pipe into a `Vec` step from a local needs `move $`, which is the piped value with its mark. A step in the middle of a chain gets a list nobody else owns, so it needs no mark. After `move $` the local is gone (chapter 5):

```struck
let double(n: i32): i32 { return n * 2; }

let main() {
  let numbers = Vec.from([1, 2, 3]);
  let total = numbers |> Vec.map(move $, double) |> Vec.sum();
  let again = Vec.len(numbers); // O0001
}
```

```text
src/main.sr:6:23: error[O0001]: use of moved value `numbers`
  = src/main.sr:5:15: the value was moved here
```

To keep the list, start the chain with a `Slice` step. This one reads `numbers` twice:

```struck
let main() {
  let numbers = Vec.from([1, 2, 3]);
  let big = numbers |> Slice.map((n: i32) => { return n * n; }) |> Vec.sum();
  let small = numbers |> Slice.any((n: i32) => { return n > 2; });
  print("{big} {small} {Vec.len(numbers)}");
}
```

It prints `14 true 3`.

When the value must go in another place than the first, write `$` there: `10 |> sub(1, $)` is `sub(1, 10)`. A stage holds exactly one `$` (P0011).

```struck
let sub(a: i32, b: i32): i32 { return a - b; }

let main() {
  let a = 10 |> sub(1);
  let b = 10 |> sub(1, $);
  print("{a} {b}");
}
```

It prints `9 -9`.

> **For Rust programmers:** a chain is not an iterator. `Vec.map` makes a list, as written; the compiler removes the list when it can (see Fusion below).

## Function values and closures

A function is a value. Name it without calling it, and you can pass it, store it in a `let` and call it:

```struck
let double(n: i32): i32 { return n * 2; }

let twice<F: Fn(i32) -> i32>(move f: F, x: i32): i32 {
  return f(f(x));
}

let main() {
  let f = double;
  print("{f(4)} {twice(double, 5)}");
}
```

It prints `8 20`. The type `Fn(i32) -> i32` is a function from `i32` to `i32`. `twice<F: Fn(i32) -> i32>` takes any function or closure of that type.

A lambda is a function written where it is used, `(x: i32) => { return x + 1; }`. It can use the variables around it, which makes it a closure:

```struck
let twice<F: Fn(i32) -> i32>(move f: F, x: i32): i32 {
  return f(f(x));
}

let main() {
  let step = 3;
  let addStep = (x: i32) => { return x + step; };
  print("{twice(addStep, 5)}");
}
```

It prints `11`. `addStep` uses `step`, which is not its own: it captures it.

To fix some arguments of a call and leave others for later, put `$` in the argument list. This makes a function of the open places:

```struck
let add(a: i32, b: i32): i32 { return a + b; }

let main() {
  let addTen = add($, 10);
  print("{addTen(1)} {addTen(5)}");
}
```

It prints `11 15`.

> **For C programmers:** a closure is a function pointer together with the variables it uses, and the compiler builds both. There is no hidden allocation: a closure is an ordinary value with a type of its own.

## What a closure captures

The body of a lambda decides how each outside variable is captured, the way a parameter has a mode:

| The body | The variable is |
| --- | --- |
| only reads it | copied if it is `Copy`, otherwise viewed while the closure is used |
| assigns to it, or calls a `mut` operation on it | lent to write, while the closure is used |
| moves it out, or the lambda is written `move` | moved into the closure |

A closure that only reads leaves the variable usable. Reading a `String` captures a view, so the closure can be called many times and the string stays whole:

```struck
let main() {
  let name = String.from("Ada");
  let greet = () => { print("hi {name}"); };
  greet();
  greet();
  print("{name} still here");
}
```

It prints:

```text
hi Ada
hi Ada
Ada still here
```

A closure that assigns changes the variable itself, not a copy. While the closure is used, the variable is lent to it, so nothing else may read it:

```struck
let main() {
  let mut count = 0;
  let bump = () => { count = count + 1; };
  bump();
  bump();
  print("{count}");
}
```

It prints `2`. Reading `count` between creating `bump` and its last call is O0004:

```struck
let main() {
  let mut count = 0;
  let bump = () => { count = count + 1; };
  print("{count}"); // O0004
  bump();
}
```

```text
src/main.sr:4:11: error[O0004]: cannot read `count` while it is borrowed
  = src/main.sr:3:22: mutable borrow begins here
```

Write `move` before a lambda to move every capture into it. The variable is then gone, as after any move:

```struck
let main() {
  let name = String.from("Ada");
  let greet = move () => { print("hi {name}"); };
  greet();
  print("{name}"); // O0001
}
```

```text
src/main.sr:5:11: error[O0001]: use of moved value `name`
  = src/main.sr:3:39: the value was moved here
```

A closure that leaves the function that made it, because it is returned or runs on another thread, can't hold views of that function's locals, so it moves what it captures. To return one, give the type as a `Box<dyn Fn(...)>`, so the cost of boxing is written down:

```struck
let makeAdder(n: i32): Box<dyn Fn(i32) -> i32> {
  return Box.new((x) => { return x + n; });
}

let main() {
  let add = makeAdder(2);
  print("{add(40)}");
}
```

It prints `42`. Here `n` moved into the closure, and `x` takes its type from the `dyn Fn`.

## Fusion: a chain that runs as one loop

Written out, the first chain of this chapter builds a list after `filter`, another after `map`, and then adds. The compiler doesn't build them. When a chain meets three conditions, it runs as one loop, one element at a time, with no list between the steps. This holds in every build, debug too:

1. It is `map`, `filter`, `zip` or `enumerate` steps, ending in a consumer (`sum`, `fold`, `count`, `any`, `all`, `find`, `collect`).
2. Each step's function has no effects other than `panic` and `alloc` (chapter 10).
3. No step's result is bound to a name.

Fusion is a guarantee, so you can tell from the source whether a chain allocates. A function with a fused chain has no `alloc` from it. Here `sumOfSquares` doesn't allocate, but `squares` does, because `collect` builds the one list it gives back:

```struck
let isEven(n: i32): bool { return n % 2 == 0; }
let square(n: i32): i32 { return n * n; }

let sumOfSquares(numbers: Vec<i32>): i32 {
  return numbers |> Slice.filter(isEven) |> Vec.map(square) |> Vec.sum();
}

let squares(numbers: Vec<i32>): Vec<i32> {
  return numbers |> Slice.map(square) |> Vec.collect();
}

let main() {
  let numbers = Vec.from([1, 2, 3, 4]);
  let s = sumOfSquares(numbers);
  let q = squares(numbers);
  print("{s} {q[3]}");
}
```

It prints `20 16`.

When a condition fails, the chain still runs and gives the same result, but a list is built, and the compiler warns with W0001 and says which condition failed. Naming the middle result, rule 3:

```struck
let double(move v: Vec<i32>): i32 {
  let m: Vec<i32> = Vec.map(move v, (x: i32) => { return x * 2; }); // W0001
  return Vec.sum(move m);
}
```

```text
src/main.sr:2:21: warning[W0001]: this pipeline builds an intermediate collection: `m` holds the result of `Vec.map`, so it is built in full before `Vec.sum` reads it
```

A step that prints, rule 2, gives W0001 too. A step with `io` must run on every element before the next step starts, in the order written, so the lists can't be left out:

```struck
let show(v: Vec<i32>): i32 {
  return v |> Slice.map((x: i32) => { print("{x}"); return x; }) |> Vec.sum(); // W0001
}
```

```text
src/main.sr:2:10: warning[W0001]: this pipeline builds an intermediate collection: `Slice.map`'s function has `io`, which must run in the order written
```

A warning isn't an error: the program is valid. It tells you where a chain is slower than it looks.

## Ask the compiler

Whether a chain fused is a fact of the source, so ask. For the program

```struck
let isEven(n: i32): bool { return n % 2 == 0; }
let square(n: i32): i32 { return n * n; }

let sumOfSquares(numbers: Vec<i32>): i32 {
  return numbers |> Slice.filter(isEven) |> Vec.map(square) |> Vec.sum();
}

let main() {
  print("{sumOfSquares(Vec.from([1, 2, 3, 4]))}");
}
```

run:

```sh
struck explain symbol sumOfSquares --json
```

Among the facts it prints, `pipelines` lists each chain of the function with its steps, its consumer and the decision (shown here cut to those fields):

```json
"pipelines": [
  {
    "steps": ["Slice.filter", "Vec.map"],
    "consumer": "Vec.sum",
    "fused": true,
    "reason": null
  }
]
```

A chain that didn't fuse has `"fused": false` and a `reason` with the same text as the warning. The `effects` of the same answer for `sumOfSquares` is an empty list, because the fused chain doesn't allocate. `struck inspect performance` lists every allocation of a build, with the chains that fused counted as `fusion`.

Both come from SAI: `struck explain symbol` asks `symbol.inspect`.

## Exercise

Write `sumOfOddSquares(numbers: Slice<i32>): i32` that returns the sum of the squares of the odd numbers, as one chain with a lambda for each step. Call it from `main` with `Vec.from([1, 2, 3, 4, 5])` and print the result (`35`). Check with `struck explain symbol sumOfOddSquares --json` that the chain fused.

Then change it to bind the result of the `map` step to a `let` before the sum, and read the warning.

## See also

- [03 §09.04.01 The pipeline operator](../design/03-functional/09.04-pipelines-and-transformations/09.04.01-the-pipeline-operator.md): `$` and the rules of a stage.
- [03 §09.04.02 Eager pipelines and guaranteed fusion](../design/03-functional/09.04-pipelines-and-transformations/09.04.02-eager-pipelines-and-guaranteed-fusion.md): the three conditions.
- [03 §09.04.03 The operations](../design/03-functional/09.04-pipelines-and-transformations/09.04.03-the-operations.md): every step and consumer.
- [03 §09.01 First-class functions](../design/03-functional/09.01-first-class-functions.md) and [03 §09.02 Closures](../design/03-functional/09.02-closures.md).
