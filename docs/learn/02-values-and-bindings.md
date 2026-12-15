# 2. Values and bindings

In this chapter you meet the basic types, give values names, and make a program choose and repeat.

## Numbers, `bool` and text

```struck
let main() {
  let count = 3;
  let distance: i64 = 5_000_000_000;
  let level: u8 = 200;
  let ratio = 0.75;
  let done = true;
  let letter = 'S';
  let word = "Struck";
  print("{count} {distance} {level} {ratio} {done} {letter} {word}");
}
```

It prints `3 5000000000 200 0.75 true S Struck`.

| Type | Values | Example |
| --- | --- | --- |
| `i8`, `i16`, `i32`, `i64`, `i128` | Signed integers of 8 to 128 bits | `-128i8`, `3` |
| `u8`, `u16`, `u32`, `u64`, `u128` | Unsigned integers | `200`, `0xFF` |
| `isize`, `usize` | Integers as wide as a pointer; `usize` counts and indexes | `Vec.len(v)` |
| `f32`, `f64` | Floating-point numbers | `0.75`, `2.5f64` |
| `bool` | `true` and `false` | `done` |
| `char` | One Unicode character | `'S'` |
| `str` | Text you read but don't own | `"Struck"` |

Some details:

1. An integer with nothing else to go on is an `i32`, and a number with a point is an `f32`.
2. `_` in a number is only for reading: `5_000_000_000` is five billion.
3. A suffix gives the type: `-128i8`, `2.5f64`.
4. A number that doesn't fit its type is an error, T0029. Without `: i64`, `5_000_000_000` is an `i32` and doesn't fit.

> **For Rust programmers:** there is no `as`. A conversion is a function: `i64.from(n)` widens an `i32`, and `u8.tryFrom(n)` gives an `Option`, which chapter 11 explains.

## Operators

```struck
let main() {
  let a = 17;
  let b = 5;
  let q = a / b;
  let r = a % b;
  let both = a > 10 && b > 10;
  let either = a > 10 || b > 10;
  let neither = !either;
  let half = 7.0 / 2.0;
  print("{q} {r} {both} {either} {neither} {half}");
}
```

It prints `3 2 false true false 3.5`. Division of integers drops the remainder, and `%` gives it.

| Kind | Operators |
| --- | --- |
| Arithmetic | `+` `-` `*` `/` `%` |
| Comparison | `==` `!=` `<` `<=` `>` `>=` |
| Logic | `&&` `\|\|` `!` |

Arithmetic never mixes types: an `i32` plus an `i64` is T0002. Both sides must have the same type.

An integer that overflows its type stops the program, in every build:

```struck
let main() {
  let big: i32 = 2147483647;
  let more = big + 1;
  print("{more}");
}
```

`struck check` accepts it, but the program stops with `overflow at src/main.sr:3:14`. It never wraps around to a negative number by accident. When you want wrapping, you ask for it by name: `big.wrappingAdd(1)`.

## `let` and `let mut`

A `let` gives a value a name. The name keeps that value:

```struck
let main() {
  let total = 1;
  total = 2; // T0013
}
```

```text
src/main.sr:3:3: error[T0013]: cannot assign: `total` is not declared `mut`
```

To change it, declare it `let mut`:

```struck
let main() {
  let mut total = 1;
  total = total + 2;
  total += 2;
  print("{total}");
}
```

It prints `5`. `+=`, `-=`, `*=`, `/=` and `%=` change a `mut` value in place.

A name can't be declared twice where both are visible. Choose a new name instead:

```struck
let main() {
  let size = 1;
  let size = 2; // R0010
}
```

```text
src/main.sr:3:3: error[R0010]: `size` shadows the local `size`
```

> **For Rust programmers:** Struck has no shadowing. Each name in a scope means one thing.

## What the compiler infers and what you state

You have seen both forms:

```struck
let main() {
  let count = 3;
  let level: u8 = 200;
  print("{count} {level}");
}
```

`count` has no type written, so the compiler infers one: `i32`. `level` states `u8`, and the number takes that type.

The rule of thumb is to write a type only when the compiler can't know it or would pick another:

- **Leave it out** when the value says it: `let count = 3;`, `let word = "Struck";`.
- **State it** when you want something else: `let level: u8 = 200;`.
- **Always state** the types of a function's parameters and results. Chapter 3 shows them.

A number with no type takes one from its first use that fixes it. `let i = 0;` followed by `i < Vec.len(v)` makes `i` a `usize`, because `Vec.len` gives a `usize`.

To see what the compiler inferred, rest the pointer on the name in your editor, as in chapter 1.

## `if`

An `if` runs a block when a condition is true. The condition goes in parentheses, and it must be a `bool`:

```struck
let main() {
  let temperature = 31;
  if (temperature > 30) {
    print("hot");
  }
  else {
    print("not hot");
  }
}
```

An `if` with an `else` can also give a value. Each branch ends with the value, without a `;`, and both branches must have the same type:

```struck
let main() {
  let n = 7;
  let tens = if (n > 5) { 10 } else { 1 };
  print("{tens}");
}
```

To test several cases, write `else if` between the branches. The tests run in order, and the first that holds picks its branch:

```struck
let main() {
  let temperature = 18;

  if (temperature < 0) {
    print("freezing");
  }
  else if (temperature < 15) {
    print("cold");
  }
  else {
    print("mild or hot");
  }
}
```

It prints `mild or hot`. A chain gives a value too, when it ends in `else`:

```struck
let main() {
  let n = -4;
  let sign = if (n < 0) { -1 } else if (n == 0) { 0 } else { 1 };
  print("{sign}");
}
```

It prints `-1`. Struck has no `?:`: a value is chosen with `if`. To choose by the shape of a value, use `match` (chapter 4).

## `while` and `for`

`while` repeats a block while its condition is true:

```struck
let main() {
  let mut countdown = 3;
  while (countdown > 0) {
    print("{countdown}");
    countdown -= 1;
  }
}
```

It prints `3`, `2` and `1`, each on its own line.

`for … in` runs a block once for each value of a range or a collection. `1..5` counts from 1 up to 5, without the 5:

```struck
let main() {
  let mut sum = 0;
  for (let n in 1..5) {
    sum += n;
  }
  print("sum = {sum}");
}
```

It prints `sum = 10`. Chapter 7 loops over lists the same way.

A `for` can also count the way C does, with a start, a condition and a step:

```struck
let main() {
  for (let mut i = 0; i < 3; i = i + 1) {
    print("i = {i}");
  }
}
```

Struck has no `break` or `continue`. A loop that must stop early becomes a function that returns from inside it (chapter 3), and chapter 9 shows `find` and `any`, which stop at the first match.

### How deep blocks go

Each `if`, `else` and loop body inside another is one level deeper. A function whose blocks nest 4 or 5 levels deep gets the warning W0003, and one deeper than 5 is the error P0027. Join conditions with `&&`, return early, or move the inner part into its own function.

## Exercise

Write a program that prints the numbers from 1 to 15, one per line. Print `fizz` in place of each multiple of 3, `buzz` in place of each multiple of 5, and `fizzbuzz` in place of each multiple of both.

Use a `for` over a range and four `if`s, one for each kind of line, each with conditions joined by `&&`. `n % 3 == 0` tests for a multiple of 3. `print("{n}")` prints the number.

## See also

- [06 §15.09.03 Number types and literals](../design/06-syntax/15.09-explicit-conversions/15.09.03-number-types-and-literals.md): every number type and literal.
- [06 §15.09.04 Arithmetic and overflow](../design/06-syntax/15.09-explicit-conversions/15.09.04-arithmetic-and-overflow.md): what overflow does, and the named alternatives.
- [06 §15.03 Blocks, records and declarations](../design/06-syntax/15.03-blocks-records-and-declarations.md): `let`, `let mut` and shadowing.
- [06 §15.10 Control flow](../design/06-syntax/15.10-control-flow.md): `if`, `else if`, `while` and `for`.
- [06 §15.17 Block nesting](../design/06-syntax/15.17-block-nesting.md): the nesting limits.
