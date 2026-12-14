# 14. Tests

In this chapter you write tests, run them with `struck test`, and see which of them `struck check` runs by itself. You also learn how to test a function that prints or allocates.

## `test` blocks and `assert`

A test is a name and a body. It lives in a file below `tests/`, named like the module it tests, `tests/main.tests.sr` for `src/main.sr`. `struck init` writes one.

Here is a program with a function worth testing. `clamp` keeps a number between two limits, and `percent` uses it:

```struck id=percent
let clamp(value: i32, low: i32, high: i32): i32 {
  if (value < low) { return low; }
  if (value > high) { return high; }
  return value;
}

export let percent(value: i32): i32 {
  return clamp(value, 0, 100);
}

let main() {
  let p = percent(140);
  print("{p}%");
}
```

And its tests:

```struck-tests uses=percent
test "clamp keeps a value in range" {
  assert(clamp(5, 0, 10) == 5);
}

test "clamp stops at the edges" {
  assert(clamp(-3, 0, 10) == 0);
  assert(clamp(30, 0, 10) == 10);
}

test "percent caps at 100" {
  assert(percent(140) == 100);
}
```

Line by line:

1. **`test "name" { … }`** declares one test. The name is any text, so it can read as a sentence. Nothing calls a test: the tools find them.
2. **`assert(condition);`** checks one claim. A test passes when its body finishes, and fails when an `assert` is false. A false `assert` ends the test, so the second `assert` of "clamp stops at the edges" runs only if the first holds.
3. **A test file sees its module.** `tests/main.tests.sr` sees every name of `src/main.sr`, `clamp` included, though `clamp` isn't exported, and the private fields of its types (chapter 13). You write no `import`. This is why a test can check a helper that the rest of the program can't reach.
4. **`assert` exists only in tests.** In `src/` it is R0005, an undeclared name:

```struck
let main() {
  assert(1 == 1); // R0005
}
```

```text
src/main.sr:2:3: error[R0005]: name `assert` is not declared
```

And a `test` written in `src/` is R0025, since tests live in `tests/`:

```struck
test "in the wrong place" { // R0025
}

let main() {}
```

```text
src/main.sr:1:1: error[R0025]: test "in the wrong place" is outside `tests/`; tests live in `tests/**/*.tests.sr`
```

A test file with another name, such as `tests/limits.tests.sr`, mirrors no module. It sees only what it imports, as any module does:

```struck-tests file=tests/limits.tests.sr uses=percent
import main(percent);

test "percent never goes below 0" {
  assert(percent(-5) == 0);
}
```

Here `clamp` would be R0005, because `main` doesn't export it. A helper written in one test file isn't visible in another.

## `struck test`

`struck test` checks the project, then runs every test:

```sh
struck test
```

```text
ran 3 · failed 0 · not run 0
```

Change `percent` so that it returns the wrong thing, or write a wrong test:

```struck-tests uses=percent
test "percent of a small value" {
  assert(percent(5) == 50); // V0001
}
```

```sh
struck test
```

```text
FAIL tests/main.tests.sr:1 "percent of a small value"
  assert(percent(5) == 50)
         left:  5
         right: 50

ran 1 · failed 1 · not run 0
```

A failure gives:

| Part | Meaning |
| --- | --- |
| `FAIL tests/main.tests.sr:1` | The test file and the line of the `test`. |
| `assert(…)` | The `assert` that was false, as written. |
| `left:` and `right:` | When the condition is a comparison (`==`, `<` and the others), the value of each side. Each side runs once. |
| `ran 1 · failed 1 · not run 0` | The counts. |

A condition that is not a comparison gives the place alone. If the test printed something before it failed, the lines follow, under `printed:`.

`struck test` exits with 0 when every test passed and with 1 when one failed or the check found an error, so a script or a build server can use it. To run one file or folder, name it: `struck test tests/limits.tests.sr`. `--json` prints the same result as one object:

```json
{"diagnostics":[],"tests":[{"name":"percent of a small value","path":"tests/main.tests.sr","line":1,"outcome":"failed","report":"assert failed at tests/main.tests.sr:2:3: left 5, right 50","left":"5","right":"50","printed":[]}],"ran":1,"failed":1,"not_run":0}
```

The tests run in the reference interpreter, not in a compiled program, so there is no build to wait for. A test that calls C (chapter 17) can't run there. It is listed as `not run`, with the reason.

## Tests that `struck check` runs

The failing test above also fails `struck check`:

```text
tests/main.tests.sr:2:3: error[V0001]: assert failed: left 5, right 50
1 error
```

The pin `// V0001` in the example above is on the line of the `assert`, which is where the check reports it. `struck check` runs every **pure** test once the project has no other error. A test is pure when its body has no effects (chapter 10), or only `panic`. A false `assert` is V0001, at the `assert`. A test that aborts is V0002, at the abort:

```struck id=overflow uses=overflowTest
let square(x: i32): i32 {
  return x * x; // V0002
}

let main() {}
```

```struck-tests id=overflowTest uses=overflow
test "square of the largest i32" {
  assert(square(2147483647) > 0);
}
```

```text
src/main.sr:2:10: error[V0002]: the test aborted: overflow
1 error
```

So a broken test is an error like a type error: the editor underlines it, and a coding agent that runs `struck check` after each edit learns at once that its change broke a test (chapter 15).

A check must stay fast, so it limits a test: a million steps for one test, ten million for all pure tests together, and 500 nested calls. A test past a limit is no failure. The check leaves it to `struck test`, and says so:

```text
no errors
1 test left to `struck test`
```

## Testing a function that has effects

A test that prints, allocates or does IO has effects, and `struck check` leaves it to `struck test`. The compiler works the effects out from the body, so you don't write them on a test.

A function that builds text allocates, and one that prints does IO:

```struck-types
type Rect = {
  pub width: i32;
  pub height: i32;
}
```

```struck id=report
let describe(rect: Rect): String {
  let a = rect.width * rect.height;
  return "area {a}";
}

let announce(rect: Rect) {
  let text = describe(rect);
  print(text);
}

let main() {
  announce(Rect { width: 3; height: 4 });
}
```

`struck explain symbol` shows what the compiler found:

```sh
struck explain symbol describe
struck explain symbol announce
```

```text
main:describe(rect: main:Rect): String<Global>
effects: alloc
main:announce(rect: main:Rect): unit
effects: alloc, io
```

Test both:

```struck-tests uses=report
test "describe builds the text" {
  assert(describe(Rect { width: 3; height: 4 }) == "area 12");
}

test "announce prints" {
  announce(Rect { width: 1; height: 2 });
}
```

`struck test` prints `ran 2 · failed 0 · not run 0`. The second test has no `assert`: it passes if `announce` finishes without aborting. What it printed is kept, and shown only when the test fails.

Both tests have effects, so `struck check` doesn't run them. Write `"area 13"` in the first, and `struck check` still says `no errors`; `struck test` finds it:

```text
FAIL tests/main.tests.sr:1 "describe builds the text"
  assert(describe(Rect { width: 3; height: 4 }) == "area 13")
         left:  "area 12"
         right: "area 13"

ran 2 · failed 1 · not run 0
```

The way to get more tests into `struck check` is the way you would structure the program anyway: keep the computing in a pure function and the effect at the edge. `describe` allocates, but a function that returns a number is pure, and so is its test. Put the arithmetic in `area(rect): i32`, test that, and leave `announce` for one test of `struck test`.

A test has no setup or cleanup hooks. Setup is a helper function that you call at the top of each test, and a value that the test owns is dropped when the test ends, as in any function (chapter 5).

## For Rust and C programmers

In Rust, `#[test]` goes next to the code, in the same file, and `cargo test` compiles and runs them. In Struck, tests are in their own tree, `tests/`, and `struck check` runs the pure ones in the interpreter, so there is no separate build. In C there is no standard way; a test is a program with its own `main`. Here a test is a name and a body, and the tool runs it.

## Exercise

1. In a new project, write `percent` and the tests of this chapter. Run `struck test`.
2. Break `clamp` by swapping `low` and `high` in one `return`. Read the report: which test failed, and what are `left` and `right`?
3. Run `struck check`. Which diagnostic do you get, and on which line?
4. Add a test that builds a `String` and compares it to a literal. Make it fail, and see that `struck check` says `no errors` while `struck test` fails. Why?

## See also

- [05 §13.08 Verification contracts](../design/05-tooling/13.08-verification-contracts.md): `assert`, pure tests in every check and their limits.
- [05 §14.01.03 `struck test`](../design/05-tooling/14.01-command-line-interface/14.01.03-struck-test.md): options, output and `--json`.
- [06 §15.12 Modules, visibility and imports](../design/06-syntax/15.12-modules-visibility-and-imports.md): which names a test file sees.
- [03 §09.03 Pure functions and effects](../design/03-functional/09.03-pure-functions-and-effects/index.md): how a function's effects are worked out.
