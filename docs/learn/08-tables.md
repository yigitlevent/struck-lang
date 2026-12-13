# 8. Tables

In this chapter you store records as a `table`: each field in a column of its own. You see why programs that loop over many values are faster that way, how to read and write a column, and how to work with one row.

## Why columns

A `Vec` of records keeps each record whole, one after the other: all of the first record's fields, then all of the second's. A loop that reads one field of every record still loads the other fields into the processor's cache, and throws them away.

A table keeps each field in its own list, a column. A loop over one field reads only that column, packed tight, and so it loads only what it uses. This layout is called a structure of arrays, and it is how fast simulations, games and data tools store their data.

| Storage | In memory | A loop over `mass` reads |
| --- | --- | --- |
| `Vec<Particle>` | `pos vel mass pos vel mass pos vel mass` | every field |
| `Table<Particle>` | `pos pos pos` · `vel vel vel` · `mass mass mass` | only `mass` |

In Struck the table is the default for a collection of records that a program loops over: you get it by declaring the type as a `table`.

## Declaring a `table`

A `table` is declared in `types/main.srd` like a record, with `table` in place of `type … =`:

```struck-types
type Vec2 = {
  x: f32;
  y: f32;
}

impl Vec2 = {
  when Copy;
}

table Particle {
  position: Vec2;
  velocity: Vec2;
  mass: f32;
}
```

`Vec2` is a small record that is `Copy` (chapter 5), so a column of them reads like a column of numbers.

A `Table<Particle>` holds the rows. You build one value as a record and push it; the table splits it into its columns:

```struck
let main() {
  let mut particles: Table<Particle> = Table.new();
  Table.push(mut particles, Particle {
    position: Vec2 { x: 0.0; y: 0.0 };
    velocity: Vec2 { x: 1.0; y: 2.0 };
    mass: 2.0;
  });
  Table.push(mut particles, Particle {
    position: Vec2 { x: 5.0; y: 5.0 };
    velocity: Vec2 { x: -1.0; y: 0.0 };
    mass: 3.0;
  });
  let count = Table.len(particles);
  print("{count} particles");
}
```

It prints `2 particles`.

## Reading and writing a column

`particles.mass` is the `mass` column. A `for` over it reads one value per row:

```struck
let totalMass(particles: Table<Particle>): f32 {
  let mut total = 0.0;
  for (let mass in particles.mass) {
    total += mass;
  }
  return total;
}
```

`particles.position[i]` is row `i` of the `position` column. It reads, and through a `mut` table it writes:

```struck
let step(mut particles: Table<Particle>) {
  let count = Table.len(particles);
  for (let mut i: usize = 0; i < count; i = i + 1) {
    let p = particles.position[i];
    let v = particles.velocity[i];
    particles.position[i] = Vec2 { x: p.x + v.x; y: p.y + v.y };
  }
}

let main() {
  let mut particles: Table<Particle> = Table.new();
  Table.push(mut particles, Particle {
    position: Vec2 { x: 0.0; y: 0.0 };
    velocity: Vec2 { x: 1.0; y: 2.0 };
    mass: 2.0;
  });
  step(mut particles);
  let moved = particles.position[0];
  print("now at {moved.x}, {moved.y}");
}
```

It prints `now at 1.0, 2.0`. The loop reads two columns and writes one; `mass` is never loaded.

Columns are separate places, so a loop may read one column while it writes another (chapter 6's rule applies to each column on its own).

## Rows: `Row<T>` and `RowMut<T>`

Sometimes you want one particle with all its fields. A row is a view of one index across every column:

| Get it with | Type | It can |
| --- | --- | --- |
| `Table.row(t, i)` | `Row<Particle>` | read each field |
| `Table.rowMut(mut t, i)` | `RowMut<Particle>` | read and write each field |
| `for (let row in t)` | `Row<Particle>` | visit every row |
| `for (let mut row in t)` | `RowMut<Particle>` | change every row |

```struck
let main() {
  let mut particles: Table<Particle> = Table.new();
  Table.push(mut particles, Particle {
    position: Vec2 { x: 0.0; y: 0.0 };
    velocity: Vec2 { x: 1.0; y: 2.0 };
    mass: 2.0;
  });
  Table.push(mut particles, Particle {
    position: Vec2 { x: 5.0; y: 5.0 };
    velocity: Vec2 { x: -1.0; y: 0.0 };
    mass: 3.0;
  });
  for (let mut row in particles) {
    row.mass = row.mass * 2.0;
  }
  let second: Row<Particle> = Table.row(particles, 1);
  print("second: mass {second.mass} at {second.position.x}");
}
```

It prints `second: mass 6.0 at 5.0`. `row.mass` reads like a record's field, but the row isn't a record in memory: each field comes from its own column.

A row is a view, so the table can't change shape while one is used. Pushing inside a loop over the same table is O0004:

```struck
let main() {
  let mut particles: Table<Particle> = Table.new();
  for (let row in particles) {
    Table.push(mut particles, Particle { // O0004
      position: row.position;
      velocity: row.velocity;
      mass: row.mass;
    });
  }
}
```

A push may move every column to a bigger block of memory, which would leave `row` pointing at freed memory. Collect the new rows in a `Vec` and push them after the loop.

## When a record in a list is the better choice

A table pays off when loops read a few fields of many rows. A `Vec` of records fits better when:

- **Each step uses the whole value**: a list of commands that each run in full.
- **The list is short**: a handful of settings, where layout makes no difference.
- **The records are passed around one at a time**: to and from functions that take a `Book`, as in chapter 7.

Changing your mind is cheap: `table Particle { … }` and `type Particle = { … }` declare the same fields, and a value is built and its fields read the same way. What changes is how you reach one element: `Table.row(t, i)` for a table, `v[i]` for a list.

## Ask the compiler

SAI's `layout.inspect` gives the layout of a type: each column of a table, or each field of a record, with its size. Run `struck --stdio` in the project and send two lines:

```sh
struck --stdio
{"jsonrpc":"2.0","id":1,"method":"sai.initialize","params":{"supported_schema_versions":["1.45.0"]}}
{"jsonrpc":"2.0","id":2,"method":"layout.inspect","params":{"type":{"module":"main","name":"Table<Particle>"},"target":"x86_64-unknown-linux-gnu"}}
```

The answer's `table` part lists the columns:

```json
{ "storage": "soa", "handles": false,
  "columns": [
    { "name": "position", "size": 8, "alignment": 4, "padding": 0, "flattened": false, "type": "Vec2" },
    { "name": "velocity", "size": 8, "alignment": 4, "padding": 0, "flattened": false, "type": "Vec2" },
    { "name": "mass", "size": 4, "alignment": 4, "padding": 0, "flattened": false, "type": "f32" } ] }
```

`"soa"` is the structure of arrays: three columns, and a loop over `mass` reads 4 bytes per row instead of 20. Ask for `Particle` alone to see the 20-byte record a `Vec<Particle>` would hold, with each field's offset. Appendix B explains the protocol.

## Exercise

Add a `charge: f32` column to `Particle`. Write `neutral(particles: Table<Particle>): usize` that counts the rows whose charge is `0.0`, by looping over the `charge` column alone. Then write the same count with `for (let row in particles)`, and check that both give the same answer.

## See also

- [02 §07.01 SoA-first collections](../design/02-memory/07.01-soa-first-collections.md): why tables are the default.
- [02 §07.02 Column and row access](../design/02-memory/07.02-column-and-row-access/index.md): columns, rows and handles.
- [02 §07.06.06 `Table`](../design/02-memory/07.06-standard-collection-api/07.06.06-table.md): every operation of a table.
- [04 §11.03.12 Schema: `layout.inspect`](../design/04-compiler/11.03-semantic-analysis-and-the-agent-interface/11.03.12-schema-layout-inspect.md): the full answer.
