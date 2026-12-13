# §07.02 Column and row access

[02 Memory](../index.md) · [Design documents](../../00-intro.md)

A table is reached in three ways: through a column, a contiguous `Slice` of one field for every row; through a row view, a short-lived borrow of one row; and, for a `@handles` table, through a handle, a stable identity of a row. Columns are the path for bulk processing. A table itself is never indexed (`t[i]` is T0067).

```struck-types
type Vec2 = { x: f32; y: f32; }
impl Vec2 = { when Copy; }
impl Vec2 = { when Add { type Output = Vec2; } }
impl Vec2 = { when Mul<f32> { type Output = Vec2; } }

table Player { id: u32; position: Vec2; velocity: Vec2; health: f32; }
```

```struck
impl Vec2 = {
  when Add {
    let add(this, other) { return Vec2 { x: this.x + other.x; y: this.y + other.y; }; }
  }
  when Mul<f32> {
    let mul(this, factor) { return Vec2 { x: this.x * factor; y: this.y * factor; }; }
  }
}

let simulate(mut players: Table<Player>, dt: f32) {
  let positions: SliceMut<Vec2> = players.position;
  let velocities: Slice<Vec2> = players.velocity;
  for (let (mut p, v) in Slice.zipMut(mut positions, velocities)) {
    p = p + v * dt;
  }
}
```

## Pages

1. [Columns](./07.02.01-columns.md): column places, bulk loops, borrows of columns and their elements, private fields.
2. [Flattened fields](./07.02.02-flattened-fields.md): the places of a `@flatten` field, gathered and scattered, never borrowed.
3. [Row views](./07.02.03-row-views.md): `Row<T>` and `RowMut<T>`, and what they borrow.
4. [Handles](./07.02.04-handles.md): stable generational row identities in a `@handles` table.
5. [Tables of a union](./07.02.05-tables-of-a-union.md): sub-tables per variant and the operations on the whole table.
6. [Sorted tables](./07.02.06-sorted-tables.md): rows kept in key order, and lookup by a key or a prefix of it.

## See also

- [§07.01 SoA-first collections](../07.01-soa-first-collections.md): `table` declarations
- [§07.04 Safety requirements](../07.04-safety-requirements/index.md): operations, splitting and iteration
