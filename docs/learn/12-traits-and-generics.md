# 12. Traits and generics

In this chapter you write code that works for more than one type. You write a generic function, declare a trait and implement it for your types, say what a type parameter must be able to do, give your types the operators `+`, `==` and `<`, and choose a value's type at run time with `dyn`.

The examples use these types:

```struck-types
type Pair<T> = {
  first: T;
  second: T;
}

type Circle = {
  radius: f32;
}

type Square = {
  side: f32;
}
```

## A generic function

A function that only moves values around doesn't need to know their type. Name the type with a parameter in angle brackets:

```struck
let swap<T>(move pair: Pair<T>): Pair<T> {
  return Pair { first: pair.second; second: pair.first };
}

let main() {
  let numbers = swap(Pair { first: 1; second: 2 });
  let words = swap(Pair { first: String.from("a"); second: String.from("b") });
  print("{numbers.first} {words.first}");
}
```

It prints `2 b`. `T` stands for one type, the same everywhere in the signature. The compiler works out `T` from the arguments: `i32` for the first call, `String` for the second. When it can't, write it after `::`, as in `swap::<String>(…)`.

A generic type, such as `Pair<T>`, is written the same way. `Vec<T>` and `Option<T>` are generic types of the standard library.

There is no cost at run time. The compiler makes one copy of `swap` for each type it is used with, so each copy is as fast as one you wrote by hand.

> **For Rust programmers:** this is monomorphization, as in Rust. **For C programmers:** it is what a macro would give you, with the types checked once, where the function is written.

## Traits and `impl`

A trait names what a type can do. It lists methods without bodies. A type that implements the trait has a body for each:

```struck-types
trait Shape = {
  let area(this): f32;
  let doubled(this): f32 { return this.area() * 2.0; }
}

impl Circle = {
  when Shape;
}

impl Square = {
  when Shape;
}
```

The trait goes in `types/main.srd`, with the `impl` that says which types have it. A `when Shape;` section in the `impl` is a promise of the bodies, which go in `src/main.sr`:

```struck
impl Circle = {
  when Shape {
    let area(this) { return 3.0 * this.radius * this.radius; }
  }
}

impl Square = {
  when Shape {
    let area(this) { return this.side * this.side; }
  }
}

```

Then call them:

```struck
let main() {
  let circle = Circle { radius: 2.0 };
  let square = Square { side: 3.0 };
  print("{circle.area()} {Square.area(square)} {circle.doubled()}");
}
```

It prints `12.0 9.0 24.0`.

1. **`this`** is the value the method is called on. A bare `this` reads it; `mut this` changes it.
2. **A call** is written `circle.area()`, or `Square.area(square)` as for any function of a type.
3. **A body in the trait** is a default. `doubled` has one, so neither `impl` writes it, and `circle.doubled()` runs the trait's body with the circle's `area`.

An `impl` that leaves out a method that has no default is T0040, at the `impl`:

```struck-types alone
type Triangle = {
  base: f32;
  height: f32;
}

trait Measure = {
  let area(this): f32;
  let perimeter(this): f32;
}

impl Triangle = { // T0040
  when Measure;
}
```

Write `perimeter` in the `impl`'s `when Measure { … }` section, and the error is gone.

An `impl` may write only the methods its trait declares (T0041), each with the trait's signature (T0042).

> **For Rust programmers:** a trait is a trait, and `when Shape` is `impl Shape for Circle`. The `.srd` file holds the signatures and `.sr` the bodies, as for any method (chapter 4). **For C programmers:** a trait is a set of functions that every type in it provides, checked at compile time.

## Bounds

A generic function can call a method only if it says so. A bound, `T: Shape`, says that `T` must have the trait:

```struck
let totalArea<T: Shape>(items: Slice<T>): f32 {
  let mut sum = 0.0;
  for (let item in items) {
    sum += item.area();
  }
  return sum;
}

let main() {
  let circles = Vec.from([Circle { radius: 1.0 }, Circle { radius: 2.0 }]);
  print("{totalArea(circles)}");
}
```

It prints `15.0`. The function works for a list of any one type that has `Shape`.

Without the bound, the body may not call `area`. That is T0036, at the call:

```struck
let totalArea<T>(items: Slice<T>): f32 {
  let mut sum = 0.0;
  for (let item in items) {
    sum += item.area(); // T0036
  }
  return sum;
}
```

```text
src/main.sr:4:12: error[T0036]: `T` has no method `area`: none of its bounds declares it; add the bound `T: Shape`
```

The message names the bound to add. The check happens once, where the function is written, so an error never shows up inside a copy for one type.

The other side of a bound is the call. A type that doesn't have the trait can't be passed, and that is T0037:

```struck
let totalArea<T: Shape>(items: Slice<T>): f32 {
  let mut sum = 0.0;
  for (let item in items) {
    sum += item.area();
  }
  return sum;
}

let main() {
  let numbers = Vec.from([1, 2, 3]);
  print("{totalArea(numbers)}"); // T0037
}
```

```text
src/main.sr:11:11: error[T0037]: `i32` does not satisfy the bound `T: Shape` of `totalArea`
```

Join bounds with `+`: `T: Ord + Copy` is a type that can be compared and copied. The traits of the standard library work the same way, and the next section uses them.

## Operators: `Add`, `Eq`, `Ord`

The operators of the language are traits, and your types can have them. You can't add new operator symbols, only give the existing ones to a type.

| Operators | Trait |
| --- | --- |
| `+` `-` `*` `/` `%` | `Add`, `Sub`, `Mul`, `Div`, `Rem` |
| `==` `!=` | `Eq` |
| `<` `<=` `>` `>=` | `Ord` |

A record has `Eq`, `Ord` and `Show` with nothing written. They compare field by field in the order the fields are declared, and `Show` is what `print` uses:

```struck-types
type Money = {
  cents: i32;
}

impl Money = {
  when Copy;
  when Add {
    type Output = Money;
  }
}
```

```struck
impl Money = {
  when Add {
    let add(this, other) {
      return Money { cents: this.cents + other.cents };
    }
  }
}
```

Then use the operators:

```struck
let larger<T: Ord + Copy>(a: T, b: T): T {
  return if (a > b) { a } else { b };
}

let main() {
  let price = Money { cents: 150 };
  let tip = Money { cents: 275 };
  let total = price + tip;
  let biggest = larger(price, tip);
  print("{total.cents} {price == tip} {price < tip} {biggest}");
}
```

It prints `425 false true Money { cents: 275 }`.

1. **`when Copy;`** lets `price` be used again after `price + tip`. Without it, `+` takes its operands by value, and moves them.
2. **`when Add { type Output = Money; }`** says what `+` gives. The body of `add` takes `this` and `other` and returns it.
3. **`==` and `<`** need nothing here: `Money` has them from its fields.
4. **`larger`** is generic over any type with `Ord`, so it takes `Money` or `i32` or `f64`. Numbers have all of these traits built in.

An operator on a type that doesn't have it is T0051:

```struck
let main() {
  let price = Money { cents: 150 };
  let cut = price - price; // T0051
}
```

```text
src/main.sr:3:13: error[T0051]: `main:Money` has no `Sub` impl, so `-` is not defined for it; add `when Sub` to `main:Money`'s block
```

To change how a type compares, write its trait. A chore is ranked by its priority alone:

```struck-types
type Chore = {
  priority: i32;
  name: String;
}

impl Chore = {
  when Ord;
}
```

```struck
impl Chore = {
  when Ord {
    let cmp(this, other) {
      return this.priority.cmp(other.priority);
    }
  }
}
```

```struck
let main() {
  let urgent = Chore { priority: 1; name: String.from("fix") };
  let later = Chore { priority: 5; name: String.from("tidy") };
  print("{urgent < later} {later < urgent}");
}
```

It prints `true false`. `cmp` gives an `Ordering`: `Less`, `Equal` or `Greater`. `<` and the other three operators are built on it.

## `dyn`: a choice made at run time

A generic function has one type for each call. A list of circles and squares together has no one type, so `totalArea` can't take it. For that, a `dyn Shape` is a value of any type that has the trait, with the type known only at run time.

A trait must say it allows this, with `@dyn`, because each call through a `dyn` costs a lookup that a generic call doesn't. Declare it before the trait:

```struck-types
@dyn
trait Draw = {
  let size(this): f32;
}

impl Circle = {
  when Draw;
}

impl Square = {
  when Draw;
}
```

```struck
impl Circle = {
  when Draw {
    let size(this) { return this.radius; }
  }
}

impl Square = {
  when Draw {
    let size(this) { return this.side; }
  }
}
```

Then a function that takes a list of boxes, and a `main` that fills it:

```struck
let largest(shapes: Slice<Box<dyn Draw>>): f32 {
  let mut best = 0.0;
  for (let shape in shapes) {
    let size = shape.size();
    best = if (size > best) { size } else { best };
  }
  return best;
}

let main() {
  let mut shapes: Vec<Box<dyn Draw>> = Vec.new();
  Vec.push(mut shapes, Box.new(Circle { radius: 1.5 }));
  Vec.push(mut shapes, Box.new(Square { side: 4.0 }));
  print("{largest(shapes)}");
}
```

It prints `4.0`. `Box<dyn Draw>` is an owning pointer to a value of some type with `Draw`, as chapter 7 showed for `Box`. The list holds a circle and a square, and `shape.size()` runs the method of whichever one it is.

A `dyn Draw` has no size of its own, so a parameter can have the type, but a `let` can't (T0049):

```struck
let main() {
  let circle = Circle { radius: 1.0 };
  let shape: dyn Draw = circle; // T0049
}
```

```text
src/main.sr:3:14: error[T0049]: a `dyn Draw` has no size of its own; take it as a read or `mut` parameter, or own it as `Box<dyn Draw>`
```

Use generics when one type is enough, which is most of the time, and `dyn` when one list or one field must hold several types.

## Exercise

Add a type `Triangle { base: f32; height: f32 }` and give it `Draw`, with `size` the height. Put one in the list from the last example and print the largest size.

Then change `largest` to be generic, `largest<T: Draw>(shapes: Slice<T>)`, and read the error when `main` passes a list of boxes.

## See also

- [01 §05.04.01 Traits and impls](../design/01-foundation/05.04-traits-and-dispatch/05.04.01-traits-and-impls.md): declaring and implementing a trait.
- [01 §05.04.02 Operators](../design/01-foundation/05.04-traits-and-dispatch/05.04.02-operators.md): the operator traits.
- [01 §05.04.05 `dyn`](../design/01-foundation/05.04-traits-and-dispatch/05.04.05-dyn.md): dynamic dispatch.
