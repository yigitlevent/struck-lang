# 18. A complete program

In this chapter you build one small program from an empty project: a report on a day of temperature readings. You choose the types first, then write the functions, a pipeline and a parallel loop, test them, and measure the result with the compiler. Every step uses something an earlier chapter taught, and the chapter links back to it.

## What the program does

A weather network has a few stations. Each reading has a station number, a temperature in degrees Celsius and a calibration offset. The program:

1. makes a table of readings;
2. adds each reading's offset to its temperature, on every core;
3. counts the readings of one station;
4. reports how many readings there are, their mean and how many are hot.

Make the project with `struck init station` and `cd station`. The code goes in `types/main.srd`, `src/main.sr` and `tests/main.tests.sr`.

## Step 1: plan the types

Put the types first. Once they are right, the functions follow from them (chapter 3 says why a module has two files).

Ask three questions of the data:

- **Is it many records that loops read a few fields of?** Yes: the readings. That is a `table` (chapter 8). The loop that counts a station reads only `station`, and the one that sums reads only `celsius`.
- **Is it a choice between kinds?** Yes: a temperature is cold, mild or hot. That is a union, and `match` makes every function that uses it cover each kind (chapter 4).
- **Is it a few values that go together?** Yes: the result of a report. That is a record.

```struck-types
table Reading {
  station: u32;
  celsius: f32;
  offset: f32;
}

type Band =
  | Cold
  | Mild
  | Hot;

type Report = {
  count: usize;
  mean: f32;
  hot: usize;
}
```

`station` is a `u32`, an unsigned 32-bit integer, since a station number is never negative. `celsius` and `offset` are `f32`. A `Report` is returned by value and holds only numbers, so it needs no `clone`.

Run `struck check`. It prints `no errors`, and the program does nothing.

## Step 2: make the data

`makeReadings(count)` builds a table of `count` readings. The temperature goes up from 0 to 39 and then starts again, and the stations are 0 to 3 in turn, so the numbers are easy to check by hand:

```struck id=make
let makeReadings(count: u32): Table<Reading> {
  let mut readings: Table<Reading> = Table.new();
  for (let mut i: u32 = 0; i < count; i = i + 1) {
    let celsius = f32.fromLossy(i % 40);
    Table.push(mut readings, Reading { station: i % 4; celsius: celsius; offset: 0.5 });
  }
  return readings;
}
```

- `Table.push(mut readings, …)` is chapter 8's push, marked `mut` at the call (chapter 5).
- A `u32` doesn't always fit in an `f32`, so `f32.from` refuses it (T0059). `f32.fromLossy` says that you accept a rounded result. There is no `as` in Struck: each conversion names what it does (chapter 2).
- The function returns `readings`, which moves it to the caller.

## Step 3: a union and a `match`

A temperature is cold below 10 degrees, hot from 30 and mild between. Early returns say it without `else if` (chapter 3):

```struck id=band
let band(celsius: f32): Band {
  if (celsius < 10.0) { return Band.Cold; }
  if (celsius < 30.0) { return Band.Mild; }
  return Band.Hot;
}

let isHot(celsius: f32): bool {
  return match (band(celsius)) {
    | Band.Hot  => { true }
    | Band.Cold => { false }
    | Band.Mild => { false }
  };
}
```

`isHot` names all three bands. If you add a fourth band to the union, this `match` stops compiling until you decide what the new band means: the compiler finds each place to change.

## Step 4: loops over rows and columns

Counting the readings of one station reads one column, and chapter 8's row loop reads it:

```struck id=station
let fromStation(readings: Table<Reading>, station: u32): usize {
  let mut found: usize = 0;
  for (let row in readings) {
    if (row.station == station) { found += 1; }
  }
  return found;
}
```

`row` is a `Row<Reading>`, a read view of one index of every column (chapter 8). Only `station` is read, so only that column is loaded.

## Step 5: a pipeline

The report needs the count, the mean and the number of hot readings. The count and the mean are one call each. The hot ones are a pipeline over the `celsius` column (chapter 9):

```struck id=report uses=band
let report(readings: Table<Reading>): Option<Report> {
  let count = Table.len(readings);
  if (count == 0) { return Option.None; }
  let hot = readings.celsius |> Slice.filter(isHot) |> Vec.count();
  let total = Slice.sum(readings.celsius);
  return Option.Some(Report { count: count; mean: total / f32.fromLossy(count); hot: hot });
}
```

- An empty table has no mean: the division would be `0.0 / 0.0`. The function gives `Option.None` for it, so the caller must say what an empty report means (chapter 11).
- `readings.celsius |> Slice.filter(isHot) |> Vec.count()` borrows the column, keeps the values `isHot` accepts and counts them. Nothing builds a list: the compiler fuses the chain into one loop, which step 9 checks.
- `Slice.sum` of floats adds in a fixed order that depends only on the length, so it gives the same answer on every run.

## Step 6: a parallel loop

Each reading's temperature should include its offset. Every row is independent, so the loop can run on every core (chapter 16):

```struck id=calibrate
let calibrate(mut readings: Table<Reading>) {
  parallel for (let mut row in Table.rowsMut(mut readings)) {
    row.celsius = row.celsius + row.offset;
  }
}
```

Each iteration owns its own `RowMut`, so no two iterations write the same place, and the compiler accepts it. Write the sum of all temperatures inside this loop and you get O0021.

## Step 7: `main`

```struck uses=make uses=calibrate uses=station uses=report uses=band
let main() {
  let mut readings = makeReadings(1000);
  calibrate(mut readings);
  let first = fromStation(readings, 0);
  print("station 0 has {first} readings");
  match (report(readings)) {
    | Option.Some { value } => { print("{value.count} readings, mean {value.mean}, {value.hot} hot"); }
    | Option.None           => { print("no readings"); }
  };
}
```

`struck run start` prints:

```text
station 0 has 250 readings
1000 readings, mean 20.0, 250 hot
```

Check it by hand. Each run of 40 readings holds the temperatures 0 to 39, whose mean is 19.5. The offset adds 0.5, so the mean is `20.0`. The temperatures 30 to 39 (30.5 to 39.5 after the offset) are hot: 10 in every 40, so 250 in 1000. One reading in four is from station 0: 250.

## Step 8: tests

A test is a block in `tests/main.tests.sr` that sees the module's functions without an `import` (chapter 14):

```struck-tests uses=make uses=calibrate uses=report uses=band
test "isHot splits at 30 degrees" {
  assert(isHot(35.0));
  assert(!isHot(20.0));
  assert(!isHot(5.0));
}

test "report counts the hot readings" {
  let readings = makeReadings(40);
  match (report(readings)) {
    | Option.Some { value } => {
        assert(value.count == 40);
        assert(value.hot == 10);
      }
    | Option.None => { assert(false); }
  };
}

test "calibrate adds the offset" {
  let mut readings = makeReadings(4);
  calibrate(mut readings);
  assert(readings.celsius[1] == 1.5);
}

test "an empty table has no report" {
  let readings = makeReadings(0);
  assert(report(readings) is .None);
}
```

`struck test` prints:

```text
ran 4 · failed 0 · not run 0
```

A test that fails shows the two sides. Change `value.hot == 10` to `value.hot == 9` and run `struck test`:

```text
FAIL tests/main.tests.sr:7 "report counts the hot readings"
  assert(value.hot == 9)
         left:  10
         right: 9

ran 4 · failed 1 · not run 0
```

Change it back.

## Step 9: measure it

`struck inspect performance` builds an entry function and reports what the compiler decided about it: allocations, copies, bounds checks, fused chains and parallel loops. The entry has no parameters, so write one that does the whole job with a large table:

```struck uses=make uses=calibrate uses=report uses=band
let measure(): usize {
  let mut readings = makeReadings(1000000);
  calibrate(mut readings);
  return match (report(readings)) {
    | Option.Some { value } => { value.hot }
    | Option.None           => { 0 }
  };
}
```

```sh
struck inspect performance --entry measure
```

The top of the report is the totals:

```text
Performance of `measure` at -O0

Guaranteed (33)
  move 17 · static call 10 · allocation 3 · dynamic call 1 · fusion 1 · parallel 1
```

Two lines are the ones to look for. The first is the fused chain:

```text
fusion: `Slice.filter` into `Vec.count` run as one loop, with no intermediate collection (src/main.sr:35:13)
```

The second is the parallel loop:

```text
parallel: `parallel for` split into one run of neighbouring iterations per worker, the first `count % workers` runs one longer; the workers need no scratch memory, and the first parallel loop of a run starts them (04 §11.02) (src/main.sr:41:3)
```

All three allocations come from `Table.push`, which grows the columns while `makeReadings` fills them. `report` allocates nothing.

To see what the fusion saves, write the same report with the middle of the chain bound to a name. A bound intermediate is a value the program keeps, so it is a real list:

```struck uses=make uses=calibrate uses=band
let reportCollected(readings: Table<Reading>): Option<Report> {
  let count = Table.len(readings);
  if (count == 0) { return Option.None; }
  let hotOnes = readings.celsius |> Slice.filter(isHot);
  let hot = Vec.len(hotOnes);
  let total = Slice.sum(readings.celsius);
  return Option.Some(Report { count: count; mean: total / f32.fromLossy(count); hot: hot });
}

let measureCollected(): usize {
  let mut readings = makeReadings(1000000);
  calibrate(mut readings);
  return match (reportCollected(readings)) {
    | Option.Some { value } => { value.hot }
    | Option.None           => { 0 }
  };
}
```

`struck inspect performance --entry measureCollected` now lists, under `main.reportCollected`:

```text
allocation: a call to `Slice.filter`, which allocates (src/main.sr:69:17)
move: a `Vec<&f32>` (src/main.sr:69:3)
```

A `Vec` of a million views is built to be counted once. The fused version has neither line. Delete `reportCollected` and `measureCollected` when you have read them: they were there to measure.

For the speed itself, build in release mode and run:

```sh
struck build --mode release
./.out/x86_64-unknown-linux-gnu/release/station
```

It prints the same two lines as the debug build. A release build optimizes the program; `struck inspect performance --level -O2` adds the optimizer's remarks, such as which calls were inlined. `--json` prints the same report as data, for a script or a coding agent (chapter 15).

## Where to go next

- **Split it into modules.** `makeReadings`, `calibrate` and the report are three jobs. Chapter 13 moves each into a file of its own and decides which names other files may use.
- **Handle a bad input.** Read the readings from a file, return `Result` from the parser, and use `try` for the errors (chapter 11).
- **Make it generic.** `report` works on a table of `Reading`. A trait (chapter 12) lets one function summarize any type that has a temperature.
- **Call C.** The same table crosses to a C function with `Table<Reading>` as a parameter (chapter 17).
- **Read the design.** [The language reference](../design/00-intro.md) is the source of truth for every rule this book used. The appendices list every `struck` command (appendix A) and how SAI works (appendix B).

## Exercise

Add a `Summary` of each station: for station `s`, the number of readings and the hottest temperature, using `fromStation` and a loop over `readings.celsius` and `readings.station` together. Test it on `makeReadings(8)`, where every station has two readings. Then call it from `measure` and run `struck inspect performance` to see what it allocates.

## See also

- [03 §09.04 Pipelines and transformations](../design/03-functional/09.04-pipelines-and-transformations/index.md): which chains fuse.
- [03 §10.02 Data parallelism](../design/03-functional/10.02-data-parallelism.md): the rule `parallel for` is checked by.
- [04 §11.04.08 The performance report](../design/04-compiler/11.04-optimization-priorities/11.04.08-performance-report.md): what each line means.
- [05 §13.05 Performance inspection](../design/05-tooling/13.05-performance-inspection.md): `struck inspect performance`.
- [05 §14.01.03 `struck test`](../design/05-tooling/14.01-command-line-interface/14.01.03-struck-test.md).
- [05 §14.01.05 `struck build`](../design/05-tooling/14.01-command-line-interface/14.01.05-struck-build.md): modes and artifacts.
