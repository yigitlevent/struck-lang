# calculator — agent guide

This is a Struck project. Struck is a statically typed systems language without a garbage collector: every value has one owner, borrows are checked when the code compiles, and the compiler reports every rule it enforces as a diagnostic with a code.

## Commands

- `struck check`: check the project. Run it after every change and fix every error before going on.
- `struck check --json`: the same check as JSON, with each diagnostic's code, rule, range and repairs.
- `struck explain <CODE>`: what a diagnostic code means and how to fix it, such as `struck explain O0001`.
- `struck run <script>`: run a script from `struck.json`'s `scripts`.
- `struck --stdio`: the semantic API (SAI) as JSON-RPC on stdin/stdout, for symbol, type and layout queries.

## Layout

- `types/<module>.srd` declares a module's types and its methods' signatures.
- `src/<module>.sr` holds the module's code: function and method bodies.
- `types/main.srd` and `src/main.sr` are both module `main`.
- `struck.json` is the manifest. A `"binary"` project needs `let main` in `src/main.sr`.

## Records, unions and methods

Types and method signatures go in `types/main.srd`. A record has named fields; a union has variants:

```struck-types
type Point = { x: i32; y: i32; }
type Shape = | Circle { radius: i32 } | Square { side: i32 } | Empty;
impl Point = {
    let moveBy(this: &mut Self, dx: i32): unit;
    let sum(this: &Self): i32;
}
```

The method bodies go in `src/main.sr`. `this: &Self` reads the value; `this: &mut Self` may change it:

```struck
impl Point = {
    let moveBy(this: &mut Self, dx: i32) {
        this.x = this.x + dx;
    }
    let sum(this: &Self): i32 {
        return this.x + this.y;
    }
}
```

## `match`

`match` must cover every variant. Each arm is a block, and the match is an expression:

```struck
let area(shape: Shape): i32 {
    return match (shape) {
        Circle { radius } => { 3 * radius * radius }
        Square { side } => { side * side }
        Empty => { 0 }
    };
}
```

## Ownership and borrowing

- Passing a value by value moves it: the caller can't use it afterward (O0001). Types that are `Copy`, such as `i32`, are copied instead.
- `&value` lends the value for reading, `&mut value` for changing it; the value must be declared `let mut`. While it is lent mutably, nothing else may use it (O0004).
- A function's effects (`alloc`, `io`, …) are computed from its body: don't write `@effects` on a function or test with a body (W0006). It is written only where there is no body to read: a trait method, an `Fn` bound, an `extern` item.
- Collection operations are called through their type: `Vec.push(&mut values, 4)`. A pipeline stage leaves the type out: `values |> len()` calls `Vec.len` (06 §15.08 "Pipeline-directed names").

```struck
let consume(point: Point): i32 {
    return point.x;
}

let inspect(point: &Point): i32 {
    return point.sum();
}

let firstOr(values: &Vec<i32>, fallback: i32): i32 {
    return match (Vec.get(values, 0)) {
        Option.Some { value } => { *value }
        Option.None => { fallback }
    };
}

let example(): i32 {
    let mut point: Point = Point { x: 1; y: 2 };
    point.moveBy(3);
    let seen = inspect(&point);
    let taken = consume(point);
    let mut values: Vec<i32> = Vec.new();
    Vec.push(&mut values, 4);
    return seen + taken + area(Shape.Square { side: 2 }) + firstOr(&values, 0);
}
```

After `consume(point)`, `point` has moved, so `point.sum()` there would be O0001.

## When a check fails

1. Read the code and the range: `struck check` prints `path:line:column: error[CODE]: message`.
2. Run `struck explain CODE` for the rule and its usual fixes.
3. Prefer the repairs `struck check --json` lists; they are the compiler's own.
