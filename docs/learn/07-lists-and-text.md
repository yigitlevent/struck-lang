# 7. Lists and text

In this chapter you store many values in a list and work with text. You see what allocates memory, how to put one value on the heap with `Box`, and when each value is destroyed.

## `Vec<T>` and `Slice<T>`

A `Vec<T>` is a list of values of type `T` that can grow. It owns its elements:

```struck
let main() {
  let mut scores: Vec<i32> = Vec.new();
  Vec.push(mut scores, 7);
  Vec.push(mut scores, 3);
  Vec.push(mut scores, 9);
  let count = Vec.len(scores);
  print("{count} scores, the first is {scores[0]}");
}
```

It prints `3 scores, the first is 7`.

| Call | What it does |
| --- | --- |
| `Vec.new()` | An empty list. Its type comes from the `let` or from what is pushed. |
| `Vec.from([7, 3, 9])` | A list with these elements. |
| `Vec.push(mut v, x)` | Adds `x` at the end; `v` must be `let mut`. |
| `Vec.len(v)` | The number of elements, a `usize`. |

The operations of the standard types are functions of the type, called as `Vec.push(mut v, x)`: the mark on `v` shows the call changes it, as for any function.

A `Slice<T>` is a view of a run of elements, as chapter 6 showed. A function that reads a list takes `Slice<T>`, and a `Vec<T>` passes to it.

`for` walks a list from the first element to the last:

```struck
let main() {
  let scores = Vec.from([7, 3, 9]);
  let mut total = 0;
  for (let score in scores) {
    total += score;
  }
  print("total {total}");
}
```

It prints `total 19`. Each `score` is a view of one element, so the loop reads the list without copying or moving it.

## A list of records

A list of your own type works the same way:

```struck-types
type Book = {
  title: String;
  pages: i32;
}
```

```struck
let main() {
  let mut books: Vec<Book> = Vec.new();
  Vec.push(mut books, Book { title: String.from("Dune"); pages: 412 });
  Vec.push(mut books, Book { title: String.from("Emma"); pages: 474 });
  let first: View<Book> = books[0];
  let mut pages = 0;
  for (let book in books) {
    pages += book.pages;
  }
  print("{first.title} first, {pages} pages in all");
}
```

It prints `Dune first, 886 pages in all`.

`books[0]` is a place inside the list. A `let` from it would move the `Book` out (chapter 6, rule 3), which would leave a hole in the list, so the compiler rejects it:

```struck
let main() {
  let mut books: Vec<Book> = Vec.new();
  Vec.push(mut books, Book { title: String.from("Dune"); pages: 412 });
  let first = books[0]; // O0010
}
```

```text
src/main.sr:4:15: error[O0010]: cannot move a non-Copy value out of a view: give a copy with `.clone()`
```

Write `let first: View<Book> = books[0];` to view the element, or `books[0].clone()` for a copy of your own.

## Indexing and sub-slices

`v[i]` is the element at position `i`, counted from 0. It reads, and with `let mut` it writes:

```struck
let main() {
  let mut scores = Vec.from([7, 3, 9]);
  scores[1] = 4;
  let middle: Slice<i32> = scores[1..3];
  print("{scores[1]} {Slice.len(middle)}");
}
```

It prints `4 2`. `scores[1..3]` is the sub-slice from position 1 up to, not including, 3.

A sub-slice is a view with no size of its own, so it must be given to a call or bound with its type stated. `let middle = scores[1..3];` is T0061:

```struck
let main() {
  let scores = Vec.from([7, 3, 9]);
  let middle = scores[1..3]; // T0061
}
```

An index past the end can't be found at compile time. The program stops with a message instead of reading memory it doesn't own:

```struck
let main() {
  let scores = Vec.from([7, 3]);
  let i = 5;
  print("{scores[i]}");
}
```

```text
index out of bounds at src/main.sr:4:18: index 5, length 2
```

## `String` and `str`

A `String` owns its text and can grow; a `str` is a view of text. The pair is to text what `Vec<T>` and `Slice<T>` are to a list.

```struck
let main() {
  let mut name = String.from("Ada");
  String.push(mut name, " Lovelace");
  let first: str = name[0..3];
  let size = String.len(name);
  print("{name} has {size} bytes and starts with {first}");
}
```

It prints `Ada Lovelace has 12 bytes and starts with Ada`.

| Call | What it does |
| --- | --- |
| `String.from("Ada")` | A `String` with a copy of the text. |
| `String.push(mut s, " x")` | Adds text at the end. |
| `String.len(s)` | The length in bytes. Works for a `String` or a `str`. |
| `s[a..b]` | A `str` of bytes `a` up to `b`. |

A literal such as `"Ada"` is a `str` that views text stored in the program, so it costs nothing. A literal with parts, such as `"{name}!"`, builds a new `String`.

For a parameter that only reads text, take `str`: a `String`, a literal and a sub-slice all pass to it.

## Allocation and `Box<T>`

`Vec`, `String` and `Box` keep their contents on the heap, memory the program asks for while it runs. Asking is called allocating, and each owner frees its memory when it is destroyed.

The compiler knows which functions allocate. `struck context` shows it above each function that doesn't state it. For the first example of this chapter:

```sh
struck context src/main.sr
```

```text
// @effects(alloc, io), computed
let main() {
```

`alloc` means the function may allocate, and `io` that it prints. Chapter 10 is about effects.

`Box<T>` holds one value on the heap. Its main use is a type that holds itself, which would otherwise have no fixed size:

```struck-types
type List =
  | Node { value: i32; next: Box<List> }
  | End;
```

```struck
let sum(list: List): i32 {
  return match (list) {
    | Node { value, next } => { value + sum(next) }
    | End                  => { 0 }
  };
}

let main() {
  let tail = List.Node { value: 2; next: Box.new(List.End) };
  let list = List.Node { value: 1; next: Box.new(move tail) };
  let total = sum(list);
  print("{total}");
}
```

It prints `3`. `Box.new(move x)` moves `x` to the heap; a value made in the call, such as `Box.new(List.End)`, needs no mark. A `Box<T>` reads as the `T` it holds, so `sum(next)` passes the inner list.

## When a value is destroyed, and `drop`

A value is destroyed when its owner's scope ends, and values of one scope are destroyed in the reverse order they were made. A type can run code at that moment: a method `drop`, declared in its `impl`.

```struck-types
type Ticket = {
  id: i32;
}

impl Ticket = {
  let drop(mut this): unit;
}
```

```struck
impl Ticket = {
  let drop(mut this) {
    print(if (this.id == 1) { "ticket 1 closed" } else { "ticket 2 closed" });
  }
}

let keep(move ticket: Ticket) {
  print("kept a ticket");
}

let main() {
  let first = Ticket { id: 1 };
  let second = Ticket { id: 2 };
  keep(move first);
  print("end of main");
}
```

It prints:

```text
kept a ticket
ticket 1 closed
end of main
ticket 2 closed
```

`first` moved into `keep`, so it is destroyed when `keep` ends. `second` is destroyed at the end of `main`. You never call `drop` yourself; the compiler calls it once, at the point where the owner ends.

A `drop` can't allocate (O0008): it may run while memory is short. That is why the example prints two literals in place of `"ticket {this.id} closed"`, which builds a `String`.

> **For C programmers:** `drop` is the cleanup you would write by hand before each `free`, and the compiler places the calls. **For Rust programmers:** it is `Drop`.

## Exercise

Write `longest(words: Slice<String>): i32` that returns the length of the longest word. In `main`, build a `Vec<String>` with three words using `Vec.push` and `String.from`, and print the result.

Then try `let first = words[0];` in `main` and read the error.

## See also

- [02 §07.06.03 `Vec` and `Array`](../design/02-memory/07.06-standard-collection-api/07.06.03-vec-and-array.md): every operation of a list.
- [02 §07.06.05 `String`, `str` and `Show`](../design/02-memory/07.06-standard-collection-api/07.06.05-string-str-and-show.md): text.
- [02 §07.03.02 Indexing](../design/02-memory/07.03-collection-and-view-types/07.03.02-indexing.md): indexes, sub-slices and their checks.
- [02 §06.03 Allocation](../design/02-memory/06.03-allocation.md) and [02 §06.05 Destruction](../design/02-memory/06.05-destruction.md).
