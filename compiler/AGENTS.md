# compiler — agent guide

This is a Struck project. Struck is a statically typed systems language without a garbage collector: every value has one owner, borrows are checked when the code compiles, and the compiler reports every rule it enforces as a diagnostic with a code.

## Commands

- `struck check`: check the project. Run it after every change and fix every error before going on.
- `struck check --json`: the same check as JSON, with each diagnostic's code, rule, range and repairs.
- `struck test`: check the project, then run every test and report each failure with what it printed. `struck check` already runs each test with no effects.
- `struck fmt`: lay out every `.sr` and `.srd` file in the one official style; `struck check --format` fails on a file that isn't.
- `struck explain <CODE>`: what a diagnostic code means and how to fix it, such as `struck explain O0001`.
- `struck explain symbol <NAME> --examples`: a function's or method's signature, effects, a usage example the compiler checked, its common mistakes and related symbols, such as `struck explain symbol Vec.push --examples`.
- `struck context <PATH>`: the declarations of a file or folder as written, with each method's `.srd` signature and computed effects as comments; `--symbol NAME`, `--module NAME` or `--changed` select others.
- `struck inspect graph <NAME>`: what a symbol uses and what uses it; `struck inspect performance` lists allocations, dynamic calls and copies.
- `struck api diff <REV>`: the exported API's changes since a git revision, each breaking or compatible.
- `struck test --json`: the test results as JSON.
- `struck test --native <PATH>`: each run builds the whole compiler (~2 min) before its tests start. Give a folder, such as `tests/sai`, to run many files in one build; never loop over files.
- `struck run <script>`: run a script from `struck.json`'s `scripts`.
- `struck --stdio`: the semantic API (SAI) as JSON-RPC on stdin/stdout, for symbol, type and layout queries.

## Layout

- `types/<module>.srd` declares a module's types and its methods' signatures.
- `src/<module>.sr` holds the module's code: function and method bodies.
- `types/main.srd` and `src/main.sr` are both module `main`.
- `tests/<module>.tests.sr` holds the module's tests. It sees the module's names, exported or not, without an import.
- `struck.json` is the manifest. A `"binary"` project needs `let main` in `src/main.sr`.

## Records, unions and methods

Types and method signatures go in `types/main.srd`. A record has named fields; a union has variants:

```struck-types
type Point = {
  x: i32;
  y: i32;
}

type Shape =
  | Circle { radius: i32 }
  | Square { side: i32 }
  | Empty;

impl Point = {
  let moveBy(mut this, dx: i32): unit;
  let sum(this): i32;
}
```

The method bodies go in `src/main.sr`. `this` reads the value; `mut this` may change it:

```struck
impl Point = {
  let moveBy(mut this, dx: i32) {
    this.x = this.x + dx;
  }

  let sum(this): i32 { return this.x + this.y; }
}
```

## `match`

`match` must cover every variant. Each arm starts with `|` and is a block, and the match is an expression:

```struck
let area(shape: Shape): i32 {
  return match (shape) {
    | Circle { radius } => { 3 * radius * radius }
    | Square { side }   => { side * side }
    | Empty             => { 0 }
  };
}
```

## Ownership and borrowing

- A parameter reads its argument. `mut x: T` may change it, and the call writes `mut value`; the value must be declared `let mut`, and while it is lent so, nothing else may use it (O0004).
- `move x: T` takes the value, and the call writes `move value`: the caller can't use it afterward (O0001). Types that are `Copy`, such as `i32`, are copied instead.
- A function's effects (`alloc`, `io`, …) are computed from its body: don't write `@effects` on a function or test with a body (W0006). It is written only where there is no body to read: a trait method, an `Fn` bound, an `extern` item.
- Collection operations are called through their type: `Vec.push(mut values, 4)`, or piped: `values |> Vec.len()`.

```struck
let consume(move point: Point): i32 { return point.x; }

let inspect(point: Point): i32 { return point.sum(); }

let firstOr(values: Vec<i32>, fallback: i32): i32 {
  return match (Vec.get(values, 0)) {
    | Option.Some { value } => { value }
    | Option.None           => { fallback }
  };
}

let example(): i32 {
  let mut point: Point = Point { x: 1; y: 2 };
  point.moveBy(3);
  let seen = inspect(point);
  let taken = consume(move point);
  let mut values: Vec<i32> = Vec.new();
  Vec.push(mut values, 4);
  return seen + taken + area(Shape.Square { side: 2 }) + firstOr(values, 0);
}
```

After `consume(move point)`, `point` has moved, so `point.sum()` there would be O0001.

## Tests

A test is a name and a body in `tests/main.tests.sr`. `assert` takes a condition; when a comparison fails, the report shows both sides. Its effects are computed from its body, as a function's are:

```struck-tests
test "a square's area" {
  assert(area(Shape.Square { side: 3 }) == 9);
}

test "the example adds up" {
  assert(example() == 18);
}
```

## When a check fails

1. Read the code and the range: `struck check` prints `path:line:column: error[CODE]: message`.
2. Run `struck explain CODE` for the rule and its usual fixes.
3. Prefer the repairs `struck check --json` lists; they are the compiler's own.

## Writing Struck

The mistakes that cost the most when porting Rust to this project. Check with `target/fixed/stage2 check --root compiler` from the repository root (build it with `scripts/fixed-point.sh`), not the `struck` on PATH. The editor reformats a file when it is saved, so read it again before an edit. A `continuation.stale` result means a file changed while the check ran: run it again. Add each new pitfall here as one line.

- **Early exits.** There is no `break`, `continue`, `loop`, `?` or prefix `*`.
  - A `let … else` block must leave, with `return` or a `panic`.
  - Inside a loop, use a flag (`let mut more = true; while (more && …) { …; more = Option.isSome(this.takeSymbol(Symbol.Comma)); }`) or a test in the condition (`while (Option.isSome(f())) { let x = Option.unwrap(f()); … }`).
  - In place of `continue`, use an `else` branch. In place of a deep `break`, use a helper method that returns `Option`.
  - `|> try` works only in a function that returns an `Option` or a `Result`.
- **Views and moves.**
  - An `is` binding is a read view (02 §06.01.06).
  - To take the value: `if (Option.isSome(x)) { let v = Option.unwrap(move x); … }`, a `match` on an owned value, or a `let … else` on an owned place.
  - A `mut` binding in a pattern is a writable view, never an owned value. Bind plainly, then `let mut v = x;`.
  - A `match`, `let … else` or `is` on a field of a read value moves its bindings (O0010). Bind the field first: `let kind: View<ExpressionKind> = expression.kind;`, then `match (kind)`.
  - Out of a view, a `String` moves with `.clone()`. The syntax-tree types implement no `Clone`: read them in place, or rebuild the node from its `Copy` fields.
  - To take a part out of a place you can only change, swap something in: `let old = Mem.replace(mut node.kind, ExpressionKind.Placeholder);`.
  - A tuple pattern on a view binds views of its parts: `if (entry is (module, declaration))` reads both, with no `.clone()` of the tuple.
- **Marks.**
  - An argument to a `move` parameter is written `move x` (`this.error(code, message, move range)`, `Vec.push(mut v, move x)`), except a temporary, which takes no mark.
  - `match (move x)` and `return move x` are no forms: write `match (x)` and `return x`.
  - A parameter that is drained is `move mut`.
- **Types.**
  - A string literal is `str`: a `String` parameter takes `String.from("…")`.
  - A local that holds a `str` from a call is a view (O0004): make it a `String`.
  - A function that returns a view writes its return type out: behind a type alias the pinned first compiler gives O0005 (fixed in #24, until a release past 0.5.1 is pinned).
  - A variant value types as its own variant, so give the type when a local is assigned another variant later, or when a literal lists several variants: `let mut form: VariantForm = VariantForm.Named;`, `let operators: Vec<(Symbol, BinaryOperator)> = Vec.from([…]);`.
  - A `for` over an array literal needs the literal bound first: `let prefixes: Array<str, 3> = […];`. So does a `for` over a call's result (T0015): `let names = privateTypes(); for (let name in names)`.
  - A nominal type is built with `.from` (`NodeId.from(n)`).
  - A `dyn Fn` states its effects: `dyn Fn(mut Parser) -> Option<T> @effects(alloc)`.
  - A free function passed to a `dyn Fn` parameter is bound to a local first (`let classify = orOperator; f(classify)`): the pinned first compiler gives O0004 for a bare name (fixed in #23, until a release past 0.5.1 is pinned). A method path (`Parser.parseUnary`) passes as it is.
  - A `Box<T>` reads as its `T`, and there is no way to take the `T` out.
  - An `Rc<T>` reads as its `T` too, but a field of one that a call or `|> try` gives as a temporary doesn't build natively with the pinned first compiler: bind it to a local first (`let sized = this.layout(module, ty) |> try; let size = sized.size;`; fixed in #80, until a release past 0.5.1 is pinned).
  - To pass a `Box<T>` field where a `T` is asked for, bind it to a view first, then clone that: `let inner: View<Type> = result; f(inner.clone())`. `result.clone()` is still a `Box<T>` (T0002).
- **Library gaps.** There is no `usize.max()`. `usize.from` takes no `u32` (T0059): a byte offset becomes a `usize` with `usize.fromLossy`. There is no `Vec.truncate`, `Vec.pop` or `Option.take`: use `Vec.remove`. Consume a `Vec` with `for (let x in Vec.drain(mut v))`. There is no `Result.unwrapErr`: `match` on the result.
- **Native builds.** `struck check` accepts some forms the native backend can't build yet. `==` on a recursive type such as `Json` is one: compare `writeCanonical()` texts, which also ignores key order as `serde_json` does. A static method called through a type alias (`TestListParams.fromJson` for an alias of `TestRunParams`) is another: name the aliased type. `Sequence.collect` is a third: push into a `Vec` in a loop.
- **Tables.** There is no `static`: a Rust `const` table becomes a function that returns it (`manifestFields()`), and an `include_str!` an `Asset.bytes("stl/…")` of a file the manifest's `assets` lists.
- **Tests.** `struck test` starts no process, so a test can't run `git` (`Command` gives `NotFound`), and it can't catch a panic: name what replaces such a test in a comment line that starts with the Rust test's camel-case name (`// rejectsAPanic: not ported, …`). A test that checks source uses `driver:test_helpers` (`checkCodes`, `checkSource`, `checkRoot`), which runs the resolver and the type checker. `struck test <file>` checks the whole project first, so one broken test file stops every run. A test file `tests/<m>.tests.sr` sees the private names of module `<m>`: a local or an import with one of those names gives R0010 (import it `as` another name). `assert` takes the condition alone, no message.
- **Modules.**
  - Every method in `src/<path>.sr` needs its signature in an `impl` block of `types/<path>.srd` (R0014).
  - A submodule (`parser:records`) can't read a private field of its parent's type (R0024): make the field `pub`.
  - A function from another module is imported: `import lexer:part_format(partFormat);`, `import parser(maxNesting);`. No parameter or local may have an imported name (R0010).
- **Syntax.**
  - A statement `match` ends with `};`.
  - `{` in a string literal is `\{`.
  - A string literal can't hold another one inside `{…}` (L0014): bind `textAt(x, "a.b")` to a local first. An identifier can't start with `_`.
  - Words such as `table`, `copy`, `loop`, `clone`, `export`, `schema`, `nominal` and `parallel` are keywords and can't name a local, a method or a file (`parallels.tests.sr`).
  - `_` is no pattern, so a `match` has no catch-all arm: use `is` and `if`/`else`.
