# 5. Ownership

In this chapter you learn the rule at the center of Struck: every value has one owner. You see how a function says what it does with each argument, and what the compiler does when a value is used after it was given away.

## One owner for every value

Each value in a running program belongs to one name: its owner. When the owner's scope ends, the value is destroyed and its memory freed. There is no garbage collector: ownership is how Struck knows when to free.

This chapter uses one record:

```struck-types
type Book = {
  title: String;
  pages: i32;
}
```

`String` is text the program owns and can grow; chapter 7 covers it. `String.from("Dune")` makes one from a literal.

```struck
let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  print("{book.title} has {book.pages} pages");
}
```

It prints `Dune has 412 pages`. `book` owns the record, and the record owns its `String`. At the end of `main`, `book` goes out of scope, and both are freed.

## The three modes

A function says, for each parameter, what it does with the argument. There are three modes:

| Mode | Written | The function | After the call, the caller |
| --- | --- | --- | --- |
| read | nothing | reads the argument | still has it, unchanged |
| `mut` | `mut book: Book` | may change the argument | still has it, maybe changed |
| `move` | `move book: Book` | takes the argument and owns it | no longer has it |

```struck
let pages(book: Book): i32 {
  return book.pages;
}

let addPages(mut book: Book, more: i32) {
  book.pages += more;
}

let shelve(move book: Book) {
  print("shelved {book.title}");
}

let main() {
  let mut book = Book { title: String.from("Dune"); pages: 412 };
  addPages(mut book, 20);
  let count = pages(book);
  print("{count} pages");
  shelve(move book);
}
```

It prints `432 pages`, then `shelved Dune`.

1. **`pages` reads.** The caller lends `book` for the call and gets it back.
2. **`addPages` changes.** `book` must be `let mut` in `main`, as for any change.
3. **`shelve` takes.** `book` now belongs to `shelve`, and is destroyed when `shelve` ends.

Read is the default, and the right choice for most parameters. Use `mut` when the function must change the caller's value, and `move` when it must keep the value: put it in a list, or return it inside something else.

## Marks at a call

The call repeats the mode: `addPages(mut book, 20)` and `shelve(move book)`. So a reader sees, at the call, which arguments may change and which are gone, without opening the function.

A call that leaves out a mark the function asks for is T0083:

```struck
let addPages(mut book: Book, more: i32) {
  book.pages += more;
}

let main() {
  let mut book = Book { title: String.from("Dune"); pages: 412 };
  addPages(book, 20); // T0083
}
```

```text
src/main.sr:7:12: error[T0083]: the call changes this argument: write `mut book`
```

A mark the function doesn't ask for is T0083 too. A read parameter takes the argument with no mark.

## Use after a move

Once a value is moved, its old name has nothing in it. Using the name is O0001:

```struck
let shelve(move book: Book) {
  print("shelved {book.title}");
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  shelve(move book);
  print(book.title); // O0001
}
```

```text
src/main.sr:8:9: error[O0001]: use of moved value `book`
```

The compiler checks every path. A value moved in one branch of an `if` is moved after the `if`, as far as the compiler knows, so code after it can't use the name either.

> **For C programmers:** this is the use-after-free that C allows and Struck rejects. **For Rust programmers:** the rules are Rust's, with the mode written at the call.

## `Copy` and `clone`

Numbers, `bool` and other small values are `Copy`: passing one copies it, so there is nothing to move. That is why `addPages` takes `more: i32` with no mark, and why `count` above stays usable after any call.

Your own type is `Copy` when its `impl` says `when Copy;` and every field is `Copy`:

```struck-types
type Point = {
  x: i32;
  y: i32;
}

impl Point = {
  when Copy;
}
```

```struck
let shift(move p: Point): Point {
  return Point { x: p.x + 1; y: p.y };
}

let main() {
  let a = Point { x: 1; y: 2 };
  let b = shift(move a);
  print("{a.x} {b.x}");
}
```

It prints `1 2`. `move a` gave `shift` a copy, and `a` is still there.

`Book` can't be `Copy`: it owns a `String`, and two owners of one `String` would free it twice. When you need a second `Book`, ask for one with `clone`:

```struck-types
type Book = {
  title: String;
  pages: i32;
}
```

```struck
let shelve(move book: Book) {
  print("shelved {book.title}");
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let spare = book.clone();
  shelve(move book);
  print("still have {spare.title}");
}
```

It prints `shelved Dune`, then `still have Dune`. `clone` makes a new `String` with the same text, so `spare` owns its own copy. A record gets `clone` with nothing written, as long as each of its fields has one.

`clone` allocates, and so it is always written: a copy that costs memory is never hidden.

## Exercise

Write `rename(mut book: Book, title: str)` that replaces a book's title with `String.from(title)`, and `retire(move book: Book): i32` that returns the book's page count. Call both from `main`, then try to print the title after `retire` and read the error.

## See also

- [02 §06.01.02 Ownership](../design/02-memory/06.01-ownership-and-borrowing/06.01.02-ownership.md): owners and scopes.
- [02 §06.01.03 Moves](../design/02-memory/06.01-ownership-and-borrowing/06.01.03-moves.md): moves and use after a move.
- [02 §06.01.06 Parameter modes](../design/02-memory/06.01-ownership-and-borrowing/06.01.06-parameter-modes.md): the three modes and their marks.
