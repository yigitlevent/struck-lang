# orrery

A small orbital-traffic simulator written in Struck. A script places stars,
planets and ships and says how long to run. The program steps the system,
prints a report where the script asks for one, and ends with the events of
the run and a digest of it.

```text
# one star, two planets, four ships
star sol mass 1000 at 0 0 vel 0 0
planet terra mass 4 at 100 0 vel 0 3.16
planet ember mass 2 at -60 0 vel 0 -4.08
ship scout at 100 14 vel -1 3.16 fuel 60 chase terra gain 0.2
ship tug at -60 -9 vel 0.5 -3 fuel 1.5 brake ember
ship drifter at 0 150 vel -2.58 0 fuel 0 coast
ship icarus at 40 0 vel 0 0 fuel 0 coast
report
repeat 3 { run 400 report }
```

Struck has no file input yet, so this script is built in `src/main.sr`,
next to a broken one that shows the error path.

## Run it

```sh
struck build --root examples/orrery --link c/host.c -l m
examples/orrery/.out/x86_64-unknown-linux-gnu/debug/orrery
```

Inside the project, `struck run start` does both. The build needs `clang`.
`--link c/host.c` adds the C side of the FFI and `-l m` adds libm, for
`sqrt`.

## Layout

```text
examples/orrery/
├── struck.json         the manifest; `start` builds with the link flags
├── c/host.c            the C function that reads the bodies' columns for its digest
├── types/              every type lives here (.srd)
│   ├── vec2.srd        Vec2 and its operators                 ↔ src/vec2.sr
│   ├── world.srd       BodyKind, table Body, table Event, World, Summary
│   ├── pilot.srd       trait Autopilot, its three impls, Pilot ↔ src/pilot.sr
│   ├── gauge.srd       trait Gauge, Joules, their impls       ↔ src/gauge.sr
│   ├── journal.srd     Journal, with a destructor             ↔ src/journal.sr
│   └── script.srd      Token, ScriptError, OrderWord, CommandWord, Order, Command
└── src/                implementations (.sr), one module per file
    ├── main.sr         the scripts, command execution, reports
    ├── script.sr       text → tokens → commands
    ├── physics.sr      one tick: gravity, thrust, integration, crashes
    ├── host.sr         the `extern "C"` block and its safe wrappers
    └── format.sr       fixed-point numbers → text, padding
```

## What it exercises

| Part | Language feature |
| --- | --- |
| `table Body` | A `@handles` table, `@flatten` columns, `Row` and `RowMut` views, `Table.sortBy`, `Table.removeHandle` |
| `table Event` | A table of a union: one sub-table per variant, looped over without a tag check |
| `advance` in `physics.sr` | An effect-free kernel over two columns with `Slice.zipMut`; two columns of one table borrowed at once |
| `gravity` | `Slice.splitAtMut`, so one loop writes both bodies of a pair |
| `Autopilot` | A `@dyn` trait, `Box<dyn Autopilot>` in a `Vec`, a box replaced when a ship runs out of fuel |
| `Gauge` and `measured` | An associated type, a bound that pins it (`G: Gauge<Reading = R>, R: Show`), the prelude's `Show`, built in for `usize` and implemented by the project for `Joules` |
| `Vec2` | `Copy`, operator traits, `Mul<f64>` |
| Stale handles | A crashed ship's row is removed; its pilot's handle then finds nothing and `Vec.retain` drops the pilot |
| `Event.Crashed` | The removed row's `name` moves into the event: no copy |
| `script.sr` | Unions with payloads, a word read as a union of string literals (`CommandWord.tryFromText`), exhaustive `match`, tuples as results, `try`, `let rec` for nested `repeat` blocks, a function passed as a value (`skipWhile(bytes, at, isLetter)`) |
| `read` in `main.sr` | An `Arena`: the bytes and tokens of a script are freed together |
| `nameOf` | A returned borrow with two sources, `from registry, fallback` |
| `report` | A partial application, `cell($, 9)`; closures that capture; string literals with parts (`"tick {world.tick}: {stars}, …"`) |
| `describe`, `Census`, `hitBy` | `Sequence` pipelines: `filter`, `find`, `count` |
| `Journal` | A private field, `this: &mut Self` methods, a destructor that prints (`io`) |
| `host.sr`, `Summary` | `extern "C"`, `@link_name`, a `@repr(C)` record passed by reference, a `Table<Body>` passed to C as a record of column pointers (the `name` column left out, with an A0003 note), `unsafe` blocks behind wrappers |
| `BodyKind` | A union with numeric codes (`@repr(u8)`), used as a sort key |
| Everywhere | Effects computed from each body: none on the kernels, `alloc` on the parser, `io` on reports, `unsafe` where `sqrt` is reached; `@effects` only on the `extern` items |

## Output

```text
tick 0: stars 1, planets 2, ships 4, energy 36.62
  sol          0.00     0.00
  terra      100.00     0.00
  ember      -60.00     0.00
  scout      100.00    14.00
  tug        -60.00    -9.00
  drifter      0.00   150.00
  icarus      40.00     0.00
  scout -> terra, fuel 60.00
  tug -> ember, fuel 1.50
  drifter adrift, fuel 0.00
  icarus adrift, fuel 0.00
tick 400: stars 1, planets 2, ships 2, energy 36.98
  sol          0.05    -0.16
  terra       29.80    95.15
  ember       54.94   -23.12
  scout       29.46    99.70
  drifter    -95.14   115.60
  scout -> terra, fuel 48.45
  drifter adrift, fuel 0.00
tick 800: stars 1, planets 2, ships 2, energy 36.86
  sol          0.69     0.05
  terra      -81.90    56.55
  ember      -41.88    42.00
  scout      -82.35    61.07
  drifter   -146.27    28.27
  scout -> terra, fuel 41.01
  drifter adrift, fuel 0.00
tick 1200: stars 1, planets 2, ships 2, energy 36.48
  sol          0.55     0.90
  terra      -77.41   -61.37
  ember       19.79   -56.43
  scout      -77.92   -56.87
  drifter   -128.31   -71.38
  scout -> terra, fuel 33.10
  drifter adrift, fuel 0.00
events:
  tick 49: scout arrived
  tick 91: tug arrived
  tick 76: tug ran out of fuel
  tick 86: icarus crashed into sol
  tick 171: tug crashed into ember
digest 463861434
broken script, line 3: expected a number
-- journal closed --
```

The scout reaches terra and holds station beside it, burning fuel. The tug
runs out of fuel before it has matched ember's speed and later falls into
it. Icarus starts at rest and falls into the star. The drifter coasts on a
wide orbit. The last line before the journal closes is the broken script's
error. `main` returns 0 when the first script ran and the second was
rejected. A build in every mode (`--mode debug|release|small`) prints the same text.

## What it had to work around

Each of these checks, or should; the list is what the example avoided.

- **String literal variants.** `type Keyword = | "star" | "ship";` checks,
  but the native backend can't build a value of one or match on one, so the
  parser compares words with `==`.
- **A flattened field read whole.** `bodies.position[i]` checks, but the
  native backend has no lowering for it. `gravity` reads
  `bodies.position.x[i]` and `bodies.position.y[i]`.
- **A returned borrow of a loop item.** `for (let entry in registry) { return &entry.name; }`
  is O0005 in a function declared `from registry`, and so is the same
  through `Slice.find`. `nameOf` indexes: `&registry[i].name`.
- **A reference parameter behind `$`.** `padLeft($, 9)`, whose first
  parameter is a `&str`, is O0022: a lambda borrows it instead. `cell($, 9)`
  takes its number by value.
- **A borrow of a temporary.** `measured("stars", &Census { … }, …)` is
  T0073, so each gauge is bound to a local first.
- **No `break`, `continue` or `else if`.** Blocks may nest at most 4
  levels (P0027), so the lexer reads one token per call (`lexAt`) and
  returns early, and `fly` hands a pilot's turn to `steerTowards`.
- **No square root, no fixed decimals.** `sqrt` comes from libm. `Show`
  for a float writes its shortest digits, so `format.sr` writes two
  decimals by hand (`formatFixed`) and pads columns itself (roadmap row 94).
- **No file input.** The scripts are built in `main.sr`.
