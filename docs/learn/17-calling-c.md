# 17. Calling C

In this chapter you call a C function from Struck, pass a record and a table across the boundary, read the memory a C function gives you through a raw pointer, and link your own C file into `struck build`. You also see what `unsafe` covers and what it leaves checked.

## An `extern` block

A C function is declared in an `extern "C"` block. Each item says `import` (C defines it) or `export` (Struck defines it, and C calls it). The signature is written in full, since no body gives the types away:

```struck
extern "C" {
  @effects()
  import let abs(n: i32): i32;
}

let main() {
  unsafe {
    let n = abs(-7);
    print("abs is {n}");
  }
}
```

It prints `abs is 7`. Three things are new:

1. **`import let abs(n: i32): i32;`** is a declaration with no body. The name is the C symbol, in whatever case C gave it. To use a Struck-style name, add `@link_name("point_norm")` and write `pointNorm`, as the next example does.
2. **`@effects()`** says that the function has no effects: it does not allocate, print, block or panic. Chapter 10's effects ([03 §09.03](../design/03-functional/09.03-pure-functions-and-effects/index.md)) are proven for Struck code and promised for C. Leave `@effects` out and the compiler assumes that the function has every effect, which keeps a destructor from calling it (chapter 7's `drop` may not have `alloc` or `block`, O0008).
3. **`unsafe { … }`** wraps the call. The compiler can't see inside C, so it can't check what the call does; the `unsafe` block is where you take that on. A call outside it is U0001:

```struck-types
@repr(C)
type Point = {
  x: i32;
  y: i32;
}
```

```struck
extern "C" {
  @effects()
  @link_name("point_norm")
  import let pointNorm(p: Point): i32;
}

let main() {
  let p = Point { x: 3; y: 4 };
  let n = pointNorm(p); // U0001
  print("{n}");
}
```

```text
src/main.sr:9:11: error[U0001]: calling a foreign function requires an `unsafe` block
1 error
```

`unsafe` does not turn the other checks off. Types, ownership and initialization are checked inside it as everywhere else; it only allows the foreign calls and the raw pointer operations below.

## `@repr(C)` and layout

Struck chooses how to lay out a record in memory. C has its own rules, and a record that C reads must follow them. `@repr(C)` on a type asks for C's layout: the fields in the order written, each at the next offset its alignment allows. Without it, a record can't cross: a parameter of a record with no `@repr(C)` is B0001.

```struck-types
type Plain = {
  x: i32;
  y: i32;
}
```

```struck
extern "C" {
  @effects()
  @link_name("plain_norm")
  import let plainNorm(p: Plain): i32; // B0001
  @effects()
  @link_name("total")
  import let total(items: Vec<i32>): i32; // A0001
  @effects()
  import let make(): Point; // A0001
}

let main() {}
```

```text
src/main.sr:4:3: error[B0001]: parameter `p: Plain` requires a deterministic C layout
src/main.sr:7:3: error[A0001]: parameter `items: Vec<i32>` cannot cross the C ABI
src/main.sr:9:3: error[A0001]: result record `Point` must cross the C ABI by reference, not by value
3 errors
```

These are the rules of the boundary, and each is a refusal to guess:

- Only types with a C meaning cross: the fixed-size numbers (`i32`, `u8`, `f64`, …), `@repr(C)` records, `str`, pointers (below) and tables. A `Vec`, a function, a tuple or a view has no C meaning, so it is A0001.
- A record crosses by address. A parameter that is read is a `const T *` in C, a `mut` parameter is a `T *`, and a record is never a result. A `move` parameter is A0001: C can't take ownership of a Struck value.
- A `str` is a pointer and a byte count, `const uint8_t *text, size_t len`. C may not keep the pointer after the call.

Ask the compiler for the exact layout with SAI's `layout.inspect`, as in chapter 8. A record with a small field before a wider one shows the padding C would add:

```struck-types
@repr(C)
type Header = {
  kind: u8;
  length: i32;
}
```

```sh
struck --stdio
{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.45.0"]}}
{"jsonrpc":"2.0","id":2,"method":"layout.inspect","params":{"type":{"module":"main","name":"Header"},"target":"x86_64-unknown-linux-gnu"}}
```

The answer says that `Header` has representation `"c"`, size 8, alignment 4 and 3 bytes of padding, with `kind` at offset 0 and `length` at offset 4. `@align(N)` asks for a stricter alignment; a request the layout can't meet is B0002.

> **For C programmers:** a `@repr(C)` record is a `struct` with the same field order, so the C side declares `typedef struct { int32_t x; int32_t y; } Point;`. **For Rust programmers:** `@repr(C)` is `#[repr(C)]`, and `extern "C"` is the same block.

## Linking your own C file

Put the C source in the project, say `c/geometry.c`:

```c
// c/geometry.c
#include <stdint.h>
#include <stddef.h>

typedef struct { int32_t x; int32_t y; } Point;

int32_t point_norm(const Point *p) {
  return p->x * p->x + p->y * p->y;
}

void point_scale(Point *p, int32_t k) {
  p->x *= k;
  p->y *= k;
}

size_t count_bytes(const uint8_t *text, size_t len) {
  return len;
}
```

and declare its three functions. The Struck name can differ from the C name, since `@link_name` gives the symbol:

```struck
extern "C" {
  @effects()
  @link_name("point_norm")
  import let pointNorm(p: Point): i32;
  @effects()
  @link_name("point_scale")
  import let pointScale(mut p: Point, k: i32): unit;
  @effects()
  @link_name("count_bytes")
  import let countBytes(text: str): usize;
}

let main() {
  let mut p = Point { x: 3; y: 4 };
  unsafe {
    print("norm {pointNorm(p)}");
    pointScale(mut p, 2);
    print("scaled {p.x}, {p.y}");
    let size = countBytes("héllo");
    print("bytes {size}");
  }
}
```

The signatures match the C ones one by one: the read `p` is `const Point *`, `mut p` is `Point *`, and `str` is the pointer and the length. A call marks a `mut` argument as any call does: `pointScale(mut p, 2)`.

`struck check` is happy, but `struck build` alone is not. Nothing defines the three symbols, and the build says so, naming the `extern` item that needs each (F0001):

```sh
struck build
```

```text
src/main.sr:4:3: error[F0001]: no linked object defines `point_norm`; pass the C file or library that defines it with `--link` or `-l`
src/main.sr:7:3: error[F0001]: no linked object defines `point_scale`; pass the C file or library that defines it with `--link` or `-l`
src/main.sr:10:3: error[F0001]: no linked object defines `count_bytes`; pass the C file or library that defines it with `--link` or `-l`
3 errors
```

Pass the file with `--link`:

```sh
struck build --link c/geometry.c
./.out/x86_64-unknown-linux-gnu/debug/ffi
```

```text
norm 25
scaled 6, 8
bytes 6
```

`héllo` is 6 bytes, not 5: `str` is UTF-8, and `é` takes two. The length that C receives is a byte count.

`--link` takes a C source or an object file, and may be repeated. `-l <library>` links a system library, as `cc -l` does: a program that declares `import let sqrt(x: f64): f64;` is built with `struck build -l m`. A library the linker doesn't find is F0002:

```text
error[F0002]: the linker didn't find the library `nosuchlib` (`-l nosuchlib`)
1 error
```

To make `struck run start` build with the C file, change the `start` script in `struck.json` (chapter 13) to `struck build --link c/geometry.c && ./.out/x86_64-unknown-linux-gnu/debug/<name>`.

## A table across the boundary

A table crosses as its columns, so C reads each one in place, with no copy. C receives a pointer to a record of one pointer per column, in declaration order, then the row count:

```struck-types
table Reading {
  celsius: f64;
  weight: f64;
}
```

```c
// c/stats.c
#include <stdint.h>
#include <stddef.h>

typedef struct {
  const double *celsius;
  const double *weight;
  size_t count;
} ReadingColumns;

double weighted_total(const ReadingColumns *readings) {
  double total = 0.0;
  for (size_t i = 0; i < readings->count; i++) {
    total += readings->celsius[i] * readings->weight[i];
  }
  return total;
}
```

```struck
extern "C" {
  @effects()
  @link_name("weighted_total")
  import let weightedTotal(readings: Table<Reading>): f64;
}

let main() {
  let mut readings: Table<Reading> = Table.new();
  Table.push(mut readings, Reading { celsius: 20.0; weight: 1.0 });
  Table.push(mut readings, Reading { celsius: 30.0; weight: 0.5 });
  unsafe {
    let total = weightedTotal(readings);
    print("total {total}");
  }
}
```

Built with `struck build --link c/stats.c`, it prints `total 35.0`. A `mut` table gives C writable columns. A column of a type with no C meaning, such as a `String`, is left out and the call is A0003; the full rules are in [04 §12.06](../design/04-compiler/12.06-tables-across-the-c-abi.md).

## Safe wrappers

An `unsafe` block holds what you vouch for, so keep it small and put a safe function around it. The caller of `norm` below needs no `unsafe`, because `norm` makes sure the call is valid: `Point` is `@repr(C)` and the C function only reads it.

```struck
extern "C" {
  @effects()
  @link_name("point_norm")
  import let pointNorm(p: Point): i32;
}

let norm(p: Point): i32 {
  unsafe {
    return pointNorm(p);
  }
}

let main() {
  let p = Point { x: 3; y: 4 };
  print("norm {norm(p)}");
}
```

Linked with `c/geometry.c`, it prints `norm 25`. The rest of the program uses `norm` like any function.

## Raw pointers

C often gives back memory: a block from `malloc`, a buffer a library filled. `Pointer<T>` and `PointerMut<T>` are addresses the compiler does not track. They own nothing and borrow nothing, and a copy of one is a plain value. Four operations use them, and each is `unsafe`:

| Operation | Does |
| --- | --- |
| `PointerMut.read(p)` | copies the value at `p`; the type must be `Copy` |
| `PointerMut.write(p, value)` | stores `value` at `p` |
| `PointerMut.offset(p, n)` | the address `n` elements further on |
| `PointerMut.cast(p)` | the same address as a pointer to another type |

`Pointer` has `read`, `offset` and `cast`; it can't write. `Pointer.of(x)` and `PointerMut.of(mut x)` make a pointer to a place, and are safe to call: it is using the pointer that is unsafe.

There is no null pointer. A C function that may return null is declared to return `Option<PointerMut<u8>>`, and null arrives as `None`:

```struck
extern "C" {
  @effects()
  import let malloc(size: usize): Option<PointerMut<u8>>;
  @effects()
  import let free(block: PointerMut<u8>): unit;
}

let fillAndSum(count: usize): i32 {
  unsafe {
    if (malloc(count) is .Some(block)) {
      PointerMut.write(block, 7);
      PointerMut.write(PointerMut.offset(block, 1), 8);
      let a = i32.from(PointerMut.read(block));
      let b = i32.from(PointerMut.read(PointerMut.offset(block, 1)));
      free(block);
      return a + b;
    }
  }
  return 0;
}

let main() {
  let total = fillAndSum(16);
  print("sum {total}");
}
```

It prints `sum 15`. The `if (… is .Some(block))` test takes the pointer out of the `Option`, which chapter 11 covers. The compiler doesn't check the pointers inside the block: an address that holds no value of the type, or one past the end of the memory, is undefined behavior. That is the price of `unsafe`, and the reason to keep the code between `malloc` and `free` in one small function.

A pointer read outside `unsafe` is U0001:

```struck
let peek(p: Pointer<i32>): i32 {
  return Pointer.read(p); // U0001
}
```

```text
src/main.sr:2:10: error[U0001]: a raw pointer's `read`, `write`, `offset` and `cast` require an `unsafe` block
1 error
```

A pointer in an `extern` signature must point at a type that has a C meaning, or at `u8`; a `Pointer<Vec<i32>>` is A0001.

## Struck called from C

`export` goes the other way. A project whose `kind` is `"library"` in `struck.json` builds to an object file with no `main`:

```struck
extern "C" {
  export let twice(n: i32): i32;
}

let twice(n: i32): i32 {
  return n + n;
}
```

```sh
struck build
clang main.c .out/x86_64-unknown-linux-gnu/debug/lib.o -o app
./app
```

With a `main.c` that declares `int twice(int n);` and prints `twice(21)`, it prints `42`. The `export` item names a function of the same module, and its signature must match (T0002). A C file that wants to call Struck declares the function as C always does.

> **For Rust programmers:** `unsafe { }` here is the same idea as yours, but there are no `unsafe fn`s: a function is either safe to call or is wrapped in a safe one. **For C programmers:** everything in this chapter stays at C's level, and the compiler adds the checks at the edge.

## Exercise

Write `c/sum.c` with `int32_t sum_all(const int32_t *values, size_t count)`. In Struck, make a `Table` with one `i32` column, declare `sumAll` to take that table, and call it from `main`. Build it with `--link c/sum.c`. Then delete the `unsafe` block and read the U0001, and change the declaration to `Vec<i32>` and read the A0001.

## See also

- [04 §12.05 C compatibility and FFI](../design/04-compiler/12.05-c-compatibility-and-ffi.md): every rule of the boundary.
- [04 §12.06 Tables across the C ABI](../design/04-compiler/12.06-tables-across-the-c-abi.md): the columns record, handles and `@flatten`.
- [02 §06.06 Raw pointers](../design/02-memory/06.06-raw-pointers.md): `Pointer` and `PointerMut`.
- [05 §14.01.05 `struck build`](../design/05-tooling/14.01-command-line-interface/14.01.05-struck-build.md): `--link`, `-l` and the library build.
- [06 §15.13 Foreign declarations](../design/06-syntax/15.13-foreign-declarations.md): the syntax of `extern`.
