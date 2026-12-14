# D. For Rust programmers

Struck takes Rust's central idea, ownership with borrowing and no garbage collector, and changes how it is written and how much you write. This appendix says what is the same, what is different, and why. Rust blocks here are for comparison and are not checked; the Struck blocks are.

## What is the same

| Idea | In both |
| --- | --- |
| Memory | One owner for every value. The value is destroyed when the owner's scope ends, and there is no garbage collector. |
| Borrows | Many readers or one writer, and the compiler rejects a program that breaks it. A borrow ends at its last use. |
| Moves | A value that is not `Copy` moves when it is given away, and the old name can't be used (O0001). |
| Bindings | Immutable by default; `let mut` to change. |
| Types | Static, inferred inside a function, written in signatures. |
| Data | Records, unions with payloads (`enum`) and tuples, matched exhaustively. |
| Errors | `Option` and `Result` for what can fail, and no exceptions. |
| Generics and traits | Bounds, static dispatch by default, `dyn` for a choice at run time, an orphan rule for impls. |
| Integer overflow | Stops the program instead of wrapping silently. |
| Threads | `Send` and `Sync` decide what may cross a thread. |

## What is different, and why

| Rust | Struck | Why |
| --- | --- | --- |
| `&x`, `&mut x`, and `x` to move | A parameter says `x: T`, `mut x: T` or `move x: T`. The call repeats the mark: `f(mut x)`, `f(move x)`; a read has none. | The mode belongs to the function, and the mark shows it at the call. There are no reference types to write or to read in an error. |
| `fn f<'a>(x: &'a T) -> &'a U` | `let f(x: T): U` where `U` is a view type. No lifetime syntax. | The compiler works out what a result views from the body, and `struck explain symbol` shows it. |
| `Vec<T>` and `&[T]`, `String` and `&str` | `Vec<T>` and `Slice<T>`, `String` and `str` | The same pairs. A view type is a type, so a `let` from a place says whether it views or moves. |
| `Vec<Particle>` | `Table<Particle>`, from a `table Particle { … }` declaration, stores one column per field | Loops that read one field then touch the memory of that field only. Chapter 8. |
| `fn`, `->`, a last expression is the value | `let f(x: T): U { return …; }` | Every function is a `let`. A function gives its result only with `return` (P0033). |
| `if … else if`, `if` as a value | The same, with parentheses around each condition; there is no `?:` | One way to choose a value. Chapter 2. |
| `match` with `_` | No `_` arm: every variant is named | Adding a variant lists every `match` that needs an arm (T0025). |
| `?` | `value \|> try` | `try` is a stage of a pipeline, read in the chain's direction. |
| `x as i64` | `i64.from(x)`; `u8.tryFrom(x)` gives an `Option`. A typed value never converts by itself (T0002). | No hidden widening or truncation. |
| `iter().map().sum()` | `v \|> Slice.map(f) \|> Vec.sum()` | The compiler fuses a pure chain into one loop (chapter 9), and warns (W0001) when it can't. |
| `impl Trait for Type { }` | A `when Trait` section inside the type's one `impl` block | The `.srd` says which traits a type has; the `.sr` holds the bodies. `impl Trait for Type` is P0028. |
| Panic unwinds, with destructors | A panic aborts: no unwinding, no destructors on panic | No cleanup path that can itself fail. |
| `Rc`, `Arc`, `Mutex` | `Rc`, `Arc` and `Mutex`, with `Send` and `Sync` | Chapter 16. |
| `unsafe` for raw pointers and FFI | `unsafe`, and a call to C costs the `unsafe` effect | Chapter 17. |
| `cargo` and `Cargo.toml` | `struck` and `struck.json` | One tool, with SAI behind each command. |

### Bindings and functions

```rust
fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    let mut total = add(1, 2);
    total += 1;
    println!("{total}");
}
```

```struck
let add(a: i32, b: i32): i32 {
  return a + b;
}

let main() {
  let mut total = add(1, 2);
  total += 1;
  print("{total}");
}
```

Statements end with `;`, record fields are separated by `;`, and a string takes a part as `{name}` with no macro. A `let` binds both functions and values.

### Borrows are modes

```rust
fn append(names: &mut Vec<String>, name: String) {
    names.push(name);
}

fn count(names: &[String]) -> usize {
    names.len()
}

fn main() {
    let mut names = Vec::new();
    append(&mut names, String::from("Ada"));
    let n = count(&names);
    println!("{n}");
}
```

```struck
let append(mut names: Vec<String>, move name: String) {
  Vec.push(mut names, move name);
}

let count(names: Slice<String>): usize {
  return Slice.len(names);
}

let main() {
  let mut names: Vec<String> = Vec.new();
  append(mut names, String.from("Ada"));
  let n = count(names);
  print("{n}");
}
```

`mut names` is `&mut names`, `move name` is the move that Rust leaves unmarked, and `count(names)` is the shared borrow. A wrong mark is T0083, and a use after `move` is O0001:

```struck
let consume(move text: String) {
  print(text);
}

let main() {
  let text = String.from("Ada");
  consume(move text);
  print(text); // O0001
}
```

No lifetime is written anywhere. A parameter that is only read is borrowed for the call, and when a result views its argument the caller's loan lasts as long as the result is used. Chapter 6 shows how to ask what a result views.

### Unions and `match`

```rust
enum Shape {
    Circle { radius: i32 },
    Rect { width: i32, height: i32 },
    Dot,
}

fn area(shape: &Shape) -> i32 {
    match shape {
        Shape::Circle { radius } => 3 * radius * radius,
        Shape::Rect { width, height } => width * height,
        Shape::Dot => 0,
    }
}
```

```struck-types
type Shape =
  | Circle { radius: i32 }
  | Rect { width: i32; height: i32 }
  | Dot;
```

```struck
let area(shape: Shape): i32 {
  return match (shape) {
    | Circle { radius }      => { 3 * radius * radius }
    | Rect { width, height } => { width * height }
    | Dot                    => { 0 }
  };
}

let main() {
  print("{area(Shape.Rect { width: 2; height: 3 })}");
}
```

The type is in `types/main.srd`, the code in `src/main.sr`. A `match` that leaves a variant out is T0025, and there is no wildcard to hide it. The arm's block ends with its value, without a `;`.

### Clone

```rust
let a = String::from("Ada");
let b = a.clone();
```

```struck
let main() {
  let a = String.from("Ada");
  let b = a.clone();
  print("{a} {b}");
}
```

A record, union or tuple has `Clone`, `Eq`, `Ord` and `Show` when each of its parts does, with no `#[derive]`.

### Errors with `try`

```rust
fn half(n: i32) -> Option<i32> {
    if n % 2 == 0 { Some(n / 2) } else { None }
}

fn quarter(n: i32) -> Option<i32> {
    let h = half(n)?;
    half(h)
}
```

```struck
let half(n: i32): Option<i32> {
  if (n % 2 == 0) {
    return Option.Some { value: n / 2 };
  }
  return Option.None;
}

let quarter(n: i32): Option<i32> {
  let h = half(n) |> try;
  return half(h);
}

let main() {
  print("{Option.isSome(quarter(8))}");
}
```

`try` returns early with the `None` or `Err`. It converts nothing: when the error types differ, you write the conversion with `Result.mapErr`. A `Result` that nothing reads is an error, T0058, where Rust warns. Chapter 11.

### Overflow, indexes and aborts

Overflow stops the program in every build, not only in debug builds, and wrapping has a name:

```struck
let main() {
  let big: i32 = 2147483647;
  let wrapped = big.wrappingAdd(1);
  print("{wrapped}");
}
```

An index out of range stops the program with the position, as in Rust. A panic aborts: there is no unwinding, and no `catch_unwind`.

### Methods

```rust
struct Counter { count: i32 }

impl Counter {
    fn bump(&mut self) { self.count += 1; }
    fn get(&self) -> i32 { self.count }
}
```

```struck-types
type Counter = { count: i32; }

impl Counter = {
  let bump(mut this): unit;
  let get(this): i32;
}
```

```struck
impl Counter = {
  let bump(mut this) { this.count += 1; }
  let get(this) { return this.count; }
}

let main() {
  let mut c = Counter { count: 0 };
  c.bump();
  print("{c.get()}");
}
```

`this` and `mut this` are the first of the three modes. The `.srd` has the signature, and the `.sr` the body, which may leave out types the `.srd` gives. A `mut this` method on a value that isn't `let mut` is T0073.

## Where the compiler does more

Struck infers more than Rust does, so the text says less, and SAI says the rest.

| What | Rust | Struck |
| --- | --- | --- |
| Lifetimes | Written in signatures. | Inferred. `struck explain symbol` and SAI `symbol.inspect` give what a result views. |
| Effects | None. | The compiler computes whether each function allocates, panics or does IO. `@effects` is written only where there is no body: a trait method, an `extern`. Chapter 10. |
| Derives | `#[derive(Clone, Debug, PartialEq)]` | Given to every type whose parts have them. |
| Layout | `#[repr(C)]`, `size_of` | `layout.inspect` gives the size, alignment and offset of every field, and `@repr(C)` asks for C's layout. |
| Fusion | Iterator adapters, optimized by LLVM. | A guaranteed rule: a pure chain of steps is one loop, or W0001 says why not. |
| Tooling | `rust-analyzer`, `cargo`, `clippy` | One interface, SAI. The commands, the editor and an agent read the same facts. Appendix B. |

## Commands

| Rust | Struck |
| --- | --- |
| `cargo new` | `struck init` |
| `cargo check` | `struck check` |
| `cargo build`, `--release` | `struck build`, `--mode release` |
| `cargo run` | `struck run start` |
| `cargo test` | `struck test` |
| `cargo fmt` | `struck fmt` |
| `cargo fix` | `struck fix` |
| `rustc --explain E0382` | `struck explain O0001` |
| `cargo semver-checks` | `struck api diff` |

## See also

- [01 §03.01 Design decisions](../design/01-foundation/03.01-design-decisions.md): every decision in one line.
- [02 §06.01 Ownership and borrowing](../design/02-memory/06.01-ownership-and-borrowing/index.md): the rules, mode by mode.
- Appendix A: the commands. Appendix C: the diagnostics. Appendix E: the same from C.
