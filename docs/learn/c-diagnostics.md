# C. Diagnostics you will meet

This appendix lists the diagnostics a learner meets most, with what each means and the usual repair. The full catalog is in the compiler: `struck explain CODE` prints the rule behind any code, and chapters 1 to 8 show most of these in context.

## How to read a diagnostic

```text
src/main.sr:2:19: error[T0002]: expression context expected `i32`, found `str`
```

The letter of the code says which stage found the mistake, and the stages run in this order:

| Letter | Stage | Finds |
| --- | --- | --- |
| `L` | Lexer | A character, number or string that isn't well formed. |
| `P` | Parser | Code that isn't shaped as the language requires. |
| `R` | Resolver | A name, module or type that can't be found, or is declared twice. |
| `T` | Type checker | Types, arguments, fields, `match` and the marks at a call. |
| `O` | Ownership | A value used after a move, a borrow in conflict, a view that outlives its value. |
| `W` | Lint | Code that is legal but can be better. A warning never stops a build. |

Three habits save most of the time:

1. **Read the first error first.** A mistake early in a file often causes the errors after it. A file that doesn't parse gives the stages after the parser no names to use, so one `P` error can bring `R` errors with it.
2. **Fix by stage.** Lexer errors come before parser errors, and those before type errors. When you see a `P` code and a `T` code, the `P` is the one to fix.
3. **Run `struck fix`.** Where the compiler proved a single repair, `struck fix` writes it. Appendix A shows it.

The examples below are rejected on purpose. The code in a comment names the diagnostic the compiler gives on that line. Types used by the examples are declared once:

```struck-types
type Book = {
  title: String;
  pages: i32;
}

type Shape =
  | Circle { radius: i32 }
  | Square { side: i32 }
```

## Lexer: L

The lexer turns text into words. It stops on a character it can't read.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| L0001 | A character that no token uses. | Delete it, or put it inside a string. |
| L0007 | A string has a line break in it. | Close the string before the end of the line, or write `\n`. |
| L0009 | A character literal such as `'ab'` has more than one character. | Use a string, `"ab"`, or one character. |
| L0014 | A `{` in a string starts a part, and no `}` closes it. | Close the part, or write `\{` for a brace. |

```struck
let main() {
  let n = 5;
  print("n is {n"); // L0014
}
```

```text
src/main.sr:3:15: error[L0014]: this `{` starts a part of the string, but no `}` closes it before the literal ends; write `\{` for a brace
```

## Parser: P

The parser checks that the code has the shape the language gives it.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| P0001 | A token that doesn't fit where it is: a missing `;`, `)` or `}`, or a value `if` with no `else`. | Read the message: it says what was expected. |
| P0013 | A reserved word, such as `type` or `test`, used as a name. | Choose another name. |
| P0024 | A `;` after the `}` of a declaration or a `match` arm. | Delete the `;`. |
| P0031 | `try value` in front of the value. | Write `value \|> try`. `struck fix` does it. |
| P0033 | A function with a result that ends in a value with no `return`. | Write `return value;`. |

The most common is the missing `;`. The compiler notices it at the next token, so the position is the start of the next statement:

```struck
let main() {
  let year = 1843
  print("{year}"); // P0001
}
```

```text
src/main.sr:3:3: error[P0001]: expected `;` after binding declaration
```

A value `if` ends in `else`: `if (a) { 1 } else if (b) { 2 }` as a value is a P0001 at the last `if`. A `match` arm or a declaration that ends in `}` takes no `;`.

A function gives its result only with `return`:

```struck
let double(n: i32): i32 {
  n * 2 // P0033
}
```

```text
src/main.sr:2:3: error[P0033]: a function gives its result only with `return`: write `return …;`
```

A reserved word can't name a value:

```struck
let main() {
  let type = 3; // P0013
}
```

## Resolver: R

The resolver connects each name to its declaration.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| R0001 | Two declarations with one name in a module. | Rename one. |
| R0002 | An `import` names a module that doesn't exist. | Check the path, and that the file is in `src/`. |
| R0003 | The module exists but doesn't declare the imported name. | Check the spelling, and that the declaration is `export`ed. |
| R0004 | The imported name is private. | Add `export` to it. |
| R0005 | A name that isn't declared. | Check the spelling, or declare it. |
| R0007 | A type that isn't declared. | Declare it in `types/*.srd`, or fix the spelling. |
| R0010 | A `let` hides another binding of the same name. | Pick a new name, or assign to the old one with `let mut`. |
| R0024 | A private field read from another module. | Mark the field `pub` in the `.srd`, or add a method. |
| R0031 | A name in the wrong case: a type in camelCase, a function in PascalCase. | Rename it; `struck fix` does it. |

```struck
let main() {
  let name = "Ada";
  print(nam); // R0005
}
```

```text
src/main.sr:3:9: error[R0005]: name `nam` is not declared
```

A type must be declared in `types/main.srd`, not in `src/`:

```struck
let main() {
  let value: Foo = 3; // R0007
}
```

Two bindings of one name in one scope are R0010, so that you cannot change which value a name means by accident:

```struck
let main() {
  let size = 1;
  let size = 2; // R0010
}
```

```struck
let area(w: i32): i32 { return w; }
let area(h: i32): i32 { return h; } // R0001
```

An `import` of a module that isn't there:

```struck
import shapes:area(area); // R0002

let main() {}
```

## Types: T

The type checker is the largest group. Most of its codes say that two types, two counts or two marks differ.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| T0002 | A value has one type where another is required. | Change the value, or write the conversion: types never convert by themselves. |
| T0003 | The compiler can't work out a type. | State it: `let v: Vec<i32> = Vec.new();`. |
| T0004 | A call of something that isn't a function. | Remove the `(…)`, or call a function. |
| T0005 | A call with the wrong number of arguments. | Match the parameters. |
| T0006 | A field that the type doesn't have. | Check the spelling against the `type`. |
| T0009 | A record built without all of its fields. | Give every field. |
| T0011 | A function with a result that can end without `return`. | Return on every path. |
| T0013 | An assignment to a binding that isn't `let mut`. | Declare it `let mut`. |
| T0025 | A `match` that leaves a variant out. | Add the arm the message names. |
| T0029 | A number literal outside its type's range. | Use a bigger type, or a smaller number. |
| T0058 | A `Result` that nothing reads. | Handle it, use `\|> try`, or discard it with `let _ = …;`. |
| T0073 | A `mut this` method called on a value that isn't `let mut`. | Declare the value `let mut`. |
| T0083 | A mark at a call that doesn't match the parameter's mode. | Add or remove `mut` or `move`, as the message says. |

### T0002: a mismatch

The common case, and the one chapter 1 starts with. Both types are in the message:

```struck
let show(n: i32) {
  print("{n}");
}

let main() {
  show("3"); // T0002
}
```

```text
src/main.sr:6:8: error[T0002]: expression context expected `i32`, found `str`
```

Numbers of different types don't mix, and a smaller type doesn't turn into a bigger one by itself:

```struck
let main() {
  let small: u8 = 255;
  let wide: i32 = small; // T0002
}
```

Chapter 2 shows the conversions. An index or a length is a `usize`, so `let n: i32 = Vec.len(v);` is also T0002.

### T0003: not enough to infer from

```struck
let main() {
  let items = Vec.new(); // T0003
}
```

```text
src/main.sr:2:15: error[T0003]: cannot infer the type arguments of `Vec`; give the value a type: `Vec<_, _>`
```

Nothing says what the list holds. Write `let items: Vec<i32> = Vec.new();`, or push an `i32` before anything else needs the type.

### T0005, T0006, T0009: counts and names

```struck
let area(w: i32, h: i32): i32 {
  return w * h;
}

let main() {
  let size = area(3); // T0005
}
```

```struck
let main() {
  let book = Book { title: String.from("Dune") }; // T0009
}
```

```struck
let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  print(book.author); // T0006
}
```

### T0011 and T0013

```struck
let sign(n: i32): i32 { // T0011
  if (n > 0) { return 1; }
}
```

```struck
let main() {
  let total = 0;
  total = 1; // T0013
}
```

### T0025: a `match` that is not complete

```struck
let area(shape: Shape): i32 {
  return match (shape) { // T0025
    | Circle { radius } => { 3 * radius * radius }
  };
}
```

```text
src/main.sr:2:17: error[T0025]: match expression is not exhaustive: missing `Square`
```

There is no catch-all arm, so every variant needs one. When you add a variant to a union, the compiler lists every `match` that needs an arm for it.

### T0083: the mark must match the mode

```struck
let pages(book: Book): i32 {
  return book.pages;
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let count = pages(move book); // T0083
}
```

```text
src/main.sr:7:21: error[T0083]: `move` gives the argument away, and this parameter only reads it: remove `move`
```

Chapter 5 explains the three modes. The same code appears in the other direction, when a parameter is `mut` or `move` and the call has no mark.

### T0058: an unused `Result`

```struck
let parse(text: str): Result<i32, str> {
  return Result.Ok { value: 1 };
}

let main() {
  parse("1"); // T0058
}
```

A `Result` that nobody reads is an error that nobody handled. Chapter 11 shows `try`; `let _ = parse("1");` says you chose to ignore it.

## Ownership: O

Ownership is the part of Struck that is new for most readers. The six codes you meet first cover almost every mistake.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| O0001 | A value is used after it was moved. | Borrow it instead (no `move`), clone it, or don't use it afterwards. |
| O0004 | A value is changed, moved or borrowed while another borrow of it is still in use. | End the first use earlier, or work on a copy. |
| O0005 | A view is returned, or kept, that points at something the function owns or that may outlive its owner. | Return an owned value, or take the owner as a parameter. |
| O0010 | A value is moved out of a list, a view or a reference. | `.clone()` it, or view it with `View<T>`. |
| O0025 | A view of a value made for a statement is kept past it. | Bind the value to a name first. `struck fix` does it. |
| O0008 | A destructor allocates or blocks. | Free what it holds without calling anything that allocates. |

### O0001: use after move

```struck
let main() {
  let first = String.from("Ada");
  let second = first;
  print(first); // O0001
}
```

```text
src/main.sr:4:9: error[O0001]: use of moved value `first`
  = src/main.sr:3:16: the value was moved here
```

`let second = first;` moved the text, and `first` is gone. If both names are needed, `first.clone()` gives `second` a copy. Chapter 5 is about this.

### O0004: a borrow in conflict

```struck
let main() {
  let mut numbers: Vec<i32> = Vec.new();
  let first = Vec.get(numbers, 0);
  Vec.push(mut numbers, 1); // O0004
  print("{first}");
}
```

```text
src/main.sr:4:12: error[O0004]: cannot mutably borrow `numbers` while it is borrowed
  = src/main.sr:3:23: shared borrow begins here
```

`first` views `numbers` and is read on the last line, so `numbers` can't change in between. A borrow ends at the last use: either read `first` before the `push`, or copy the number out. Chapter 6 gives the rule.

### O0005: a view that outlives its value

```struck
let makeName(): str {
  let name = String.from("Ada");
  return name; // O0005
}
```

```text
src/main.sr:3:10: error[O0005]: a returned view must view a parameter, not a value the function owns
```

`name` is destroyed when the function ends, so a `str` of it would point at freed memory. Return the `String`, which moves the owner out: write `String` as the result type.

### O0025: a view of a temporary

```struck
let main() {
  let plain = String.from("  Ada  ").trim(); // O0025
  print(plain);
}
```

```text
src/main.sr:2:15: error[O0025]: the `String` this borrows is destroyed at the end of the statement, but `plain` keeps the borrow
```

`String.from("  Ada  ")` has no name, so it is destroyed at the end of the line, and `plain` would point at freed memory. Give the `String` a name: `let text = String.from("  Ada  "); let plain = text.trim();`. `struck fix` writes that.

A value that holds the view keeps it just as well: `let found = Option.Some(String.from("  Ada  ").trim());` and `Vec.push(mut views, String.from("  Ada  ").trim())` are O0025 too, and so is a view through a field of a temporary, `make().name.trim()`. Bind the temporary first in each.

### O0010: moving out of a list

```struck
let main() {
  let books: Vec<Book> = Vec.new();
  let first = books[0]; // O0010
}
```

```text
src/main.sr:3:15: error[O0010]: cannot move a non-Copy value out of a view: give a copy with `.clone()`
```

Moving the first `Book` would leave a hole in the list. Write `let first: View<Book> = books[0];` to look at it, or `books[0].clone()` to have your own.

## Warnings: W

A warning means the program is valid. Each one points at a way to improve it.

| Code | Meaning | Usual repair |
| --- | --- | --- |
| W0001 | A pipeline builds a list that the compiler would otherwise skip. | The message says which condition failed; chapter 9 lists them. |
| W0003 | Blocks nested 6 or 7 levels deep. | Return early, or move the inner part into a function. |
| W0004 | `move` on a `let` that moves without it. | Delete `move`. `struck fix` does it. |
| W0006 | `@effects` on a function that has a body. | Delete it: the compiler computes the effects. `struck fix` does it. |

```struck
let main() {
  let first = String.from("Ada");
  let second = move first; // W0004
  print(second);
}
```

```text
src/main.sr:3:16: warning[W0004]: the `let` takes `first` without `move`: only a `let` that would view its place changes with `move`
```

```struck
@effects(alloc) // W0006
let makeName(): String {
  return String.from("Ada");
}
```

A project with warnings still builds. `struck check` ends with `no errors, 1 warning`.

## Other codes

| Codes | Where |
| --- | --- |
| T0036, T0037, T0040, T0045 | A generic function needs a bound, or a trait isn't implemented: chapter 12. |
| T0056, T0057 | `try` on something that isn't an `Option` or a `Result`, or in a function that returns another kind: chapter 11. |
| T0079 | A value that can't cross threads where a bound needs it: chapter 16. |
| O0020, O0021 | A `parallel for` whose iterations conflict: chapter 16. |
| M, A, F | The manifest, the target and C declarations: chapters 13 and 17. |

## See also

- [04 §11.01.05 Error recovery](../design/04-compiler/11.01-compiler-pipeline/11.01.05-error-recovery.md): why one error can bring others.
- [05 §13.03 Machine-readable diagnostics](../design/05-tooling/13.03-machine-readable-diagnostics.md): the fields of a diagnostic in `struck check --json`.
- Appendix A: `struck explain` and `struck fix`.
