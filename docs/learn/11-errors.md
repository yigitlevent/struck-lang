# 11. Errors

In this chapter you see how a Struck function says that it may not have an answer. You use `Option` for a value that may be missing and `Result` for a call that may fail, pass a failure up with `try`, write an error type of your own, and learn when a program should panic instead.

The examples use these types:

```struck-types
type Book = {
  title: String;
  pages: i32;
}

type ShelfError =
  | NoSuchBook
  | TooLong { pages: i32 }

type LibraryError =
  | Shelf { cause: ShelfError }
  | Closed;
```

## `Option`: a value that may be missing

There is no null in Struck. A function that may have no answer says so in its result type: `Option<T>` is either `Some` with a value or `None`.

```struck
let pagesAt(books: Slice<Book>, index: usize): Option<i32> {
  return match (Slice.get(books, index)) {
    | Some { value } => { Option.Some { value: value.pages } }
    | None           => { Option.None }
  };
}

let main() {
  let books = Vec.from([Book { title: String.from("Dune"); pages: 412 }]);
  let found = pagesAt(books, 0);
  let missing = pagesAt(books, 3);
  print("{Option.unwrapOr(found, 0)} {Option.unwrapOr(missing, 0)}");
}
```

It prints `412 0`. `Slice.get` gives the element at an index as an `Option<View<Book>>`: a view when there is one, `None` past the end. A `match` must cover both variants, as in chapter 4, so you can't read the value without handling its absence.

| Call | What it does |
| --- | --- |
| `Option.Some { value: x }` | An option that holds `x`. |
| `Option.None` | An option with nothing. |
| `Option.isSome(o)`, `Option.isNone(o)` | Test which it is. |
| `Option.unwrapOr(o, fallback)` | The value, or `fallback` when there is none. |

> **For Rust programmers:** this is `Option`, and the calls are functions of the type, as in chapter 7. **For C programmers:** it replaces a null pointer, or a `-1` that the caller must remember to test.

## `Result`: a call that may fail

When the reason matters, use `Result<T, E>`: `Ok` with the value, or `Err` with an error of type `E`.

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let main() {
  let short = check(412);
  let long = check(1200);
  print("{Result.isOk(short)} {Result.isOk(long)}");
}
```

It prints `true false`. To use the contents, match on the result:

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let report(result: Result<i32, ShelfError>) {
  match (result) {
    | Ok { value }  => { print("{value} pages"); }
    | Err { error } => {
        match (error) {
          | NoSuchBook        => { print("no such book"); }
          | TooLong { pages } => { print("too long: {pages}"); }
        };
      }
  };
}

let main() {
  report(check(412));
  report(check(1200));
  report(Result.Err { error: ShelfError.NoSuchBook });
}
```

It prints `412 pages`, `too long: 1200` and `no such book`. A `match` used as a statement ends with `;`.

A `Result` can't be dropped by accident. A call whose `Result` is not used is T0058:

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let main() {
  check(412); // T0058
}
```

```text
src/main.sr:9:3: error[T0058]: this `Result` is unused; handle it, propagate it with `try`, or discard it with `let _ = …;`
```

Write `let _ = check(412);` when you mean to ignore the result. An unused `Option` is allowed.

## `try`: pass a failure up

Most functions that meet a failure can't deal with it. They hand it to their caller. `try` does that in one word: it gives the value of an `Ok`, or returns the `Err` from the function at once.

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let pagesAt(books: Slice<Book>, index: usize): Option<i32> {
  return match (Slice.get(books, index)) {
    | Some { value } => { Option.Some { value: value.pages } }
    | None           => { Option.None }
  };
}

let lengthAt(books: Slice<Book>, index: usize): Result<i32, ShelfError> {
  let found: Result<i32, ShelfError> = Option.okOr(pagesAt(books, index), ShelfError.NoSuchBook);
  let pages = found |> try;
  let checked = check(pages) |> try;
  return Result.Ok { value: checked };
}

let main() {
  let books = Vec.from([Book { title: String.from("Atlas"); pages: 1200 }]);
  print("{Result.isErr(lengthAt(books, 0))} {Result.isErr(lengthAt(books, 5))}");
}
```

It prints `true true`. `Option.okOr(o, e)` turns a `None` into an `Err` holding `e`. When `found` is `Ok`, `found |> try` is the page count. When it is `Err`, `lengthAt` returns that `Err` and nothing after the line runs. Here the first book is too long, so `check(pages) |> try` makes `lengthAt` return `TooLong { pages: 1200 }`, and the second call returns `NoSuchBook`.

`try` is a stage of a pipeline, written after `|>`; chapter 9 shows the other stages. On an `Option` it works the same way in a function that returns an `Option`: a `None` is returned at once.

```struck
let pagesAt(books: Slice<Book>, index: usize): Option<i32> {
  return match (Slice.get(books, index)) {
    | Some { value } => { Option.Some { value: value.pages } }
    | None           => { Option.None }
  };
}

let firstTwo(books: Slice<Book>): Option<i32> {
  let first = pagesAt(books, 0) |> try;
  let second = pagesAt(books, 1) |> try;
  return Option.Some { value: first + second };
}

let main() {
  let one = Vec.from([Book { title: String.from("Dune"); pages: 412 }]);
  let two = Vec.from([
    Book { title: String.from("Dune"); pages: 412 },
    Book { title: String.from("Emma"); pages: 474 }
  ]);
  print("{Option.isSome(firstTwo(one))} {Option.unwrapOr(firstTwo(two), 0)}");
}
```

It prints `false 886`.

Two rules keep `try` honest:

1. The function must return the same kind. `try` on a `Result` needs a function that returns a `Result` with the same error type. Anything else is T0057:

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let double(pages: i32): i32 {
  let checked = check(pages) |> try; // T0057
  return checked * 2;
}
```

```text
src/main.sr:9:33: error[T0057]: `try` on a `Result` returns it early, so the function must return a `Result<_, E>` with the same `E`, not `i32`
```

2. The value before `try` must be an `Option` or a `Result`. `5 |> try` is T0056.

The form `try value` is not a stage and is P0031; write `value |> try`.

> **For Rust programmers:** `value |> try` is `value?`. **For C programmers:** it is the `if (err) return err;` after a call, written once.

## Your own error type

A `Result` carries any type as its error. A union with a variant for each way to fail is the usual choice, and `ShelfError` is one: `NoSuchBook` carries nothing, and `TooLong` carries the length. A caller matches on it and sees every case, because a `match` must cover them all. Adding a variant makes each `match` that ignores it an error.

An error type prints like any record or union, with nothing written:

```struck
let main() {
  let error = ShelfError.TooLong { pages: 1200 };
  print("{error}");
}
```

It prints `TooLong { pages: 1200 }`.

`try` passes an error up only when the error types are the same. A function with a bigger error type, such as `LibraryError`, converts on purpose with `Result.mapErr`, which applies a function to the error and leaves an `Ok` alone:

```struck
let check(pages: i32): Result<i32, ShelfError> {
  if (pages > 1000) {
    return Result.Err { error: ShelfError.TooLong { pages: pages } };
  }
  return Result.Ok { value: pages };
}

let fromShelf(move error: ShelfError): LibraryError {
  return LibraryError.Shelf { cause: error };
}

let lend(pages: i32): Result<i32, LibraryError> {
  let checked = Result.mapErr(check(pages), fromShelf) |> try;
  return Result.Ok { value: checked };
}

let main() {
  match (lend(1200)) {
    | Ok { value }  => { print("lent {value}"); }
    | Err { error } => { print("failed: {error}"); }
  };
}
```

It prints `failed: Shelf { cause: TooLong { pages: 1200 } }`. `fromShelf` is a function passed as a value; chapter 9 shows more of that. It takes `move error` because the new error holds the old one. Nothing converts errors behind your back, so every place where one error becomes another is written in the code.

## Panics, and when to use one

Some failures are not the caller's to handle. They show a bug in the program: an index that must be valid, a count that can't overflow. For these the program stops with a panic. A panic prints what failed and where, and ends the whole process with exit code 101.

```struck
let divide(a: i32, b: i32): i32 {
  if (b == 0) {
    panic("divide by zero");
  }
  return a / b;
}

let main() {
  print("{divide(6, 3)}");
  print("{divide(1, 0)}");
}
```

It prints `2`, then stops with this message:

```text
panic at src/main.sr:3:5: divide by zero
```

The language panics for you on an integer overflow, a division by zero and an index past the end of a list (chapter 7). `Option.unwrap(o)` and `Result.unwrap(r)` give the value or panic, and `Option.expect(o, message)` and `Result.expect(r, message)` panic with your message. Use them where a `None` or an `Err` would be a bug, such as in a test or a short script.

A panic can't be caught. The process ends at once and no destructor runs, so a `drop` from chapter 7 is not called.

Choose between the two like this:

1. **`Option` or `Result`** when the caller can do something about it: a missing book, a number out of range, input that was wrong.
2. **A panic** when the program is wrong and nothing sensible can follow.

The call `panic("…")` has the type `never`: it doesn't return. So it can stand where any value is expected, such as the arm of a `match`.

> **For Rust programmers:** a Struck panic always aborts, as with `panic = "abort"`: there is no unwinding and nothing to catch. **For C programmers:** it is `abort()` with a message.

## Exercise

Write `lookup(books: Slice<Book>, title: str): Result<i32, ShelfError>` that walks the list with `for` and returns the pages of the book with that title, or `Err` with `NoSuchBook`. Compare titles with `book.title == title`. Then write `total(books: Slice<Book>, first: str, second: str): Result<i32, ShelfError>` that adds the pages of two books, using `try` for each lookup. Print the results with `main` for a list of two books, and once with a title that isn't there.

Then change `total` to return an `i32` and read the error.

## See also

- [03 §09.05 Error handling and panic model](../design/03-functional/09.05-error-handling-and-panic-model.md): `try`, unused results and panics.
- [01 §05.07 Nominal types](../design/01-foundation/05.07-nominal-types.md): unions and their variants.
- [06 §15.05.02 Matching and patterns](../design/06-syntax/15.05-types-variants-and-exhaustive-matching/15.05.02-matching-and-patterns.md): `match` on `Option`, `Result` and your own unions.
