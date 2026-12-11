# calculator

A calculator session written in Struck. Each line is evaluated twice:
with `i64` (integer division, as in C) and with exact fractions. Lines can
assign variables (`x = 2 * 7`), use `ans` for the last result, and call
`max`, `min` and `abs`. Arithmetic is checked: overflow and division by
zero are errors, not crashes.

```text
examples/calculator/
├── struck.json         the manifest (`struck init`'s, named `calculator`)
├── struck-lock.json    empty: the project has no dependencies
├── AGENTS.md           the guide `struck init` writes for agents
├── .gitignore          ignores `.out/`, where `struck build` writes
├── types/              every type lives here (.srd)
│   ├── token.srd       Token, TokenKind, Symbol
│   ├── lexer.srd       Lexing, Pending: the lexer's fold state
│   ├── ast.srd         Expr, BinOp, Builtin, Statement
│   ├── error.srd       CalcError
│   ├── arith.srd       trait Arith; impl for i64        ↔ src/arith.sr
│   ├── fraction.srd    Fraction and its trait impls     ↔ src/fraction.sr
│   └── session.srd     Binding<N>, Session<N>, table Entry
└── src/                implementations (.sr), one module per file
    ├── main.sr         runs the session, checks every answer, prints a summary
    ├── lexer.sr        line → Vec<Token>
    ├── parser.sr       Vec<Token> → Statement (recursive descent, boxed tree)
    ├── eval.sr         Statement → N, generic over `N: Arith + Ord + Copy`
    ├── arith.sr        checked i64 arithmetic
    ├── fraction.sr     exact rationals: operators, Ord (Eq derived)
    ├── format.sr       errors and results → text
    └── list.sr         `pushed`, a by-value Vec.push
```

## What it exercises

| Part | Language feature |
| --- | --- |
| `Expr` with `Box<Expr>` children | Recursive unions, `Box`, `ref` patterns, `&**inner` |
| One tree, two number types | A user trait (`Arith`) with an `i64` impl, generic functions with bounds |
| `Fraction` | Private fields, inherent `impl`, a derived `Eq`, a written `Ord`, operator traits with `Output = Option<Fraction>` |
| Variables and `ans` | Generic records (`Session<N>`), closures in `Slice.find` and `Vec.retain` |
| `max`, `min`, `abs` | `Ordering`, arity checks |
| `Symbol` | A payload-free union compared through its numeric codes (`Symbol.toRepr`) |
| Summary | A `table` with column slices (`Slice.sum(&history.value)`), `Sequence` pipelines, `Table.sortBy` |
| Lexer | A `Vec.fold` over the line's enumerated bytes whose step pushes tokens: a step's function may allocate |
| Parser | Recursion with the position passed by value, `try` through tuples |
| Output lines | String literals with parts (`"{count} results, sum {total}, …"`), each part shown through the prelude's `Show` |
| Everywhere | `Result` errors with byte offsets; effects computed from each body, `@effects(alloc)` stated only on the `Arith` trait's `format` |

## Expected output

```text
7 / 2  =>  3  |  exact: 7/2
1 / 3 + 1 / 6  =>  0  |  exact: 1/2
x = 2 * (3 + 4)  =>  14  |  exact: 14
y = x / 4  =>  3  |  exact: 7/2
x * y - ans  =>  39  |  exact: 91/2
max(x, y * 5) % 4  =>  3  |  exact: 3/2
abs(1 - 10) + min(2, -3)  =>  6  |  exact: 6
-ans * -ans  =>  36  |  exact: 36
1 / 7 * 7  =>  0  |  exact: 1
z + 1  =>  error: unknown name at 0  |  exact: error: unknown name at 0
max(1)  =>  error: wrong number of arguments at 0  |  exact: error: wrong number of arguments at 0
foo(2)  =>  error: unknown function at 0  |  exact: error: unknown function at 0
9223372036854775807 + 1  =>  error: overflow at 20  |  exact: error: overflow at 20
10 / (5 - 5)  =>  error: division by zero at 3  |  exact: error: division by zero at 3
(1 + 2  =>  error: missing ')' at 6  |  exact: error: missing ')' at 6
3 $ 4  =>  error: unexpected character at 2  |  exact: error: unexpected character at 2
x =   =>  error: unexpected token at 4  |  exact: error: unexpected token at 4
9 results, sum 104, largest 39, median 3
3 of them agree with exact arithmetic
```

`main` returns the number of lines whose answers differed from the
expected ones, so exit code 0 means every line passed. The output is
worked out by hand: the program has been type-checked, never run.

## What it is waiting on

- **Package-wide types.** 06 §15.12 says every type in `types/` is
  visible to every module, but the resolver only looks in the module's own
  mirror (`types/lexer.srd` ↔ `src/lexer.sr`), its imports and the prelude.
  So today `src/parser.sr` can't see `Token`. Merged into one
  `types/main.srd` + `src/main.sr`, the code checks with no diagnostics.
- **A `struck run` / `struck build` command.** The CLI only has `--stdio`
  (SAI); the native backend is reachable from Rust tests only.
- **stdin.** With input, `main` would become a read-eval-print loop.

The friction met while writing it is collected in
[Possible functional programming ideas](../../docs/plan/roadmap-rows-details.md#functional-programming).
