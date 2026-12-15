# 6. Borrows and views

In this chapter you see what happens when a function reads an argument without taking it: the caller lends the value. You learn the rule that keeps lending safe, the types that hold a loan, and how the compiler decides whether a `let` lends or takes.

The examples use these types:

```struck-types
type Book = {
  title: String;
  pages: i32;
}

type Shelf = {
  book: Book;
  label: String;
}
```

## Lending an argument for a call

A read parameter borrows its argument: the function gets a view of the caller's value, and nothing is copied or moved. When the call returns, the loan ends.

```struck
let pagesOf(book: Book): i32 {
  return book.pages;
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let first = pagesOf(book);
  let second = pagesOf(book);
  print("{first} {second} {book.title}");
}
```

It prints `412 412 Dune`. `book` is lent twice and stays whole. A `mut` parameter borrows too, with the right to write; only `move` gives the value away.

## Many readers or one writer

The compiler allows, at any moment, either any number of loans that read a value, or one loan that writes it. Never both. A call that lends the same value to a writer and to a reader is O0004:

```struck
let copyPages(mut target: Book, source: Book) {
  target.pages = source.pages;
}

let main() {
  let mut book = Book { title: String.from("Dune"); pages: 412 };
  copyPages(mut book, book); // O0004
}
```

```text
src/main.sr:7:13: error[O0004]: cannot mutably borrow `book` while it is borrowed
  = src/main.sr:7:23: shared borrow begins here
```

The same rule stops a write while a view of the value is still used:

```struck
let retitle(mut book: Book) {
  let old = book.title;
  book.title = String.from("Dune Messiah"); // O0004
  print(old);
}
```

```text
src/main.sr:3:3: error[O0004]: cannot assign to `book` while it is borrowed
  = src/main.sr:2:13: shared borrow begins here
```

`old` is a view of `book.title`, so the write would change the text `old` shows, or free it. Use `old` before the write, or `clone` it.

A loan lasts until the last use of the view that holds it, not to the end of the block. Move `print(old);` above the write, and the program is accepted.

> **For C programmers:** this is the rule that rules out a pointer into memory that something else frees or moves. **For Rust programmers:** this is `&` and `&mut`, which Struck writes as modes and infers for locals.

## The four view types

A value of a view type holds a loan instead of owning its data. There are four:

| View | It views | The owner it comes from |
| --- | --- | --- |
| `str` | text | a `String`, or a literal such as `"Dune"` |
| `Slice<T>` | a run of elements | a `Vec<T>` or an array |
| `Row<T>` | one row of a table | a `Table<T>` (chapter 8) |
| `View<T>` | any one value | any place of type `T` |

An owner passes to a parameter of its view type with no change at the call:

```struck
let total(counts: Slice<i32>): i32 {
  let mut sum = 0;
  for (let count in counts) {
    sum += count;
  }
  return sum;
}

let shout(text: str) {
  print("{text}!");
}

let main() {
  let counts = Vec.from([412, 255, 180]);
  let all = total(counts);
  print("{all}");
  let title = String.from("Dune");
  shout(title);
}
```

It prints `847`, then `Dune!`. `Vec.from` makes a list; chapter 7 covers it. A function that takes `str` or `Slice<T>` works for every owner of text or of a run of elements, so prefer the view type for a parameter that only reads.

## A function that returns a part of its argument

A function can return a view into what it was lent:

```struck
let titleOf(book: Book): str {
  return book.title;
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let title = titleOf(book);
  print(title);
}
```

The result views `book`, and the compiler works that out from the body: nothing in the signature says it. The caller's loan of `book` then lasts as long as `title` is used, so `book` can't be moved or changed in that time:

```struck
let titleOf(book: Book): str {
  return book.title;
}

let shelve(move book: Book) {
  print("shelved {book.title}");
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let title = titleOf(book);
  shelve(move book); // O0004
  print(title);
}
```

```text
src/main.sr:12:15: error[O0004]: cannot move `book` while it is borrowed
  = src/main.sr:11:23: shared borrow begins here
```

When a function reads two arguments, its result can view either one, and the caller lends both for as long as the result lives:

```struck
let longer(a: str, b: str): str {
  return if (String.len(a) >= String.len(b)) { a } else { b };
}

let main() {
  let first = String.from("Dune");
  let second = String.from("Hyperion");
  let winner = longer(first, second);
  print(winner);
}
```

It prints `Hyperion`. `String.len` gives the length of a `str` in bytes.

## A `let` that views and a `let` that moves

`let title = book.title;` takes a field out of a record, or views it. You don't say which: the compiler decides from what the rest of the function does with the name.

1. **A view** when every use of the name only reads it. This is the common case, and it costs nothing.
2. **A move** when a use needs to own the value: it is passed as `move`, written, returned, or put in a new value.
3. **A move** when the value holds a type your package declares, such as `Book`: a view would change when the value is destroyed.
4. **A copy** when the type is `Copy`, as `i32` is.

```struck
let keep(move title: String) {
  print("kept {title}");
}

let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let viewed = book.title;
  print("{viewed} has {book.pages} pages");
  let taken = book.title;
  keep(move taken);
}
```

`viewed` is a view, so `book` is still whole when `book.pages` is read. `taken` is a move, because `keep` takes it. After that line `book.title` is gone, and reading it would be O0001.

Rule 3 matters for a field of your own type. `let inside = shelf.book;` moves the `Book` out of `shelf`, even if `inside` is only read. When you want a view, state the type:

```struck
let main() {
  let book = Book { title: String.from("Dune"); pages: 412 };
  let shelf = Shelf { book: book; label: String.from("A") };
  let inside: View<Book> = shelf.book;
  print("{inside.title} has {shelf.book.pages} pages");
}
```

It prints `Dune has 412 pages`. Without `: View<Book>`, the `let` moves the book out of `shelf`, and reading `shelf.book.pages` after it is O0001.

## Ask the compiler

Whether a `let` views or moves isn't written in the code, so ask:

- **Hover** over the name in the editor. A view says "a view of its place: using it moves nothing".
- **`struck explain symbol titleOf --json`** gives the function's facts. `"views": ["book"]` names the parameters its result views.

```sh
struck explain symbol titleOf --json
```

Both come from SAI: hover asks `symbol.at`, and `struck explain symbol` asks `symbol.inspect`.

## Exercise

Write `longerTitle(a: Book, b: Book): str` that returns the longer of the two titles. Call it from `main` with two books, print the result, and check with `struck explain symbol longerTitle --json` that the result views both parameters.

Then add `shelve(move first);` between the call and the `print`, and read the error.

## See also

- [02 §06.01.01 Borrow lifetimes](../design/02-memory/06.01-ownership-and-borrowing/06.01.01-borrow-lifetimes.md): how long a loan lasts.
- [02 §06.01.04 Places](../design/02-memory/06.01-ownership-and-borrowing/06.01.04-places.md): when a `let` views and when it moves.
- [02 §06.01.07 Views](../design/02-memory/06.01-ownership-and-borrowing/06.01.07-views.md): the view types and what a result views.
