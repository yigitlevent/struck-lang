# 3. Functions

In this chapter you write functions that take values and give one back, write small functions inline as lambdas, and see which file each kind of declaration goes in.

## Parameters and results

```struck
let area(width: i32, height: i32): i32 {
  return width * height;
}

let main() {
  let size = area(3, 4);
  print("area = {size}");
}
```

It prints `area = 12`.

1. **`let area(…)`** declares a function, the same way `main` is declared. There is no separate keyword such as `fn`.
2. **Each parameter states its type:** `width: i32`. The compiler doesn't infer these, because the signature is what a caller relies on.
3. **`: i32` after the parentheses** is the type of the result. A function with no result, such as `main`, leaves it out.
4. **`return`** gives the result and leaves the function.
5. **A call** passes one value for each parameter, in order: `area(3, 4)`.

A call with the wrong number of values is T0005:

```struck
let area(width: i32, height: i32): i32 {
  return width * height;
}

let main() {
  let size = area(3); // T0005
}
```

```text
src/main.sr:6:14: error[T0005]: function expects 2 arguments, got 1
```

Functions can be declared in any order: `main` can call a function written below it.

## `return` gives the result

A function with a result must `return` on every path. The compiler checks it:

```struck
let sign(n: i32): i32 { // T0011
  if (n < 0) {
    return -1;
  }
}
```

```text
src/main.sr:1:1: error[T0011]: function `sign` may finish without returning a value
```

The last value of a function's body is not its result, as it would be in Rust: `width * height` with no `return` is P0001, a parse error that asks for the `;` of a statement.

`return` can leave early. A chain of tests is an `if` with `else if` arms, as chapter 2 showed, and each arm can return its own value:

```struck
let classify(temperature: i32): str {
  if (temperature < 0) {
    return "freezing";
  }
  else if (temperature < 15) {
    return "cold";
  }
  else if (temperature < 25) {
    return "mild";
  }
  return "hot";
}

let main() {
  let word = classify(18);
  print(word);
}
```

It prints `mild`. Each test runs only if the ones before it didn't hold, so `temperature < 15` means "at least 0 and below 15" without saying so.

## Values from `if`

An `if` with an `else` gives a value, as chapter 2 showed. A function can return one directly:

```struck
let larger(a: i32, b: i32): i32 {
  return if (a > b) { a } else { b };
}

let clamp(n: i32, low: i32, high: i32): i32 {
  return if (n < low) { low } else if (n > high) { high } else { n };
}

let main() {
  let a = larger(3, 9);
  let b = clamp(42, 0, 10);
  print("{a} {b}");
}
```

It prints `9 10`. Chapter 4 adds `match`, which gives a value the same way.

## Lambdas

A lambda is a function written where it is used, with no name of its own. You bind it to a name and call it like a function:

```struck
let main() {
  let add = (x: i32, y: i32) => x + y;
  let square = (n: i32) => {
    let product = n * n;
    return product;
  };
  let a = add(2, 3);
  let b = square(4);
  print("{a} {b}");
}
```

It prints `5 16`.

- **`(x: i32, y: i32) => x + y`** takes two values and gives their sum. A body that is one expression needs no `return`.
- **A body in braces** is a block, like a function's, and gives its result with `return`.

A lambda can use the names around it:

```struck
let main() {
  let step = 3;
  let addStep = (n: i32) => n + step;
  let a = addStep(10);
  print("{a}");
}
```

It prints `13`. `addStep` captures `step`. Chapter 9 shows what capturing means for ownership, and how to pass lambdas to other functions, which is where they are most useful.

## Where code goes: `types/` and `src/`

A module has two files, and each kind of declaration has one place:

| Declaration | File |
| --- | --- |
| Types: `type`, `table`, `trait` | `types/main.srd` |
| The signatures of methods, in an `impl` | `types/main.srd` |
| Functions, with their bodies | `src/main.sr` |
| The bodies of methods, in an `impl` | `src/main.sr` |
| Tests | `tests/main.tests.sr` |

So every function in this chapter goes in `src/main.sr`, and a `let` in `types/main.srd` is P0004. Chapter 4 fills `types/main.srd` with types and method signatures.

The split means `types/` holds every type of the program and the signature of every method, with no code in between. You, your editor and a coding agent can read what a module offers without reading how it does it.

A function is visible in its own module. Chapter 13 shows `export`, which makes it visible to other modules.

## Exercise

Write a function `grade(score: i32): str` that returns `"A"` for 90 and above, `"B"` for 80 to 89, `"C"` for 70 to 79 and `"F"` below 70, using `if`s that each `return`. Call it from `main` for three scores and print each grade.

Then write `let between = (n: i32) => …;` in `main`, a lambda that tells whether `n` is from 70 to 89, and print what it gives for 75 and for 95.

## See also

- [06 §15.03 Blocks, records and declarations](../design/06-syntax/15.03-blocks-records-and-declarations.md): functions, `return` and T0011.
- [06 §15.08.01 Calls and lambdas](../design/06-syntax/15.08-function-calls-pipelines-and-lambdas/15.08.01-calls-and-lambdas.md): calls and lambdas.
- [06 §15.12 Modules, visibility and imports](../design/06-syntax/15.12-modules-visibility-and-imports.md): what goes in `.srd` and `.sr` files.
