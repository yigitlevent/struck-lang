# E. For C programmers

Struck is a systems language in the way C is: no garbage collector, no required runtime, a data layout you can inspect, and a C-compatible call boundary. What it takes away is the mistakes C leaves to you: a freed pointer used again, a buffer read past its end, a missing `free`. This appendix says what is the same, what is different and why. C blocks are for comparison and are not checked; the Struck blocks are.

## What is the same

| Idea | In both |
| --- | --- |
| Compilation | Ahead of time, to a native program, through `clang`. |
| Memory | You decide where data lives. Values are on the stack unless a type such as `Vec` or `Box` puts them on the heap. |
| Runtime | None required: no garbage collector and no hidden thread. |
| Calls | A call is a direct call. A function pointer is a value, and a closure is a function plus its captured values. |
| Layout | A record has a size, an alignment and an offset for every field, and `@repr(C)` asks for C's. |
| C | A Struck program calls C and C calls Struck, through `extern` declarations. |

## What is different, and why

| C | Struck | Why |
| --- | --- | --- |
| `malloc` and `free` | A `Vec`, `String` or `Box` owns its memory and frees it when its owner goes out of scope | Every value has one owner, so the compiler knows where to free, once. |
| A pointer that may be dangling | A borrow or a view, which the compiler proves points at a live value | A use after free is a compile error, not undefined behaviour (O0001, O0004, O0005). |
| `T *p, size_t n` | `Slice<T>`, a view that carries its length | A pointer and its length can't drift apart. |
| `a[i]` past the end | The program stops with `index out of bounds` and the position | No read of memory the program doesn't own. |
| `NULL` | `Option<T>` | Absence is a type that you have to match. |
| `char *` | `str` for a view of text, `String` for owned text | The length is part of the value, so there is no scan for a `0` byte. |
| `int *out` for a second result | A `mut` parameter, or a record or tuple result | The mark shows at the call that the argument changes. |
| `const` | `let` is immutable; `let mut` and `mut` parameters change | Immutable is the default, and mutation is written down. |
| `struct` and `union` plus a tag `enum` | A record, and a union whose variants carry their fields | The tag and the payload can't disagree: `match` reads the one that is there. |
| `.h` and `.c` | `types/*.srd` for what exists, `src/*.sr` for what it does | The types of the whole package are seen by every file with no `#include`. |
| `make` or `cmake` | `struck build`, with the project in `struck.json` | One command checks and compiles. |
| Implicit conversions between integers | None: `i64.from(n)` widens, `u8.tryFrom(n)` can fail | The surprise of a silent narrowing is a type error (T0002). |
| Signed overflow is undefined | Overflow stops the program, in every build | `big.wrappingAdd(1)` asks for wrapping by name. |
| `for (i = 0; i < n; i++)` | `for (let item in items)` walks a list, and the C-style loop also exists | No index to get wrong. |
| An array of structs | `Vec<T>` for rows; `Table<T>` for one column per field | Chapter 8: the same data, laid out for loops that read one field. |

## Freeing memory

C leaves the count of `malloc` and `free` to you:

```c
char *name = malloc(4);
strcpy(name, "Ada");
free(name);
printf("%s\n", name);   /* undefined behaviour */
```

In Struck, `String.from("Ada")` allocates, the owner frees at the end of its scope, and the program above can't be written. Giving the value away and using it again is O0001:

```struck
let main() {
  let first = String.from("Ada");
  let second = first;
  print(first); // O0001
}
```

If both names need the text, `first.clone()` makes a copy: allocating a second time is something you ask for. If a function must keep the text, its parameter says `move`, and the call says `move` too.

```struck
let keep(mut names: Vec<String>, move name: String) {
  Vec.push(mut names, move name);
}

let main() {
  let mut names: Vec<String> = Vec.new();
  keep(mut names, String.from("Ada"));
  keep(mut names, String.from("Grace"));
  print("{Vec.len(names)}");
}
```

There is no `free` call here. `names` owns the two strings, and when `main` ends, `names` is destroyed and its destructor frees each one. Chapter 5 covers the rule and chapter 7 the lists.

## Pointers and lengths

```c
int total(const int *scores, size_t n) {
    int sum = 0;
    for (size_t i = 0; i < n; i++) sum += scores[i];
    return sum;
}
```

```struck
let total(scores: Slice<i32>): i32 {
  let mut sum = 0;
  for (let score in scores) {
    sum += score;
  }
  return sum;
}

let main() {
  let scores = Vec.from([7, 3, 9]);
  print("{total(scores)}");
}
```

`Slice<i32>` is the pointer and the count together, and the parameter reads, as `const` does. A `Vec<i32>` passes to it with no mark. The loop has no index, so no `i <= n`.

When a function does index, `scores[i]` stops with `index out of bounds at src/main.sr:4:18: index 5, length 2` instead of reading what follows the array. Chapter 7 shows it.

## Tagged unions

```c
enum Kind { CIRCLE, RECT };
struct Shape {
    enum Kind kind;
    union { struct { int radius; } circle; struct { int w, h; } rect; } as;
};

int area(const struct Shape *s) {
    switch (s->kind) {
    case CIRCLE: return 3 * s->as.circle.radius * s->as.circle.radius;
    case RECT:   return s->as.rect.w * s->as.rect.h;
    }
    return 0;
}
```

```struck-types
type Shape =
  | Circle { radius: i32 }
  | Rect { width: i32; height: i32 }
```

```struck
let area(shape: Shape): i32 {
  return match (shape) {
    | Circle { radius }      => { 3 * radius * radius }
    | Rect { width, height } => { width * height }
  };
}

let main() {
  print("{area(Shape.Circle { radius: 2 })}");
}
```

The `kind` field and the `union` are one declaration, and the only way to read a payload is the `match` arm for its variant. There is no `default:` that hides a missing case: a `match` without every variant is T0025. Chapter 4 covers it.

## `NULL` is `Option`

```c
const int *find(const int *v, size_t n, int x);   /* NULL when absent */
```

```struck
let find(items: Slice<i32>, target: i32): Option<i32> {
  for (let item in items) {
    if (item == target) {
      return Option.Some { value: item };
    }
  }
  return Option.None;
}

let main() {
  let items = Vec.from([4, 8, 15]);
  let found = find(items, 8);
  print("{Option.isSome(found)}");
}
```

Whoever calls `find` gets an `Option<i32>` and can't use it as an `i32` until a `match` or a `try` has dealt with the absent case. The type error is T0002. Chapter 11.

## Files and the build

| C project | Struck project |
| --- | --- |
| `point.h`: `struct Point { int x, y; };` | `types/point.srd`: `type Point = { x: i32; y: i32; }` |
| `point.c`: the functions | `src/point.sr`: the functions |
| `#include "point.h"` in every `.c` | Nothing: every file sees every type of the package |
| `static` | A declaration without `export` |
| Header guards | None needed |
| `Makefile`, `cc -o app *.c` | `struck.json`, `struck build` |
| `-O2`, `-Os`, `-g` | `--mode release`, `--mode small`, `--mode debug` |
| `-lm`, `app.c helper.c` | `-l m`, `--link helper.c` |
| `clang-format` | `struck fmt` |
| Reading assembly to see what a line costs | `struck inspect performance` lists the allocations, moves and calls at each line |

Functions are private to their file unless you write `export`. Chapter 13 covers modules and the manifest.

## Calling C, and being called

An `extern "C"` block declares what C provides. Anything that crosses the boundary needs `unsafe`, because the compiler can't see C's side:

```struck
extern "C" {
  @effects()
  import let abs(n: i32): i32;
}

let main() {
  unsafe {
    print("{abs(-3)}");
  }
}
```

A record that C reads is declared `@repr(C)`, which gives it C's field order and padding, and `layout.inspect` shows the offset of every field so you can compare it with `offsetof`. `struck build --emit obj` writes an object file with no `main`, for a C program to link, and `--link helper.c` adds a C file to a Struck build. Chapter 17 is about all of this.

## What you give up, and what you get

| You give up | You get |
| --- | --- |
| `free` and a pointer that points anywhere | A compiler that proves each access is to a live value, and a destructor that runs once |
| Pointer arithmetic in ordinary code | Slices, indexes with a check, and `unsafe` for the rest |
| The preprocessor | Generics and traits that the compiler checks |
| Undefined behaviour from overflow or a null | A stop with a position, or a type that makes you handle it |
| Reading every callee to know whether a function allocates | `struck explain symbol NAME` and `struck context` give its effects |

## Commands

| C | Struck |
| --- | --- |
| `cc -c` | `struck check` (checks without building) |
| `cc -o app` | `struck build` |
| `./app` | `struck run start` |
| `make test` | `struck test` |
| `man 3 …` | `struck explain symbol Vec.push --examples` |

## See also

- [02 §06.01 Ownership and borrowing](../design/02-memory/06.01-ownership-and-borrowing/index.md)
- [04 §12.05 C compatibility and FFI](../design/04-compiler/12.05-c-compatibility-and-ffi.md)
- Appendix D: the same, from Rust. Appendix C: the diagnostics.
