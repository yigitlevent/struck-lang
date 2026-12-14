# 1. A first project

In this chapter you create a project, make it print two lines, and read the first errors the compiler gives you.

## What `struck init` writes

`struck init` creates a folder with everything a program needs:

```sh
struck init hello
cd hello
```

| File | What it holds |
| --- | --- |
| `struck.json` | The manifest: the project's name, its kind (`binary`, a program you run), its target and its scripts. |
| `types/main.srd` | The types of module `main`. Empty for now. |
| `src/main.sr` | The code of module `main`, with `let main() {}`. |
| `tests/main.tests.sr` | The module's tests. Chapter 14 covers them. |
| `AGENTS.md` | A short guide to the language for a coding agent. Chapter 15 covers it. |
| `struck-lock.json` | The exact versions of the dependencies. Chapter 13 covers it. |
| `assets/` | Files a program can carry inside it, such as images. It starts with the Struck icon, which the program leaves out until `struck.json`'s `assets` names it. |
| `.gitignore` | Keeps `.out/`, where `struck build` writes the program, out of git. |

A module is two files with the same name: `types/main.srd` says what exists, and `src/main.sr` says what it does. Chapter 3 shows why. In this chapter all the code goes in `src/main.sr`.

## Check, build, run

Three commands take a project from text to a running program:

| Command | What it does |
| --- | --- |
| `struck check` | Checks every file and prints the errors. It builds nothing, so it is fast: run it after every change. |
| `struck build` | Checks, then compiles the program into `.out/<target>/debug/`. |
| `struck run start` | Runs the `start` script from `struck.json`, which builds the program and runs it. |

`struck run` runs a script that `struck.json` names, not the program itself. The two scripts `struck init` writes are `check` and `start`, and you can add your own.

Run `struck check` now. It prints `no errors`. `struck run start` builds an empty program, which prints nothing.

## `main`, `print` and text with parts

Replace `src/main.sr` with this:

```struck
let main() {
  let name = "Ada";
  let year = 1843;
  print("Hello, {name}!");
  print("{name} wrote the first program in {year}.");
}
```

`struck run start` prints:

```text
Hello, Ada!
Ada wrote the first program in 1843.
```

Line by line:

1. **`let main() { … }`** declares the function `main`. A program starts there. `let` declares a function as well as a value, and chapter 3 says more about functions.
2. **`let name = "Ada";`** binds the name `name` to a text value. You don't write the type: the compiler works out that `name` is text and `year` is a number. Chapter 2 shows which types these are.
3. **`"Hello, {name}!"`** is a string with a part. The text between `{` and `}` is an expression, and its value goes in its place. A part can hold any expression, such as `{year + 1}`.
4. **`print("Hello, {name}!");`** writes the text and a line end. The string with parts builds new text, which `print` reads and the program then frees.

Every statement ends with `;`.

## Reading a diagnostic

Change the line that binds `year` so the number is written as text:

```struck
let main() {
  let year: i32 = "1843"; // T0002
}
```

`: i32` states the type: `year` is a 32-bit integer. `struck check` prints:

```text
src/main.sr:2:19: error[T0002]: expression context expected `i32`, found `str`
1 error
```

Every diagnostic has the same parts:

| Part | Here | Meaning |
| --- | --- | --- |
| Place | `src/main.sr:2:19` | File, line and column of the text it is about. Column 19 is the `"` of `"1843"`. |
| Severity | `error` | An error stops the build. A `warning` doesn't. |
| Code | `T0002` | Which rule the program breaks. The letter is the stage that found it: `T` the type checker, `R` names, `P` the parser, `O` ownership. |
| Message | `expected i32, found str` | What is wrong in this program. |

The code names exactly one rule. To read it:

```sh
struck explain T0002
```

```text
T0002: Type mismatch
rule: type.mismatch

The expression's inferred type does not match the type required by its context.
```

Two more you will meet soon. A name that isn't declared is R0005:

```struck
let main() {
  let name = "Ada";
  print(nam); // R0005
}
```

```text
src/main.sr:3:9: error[R0005]: name `nam` is not declared
```

A missing `;` is P0001, a parse error. The compiler notices it at the next token, so the column points at the start of the next line.

Appendix C lists the diagnostics you will meet most, with the usual repair for each.

## Ask the compiler: hover in the editor

The compiler knows more than the text shows. You never wrote the type of `name`, but the compiler worked it out, and you can ask for it.

With the extension from `editors/vscode/` installed, open `src/main.sr` and rest the pointer on `name`. The editor shows its type. The editor doesn't work this out itself: it asks `struck`, through the same interface that `struck check` uses. Errors show as underlines in the editor too, with the same codes.

Try it on `greeting` and on `print`. Chapter 15 shows the other questions you can ask.

## Exercise

Write a program that prints:

```text
3 + 4 = 7
```

Bind `3` and `4` to names, and compute the `7` inside a part. Then change one of the numbers to text, as in the `T0002` example, and read the diagnostic before you change it back.

## See also

- [05 §14.01 Command-line interface](../design/05-tooling/14.01-command-line-interface/index.md): every `struck` command.
- [06 §15.09.05 Strings](../design/06-syntax/15.09-explicit-conversions/15.09.05-strings.md): strings with parts.
