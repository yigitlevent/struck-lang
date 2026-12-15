# 4. Your own types

In this chapter you declare your own types: records that group values, unions that are one of several shapes, and tuples. Then you give a type methods.

## Records

A record groups named values, its fields. Types go in `types/main.srd`:

```struck-types
type Point = {
  x: i32;
  y: i32;
}
```

The code goes in `src/main.sr`:

```struck
let main() {
  let p = Point { x: 3; y: 4 };
  let sum = p.x + p.y;
  print("({p.x}, {p.y}) adds up to {sum}");
}
```

It prints `(3, 4) adds up to 7`.

1. **`type Point = { … }`** declares the record. Each field has a name and a type, and ends with `;`.
2. **`Point { x: 3; y: 4 }`** builds one. Each field is written as `name: value`, separated by `;`.
3. **`p.x`** reads a field.

Every field must be given. A missing one is T0009:

```struck
let main() {
  let p = Point { x: 3 }; // T0009
}
```

```text
src/main.sr:2:11: error[T0009]: record initializer is missing field `y`
```

To change a field, the record must be `let mut`, as any value must:

```struck
let main() {
  let mut p = Point { x: 3; y: 4 };
  p.x = 10;
  print("{p.x}");
}
```

To build a new record from an old one with some fields changed, write the new fields and `...` before the old record:

```struck
let main() {
  let p = Point { x: 3; y: 4 };
  let q: Point = { x: 10; ...p };
  print("({q.x}, {q.y})");
}
```

It prints `(10, 4)`. `q` takes the fields it doesn't write from `p`. After that, `p` has given its fields to `q` and can't be used again. Chapter 5 explains why.

## Unions and their variants

A union is a value that is one of several variants. Each variant can carry its own fields:

```struck-types
type Shape =
  | Circle { radius: i32 }
  | Rect { width: i32; height: i32 }
  | Dot;
```

A `Shape` is a `Circle` with a radius, a `Rect` with a width and a height, or a `Dot` with nothing. You build one by naming the union and the variant:

```struck
let main() {
  let round = Shape.Circle { radius: 2 };
  let box = Shape.Rect { width: 3; height: 5 };
  let mark = Shape.Dot;
}
```

Each of the three has the type `Shape`, so a function that takes a `Shape` takes any of them.

> **For Rust programmers:** a union is an `enum`. **For C programmers:** it is a tagged union, and the compiler checks the tag for you.

## `match`

`match` looks at which variant a value is, and runs the arm for it:

```struck
let area(shape: Shape): i32 {
  return match (shape) {
    | Circle { radius }      => { 3 * radius * radius }
    | Rect { width, height } => { width * height }
    | Dot                    => { 0 }
  };
}

let main() {
  let a = area(Shape.Rect { width: 3; height: 5 });
  let b = area(Shape.Circle { radius: 2 });
  let c = area(Shape.Dot);
  print("{a} {b} {c}");
}
```

It prints `15 12 0`.

1. **Each arm** is a pattern, `=>`, and a block. The block ends with the arm's value, without a `;`, as an `if`'s branch does.
2. **`Circle { radius }`** matches a circle and names its field `radius` inside the arm.
3. **The `match` gives a value**, the value of the arm that ran, so `return match (…) { … };` returns it.

### Every variant has an arm

A `match` must cover every variant. One that leaves a variant out is T0025:

```struck
let area(shape: Shape): i32 {
  return match (shape) { // T0025
    | Circle { radius } => { 3 * radius * radius }
    | Dot               => { 0 }
  };
}
```

```text
src/main.sr:2:17: error[T0025]: match expression is not exhaustive: missing `Rect`
```

There is no catch-all arm such as `_ =>`: `_` alone is not a pattern (P0016). So when you add a variant to a union, every `match` that doesn't handle it becomes an error, and the compiler lists each one for you.

For the same reason, a `match` on a number or on text is never complete. Test those with `if` and `else if`.

### More patterns

```struck
let describe(shape: Shape): str {
  return match (shape) {
    | Circle { radius } if (radius > 10) => { "a big circle" }
    | Circle { radius: _ }               => { "a circle" }
    | Rect { width, height: _ }          => { "a rectangle" }
    | Dot                                => { "a dot" }
  };
}

let main() {
  let word = describe(Shape.Circle { radius: 20 });
  print(word);
}
```

It prints `a big circle`.

- **`if (…)` after a pattern** is a guard: the arm runs only when the condition is true too. An arm with a guard doesn't count toward covering its variant, so `Circle { radius: _ }` covers the circles it leaves.
- **`_` in place of a field's name** matches any value and names nothing.
- **Arms are tried in order**, so the guarded arm must come first.

## Tuples

A tuple groups values without names. Its type lists the types in parentheses:

```struck
let minMax(a: i32, b: i32): (i32, i32) {
  return if (a < b) { (a, b) } else { (b, a) };
}

let main() {
  let (low, high) = minMax(9, 4);
  print("{low} {high}");
}
```

It prints `4 9`. `let (low, high) = …` takes the tuple apart into two names.

A tuple suits a short-lived pair, such as a function's two results. When the values have meanings worth naming, or travel far, a record says more: `p.x` reads better than a position in a tuple.

## Methods with `impl`

A method is a function that belongs to a type. Its signature goes in `types/main.srd`, in an `impl` beside the type:

```struck-types
type Point = {
  x: i32;
  y: i32;
}

impl Point = {
  let origin(): Point;
  let moveBy(mut this, dx: i32, dy: i32): unit;
  let sum(this): i32;
}
```

Its body goes in `src/main.sr`, in an `impl` of the same type:

```struck
impl Point = {
  let origin(): Point { return Point { x: 0; y: 0 }; }

  let moveBy(mut this, dx: i32, dy: i32) {
    this.x = this.x + dx;
    this.y = this.y + dy;
  }

  let sum(this): i32 { return this.x + this.y; }
}

let main() {
  let mut p = Point.origin();
  p.moveBy(3, 4);
  let total = p.sum();
  print("{total}");
}
```

It prints `7`.

| Method | First parameter | Called as | It can |
| --- | --- | --- | --- |
| `sum` | `this` | `p.sum()` | read the value |
| `moveBy` | `mut this` | `p.moveBy(3, 4)` | change the value; `p` must be `let mut` |
| `origin` | none | `Point.origin()` | make a value; there is no value to call it on |

`: unit` in a signature means "no result". The body leaves it out, as `main` does.

A method with `mut this` changes the value it is called on, so that value must be `let mut`. Calling `moveBy` on a plain `let` is T0073:

```struck
let main() {
  let p = Point.origin();
  p.moveBy(3, 4); // T0073
}
```

`this` and `mut this` are the first of the modes you will meet: whether a function reads a value, changes it or takes it. Chapter 5 is about them.

## Exercise

Declare a union `Coin` with the variants `Penny`, `Nickel`, `Dime` and `Quarter`, and a function `cents(coin: Coin): i32` that uses `match` to give 1, 5, 10 or 25. Print the total of one of each.

Then add a variant `Dollar`, run `struck check`, and read the error before you add its arm.

## See also

- [06 §15.03 Blocks, records and declarations](../design/06-syntax/15.03-blocks-records-and-declarations.md): records, record literals and `...`.
- [06 §15.05.01 Unions](../design/06-syntax/15.05-types-variants-and-exhaustive-matching/15.05.01-unions.md): every kind of variant.
- [06 §15.05.02 Matching and patterns](../design/06-syntax/15.05-types-variants-and-exhaustive-matching/15.05.02-matching-and-patterns.md): patterns, guards, tuples and exhaustiveness.
- [06 §15.06 Type methods and `impl`](../design/06-syntax/15.06-type-methods-and-impl.md): methods, `this` and `mut this`.
