use super::*;

// `Slice.splitAt`/`splitAtMut` give the halves `[0, mid)` and `[mid, len)`
// (02 §07.04 "Splitting"), nested and on table columns.
#[test]
fn accepts_split_halves_written_together_nested_and_on_columns() {
    let got = returns(
        TABLES,
        "@effects(alloc) let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3); Vec.push(mut v, 4);\
           let (a, b) = Slice.splitAtMut(mut v, 2);\
           a[0] = b[1]; b[0] = a[1] * 10;\
           let (c, d) = Slice.splitAtMut(b, 1);\
           d[0] = c[0] + 1;\
           let (e, f) = Slice.splitAt(v, 0);\
           let (g, h) = Slice.splitAt(v[1..4], 3);\
           let lens: usize = Slice.len(e) * 1000 + Slice.len(f) * 100 + Slice.len(g) * 10 + Slice.len(h);\
           let mut t: Table<Player> = Table.new();\
           Table.push(mut t, Player { id: 1; position: Vec2 { x: 1; y: 2; }; health: 10; });\
           Table.push(mut t, Player { id: 2; position: Vec2 { x: 3; y: 4; }; health: 20; });\
           let (lo, hi) = Slice.splitAtMut(mut t.health, 1);\
           let (p, q) = Slice.splitAtMut(mut t.position, 1);\
           lo[0] = hi[0] + q[0].x; p[0].y = Slice.len(hi) == 1 ? 9 : 0;\
           if (lens != 430) { return -1; }\
           return v[0] * 1000 + v[1] * 100 + v[2] + v[3] * 0 + t.health[0] * 100000 + t.position[0].y * 10000000 + g[2] * 0;\
         }",
    );
    // v = [4, 2, 20, 21]; health[0] = 20 + 3; position[0].y = 9.
    assert_eq!(got, "92304220", "{got}");
}

#[test]
fn accepts_a_split_past_the_end_as_an_abort() {
    let (abort, _) = aborts(
        "",
        "@effects(alloc) let main(): usize {\
           let mut v: Vec<i32> = Vec.new(); Vec.push(mut v, 1);\
           let (a, b) = Slice.splitAt(v, 2);\
           return Slice.len(a) + Slice.len(b);\
         }",
    );
    assert!(
        matches!(
            abort,
            Abort::OutOfBounds {
                index: 2,
                length: 1,
                ..
            }
        ),
        "{abort:?}"
    );
}

#[test]
fn accepts_table_columns_rows_and_flattened_fields() {
    let got = returns(
        TABLES,
        "@effects(alloc) let main(): i32 {\
           let mut t: Table<Player> = Table.new();\
           Table.push(mut t, Player { id: 1; position: Vec2 { x: 1; y: 2; }; health: 10; });\
           Table.push(mut t, Player { health: 20; id: 2; position: Vec2 { x: 3; y: 4; }; });\
           t.health[0] = t.health[0] + 5;\
           t.position[1] = t.position[0];\
           let hs: ViewMut<Slice<i32>> = t.health;\
           hs[1] = hs[1] * 2;\
           let r = Table.rowMut(mut t, 1);\
           r.position.x = 7;\
           let mut sum = 0;\
           for (let row in t) { sum = sum + row.health + row.position.x; }\
           for (let mut row in t) { row.id = row.id + 1; }\
           let n: usize = Slice.len(t.health);\
           if (n != 2 || t.id[1] != 3) { return 0; }\
           let mut f: Table<Particle> = Table.new();\
           Table.push(mut f, Particle { position: Vec2 { x: 1; y: 2; }; mass: 3; });\
           f.position.x[0] = 5;\
           f.position[0].y = 6;\
           let p: Vec2 = f.position[0];\
           let ys: Slice<i32> = f.position.y;\
           return sum * 100 + p.x * 10 + ys[0];\
         }",
    );
    assert_eq!(got, "6356", "(15 + 1 + 40 + 7) * 100 + 5 * 10 + 6: {got}");
}

#[test]
fn accepts_a_stale_handle_as_none_also_after_its_slot_is_reused() {
    let got = returns(
        TABLES,
        "let id(found: Option<Row<Player>>): i32 {\
           return match (found) { Some { value: r } => { r.id } None => { 0 } };\
         }\
         @effects(alloc) let main(): i32 {\
           let mut t: Table<Player> = Table.new();\
           let v = Vec2 { x: 0; y: 0; };\
           let a = Table.pushHandle(mut t, Player { id: 1; position: v; health: 1; });\
           let b = Table.pushHandle(mut t, Player { id: 2; position: v; health: 2; });\
           let gone = Table.removeHandle(mut t, a);\
           let again = Table.removeHandle(mut t, a);\
           let c = Table.pushHandle(mut t, Player { id: 3; position: v; health: 3; });\
           let stale = id(Table.get(t, a));\
           let moved = id(Table.get(t, b));\
           let fresh = match (Table.getMut(mut t, c)) { Some { value: r } => { r.id } None => { 0 } };\
           let was = match (gone) { Some { value: p } => { p.id } None => { 0 } };\
           let none = match (again) { Some { value: p } => { p.id } None => { 9 } };\
           if (a == c || !(b == b)) { return 0; }\
           return stale * 10000 + moved * 1000 + fresh * 100 + was * 10 + none;\
         }",
    );
    assert_eq!(
        got, "2319",
        "stale 0, moved 2, fresh 3, was 1, none 9: {got}"
    );
}

#[test]
fn accepts_a_row_past_the_end_as_an_abort() {
    let (abort, _) = aborts(
        TABLES,
        "@effects(alloc) let main(): i32 {\
           let t: Table<Player> = Table.new();\
           let r = Table.row(t, 0);\
           return r.id;\
         }",
    );
    assert!(matches!(abort, Abort::OutOfBounds { .. }), "{abort:?}");
}

#[test]
fn accepts_row_to_owned_as_a_clone() {
    let got = returns(
        "type Item = { n: i32; } impl Clone for Item = { let clone(this): Self; }",
        "impl Clone for Item = { let clone(this) { return Item { n: this.n + 100; }; } }\
         @effects(alloc) let main(): i32 {\
           let mut t: Table<Item> = Table.new();\
           Table.push(mut t, Item { n: 1; });\
           let own: Item = Row.toOwned(Table.row(t, 0));\
           return own.n + t.n[0];\
         }",
    );
    assert_eq!(got, "102", "{got}");
}

// Whole table: columns in reverse declaration order, rows in reverse index
// order, a flattened field's subfields in its place (02 §07.04).
#[test]
fn accepts_a_table_destroyed_column_by_column() {
    let (outcome, log) = drops(
        "type Two = { a: Guard; b: Guard; }\
         table Pack { first: Guard; @flatten pair: Two; last: Guard; }",
        "@effects(alloc) let main(): i32 {\
           let mut t: Table<Pack> = Table.new();\
           for (let mut k = 0; k < 2; k = k + 1) {\
             let g = (n: i32) => { return Guard { id: k * 4 + n; }; };\
             Table.push(mut t, Pack { last: g(4); pair: Two { b: g(3); a: g(2); }; first: g(1); });\
           }\
           return 0; }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    let want = [8, 4, 7, 3, 6, 2, 5, 1].map(|id| format!("Guard {{ id: {id} }}"));
    assert_eq!(log, want, "{log:?}");
}

// 02 §07.01: a handle's generation starts at 1 and is never 0, the niche
// `Option<Handle<T>>` uses.
#[test]
fn accepts_handles_whose_first_generation_is_one() {
    let mut handles = Handles::default();
    let (slot, generation) = handles.insert(0);
    assert_eq!(
        (slot, generation),
        (0, 1),
        "the first handle is slot 0, generation 1"
    );
    assert_eq!(
        handles.remove(slot, generation),
        Some(0),
        "the handle removes its row"
    );
    let (again, next) = handles.insert(0);
    assert_eq!(
        (again, next),
        (0, 2),
        "the reused slot moves to generation 2"
    );
}

// Every operation moves whole rows: each row's fields stay together, and a
// handle follows its row until the row is removed.
#[test]
fn accepts_table_mutation_keeping_rows_and_handles_together() {
    let got = returns(
        TABLES,
        &format!(
            "{TABLE_IDS}\
             @effects(alloc) let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let a = Table.pushHandle(mut t, make(1));\
               let b = Table.pushHandle(mut t, make(2));\
               Table.insert(mut t, 0, make(3));\
               let c = Table.pushHandle(mut t, make(4));\
               Table.sortBy(mut t, (r: Row<Player>) => {{ return 0 - r.id; }});\
               let gone = Table.remove(mut t, 1);\
               Table.retain(mut t, (r: Row<Player>) => {{ return r.id != 2; }});\
               let mut other: Table<Player> = Table.new();\
               Table.push(mut other, make(5));\
               Table.extend(mut t, move other);\
               let mut list: Vec<Player> = Vec.new();\
               Vec.push(mut list, make(6));\
               Table.extendRows(mut t, move list);\
               Table.reserve(mut t, 8);\
               let moved = Table.swapRemove(mut t, 0);\
               for (let row in t) {{ if (row.health != row.id * 10 || row.position.x != row.id) {{ return 0; }} }}\
               let ids = t.id[0] * 100 + t.id[1] * 10 + t.id[2];\
               let handles = id(Table.get(t, a)) * 100 + id(Table.get(t, b)) * 10 + id(Table.get(t, c));\
               Table.clear(mut t);\
               if (Table.len(t) != 0 || id(Table.get(t, a)) != 0) {{ return 1; }}\
               return ids * 100000 + handles * 100 + gone.id * 10 + moved.id;\
             }}"
        ),
    );
    assert_eq!(
        got, "61510034",
        "rows 6 1 5; handles a 1, b 0, c 0; removed 3, 4: {got}"
    );
}

// A removed row's fields go in reverse declaration order, whatever order
// it was built in; `retain` drops each rejected row at once; `clear`
// destroys as a whole table does (02 §07.04).
#[test]
fn accepts_table_rows_destroyed_in_declaration_order() {
    let (outcome, log) = drops(
        "table Pack { first: Guard; last: Guard; }",
        "let g(n: i32): Guard { return Guard { id: n; }; }\
         let take(mut t: Table<Pack>) { let r = Table.remove(t, 0); }\
         let swap(mut t: Table<Pack>) { let r = Table.swapRemove(t, 0); }\
         @effects(alloc) let main(): i32 {\
           let mut t: Table<Pack> = Table.new();\
           for (let mut k = 0; k < 4; k = k + 1) {\
             Table.push(mut t, Pack { last: g(k * 2 + 2); first: g(k * 2 + 1); });\
           }\
           take(mut t);\
           swap(mut t);\
           Table.retain(mut t, (r: Row<Pack>) => { return r.first.id != 5; });\
           Table.push(mut t, Pack { first: g(9); last: g(10); });\
           Table.clear(mut t);\
           return Table.len(t) == 0 ? 0 : 1; }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    let want = [2, 1, 4, 3, 6, 5, 10, 8, 9, 7].map(|id| format!("Guard {{ id: {id} }}"));
    assert_eq!(log, want, "{log:?}");
}

// `insert` past the end and `remove`/`swapRemove` at or past it abort
// (02 §07.04), and the table is left as it was.
#[test]
fn accepts_a_table_index_past_the_end_as_an_abort() {
    for (body, report) in [
        ("Table.insert(mut t, 2, make(2));", "index 2, length 1"),
        ("let r = Table.remove(mut t, 1);", "index 1, length 1"),
        ("let r = Table.swapRemove(mut t, 1);", "index 1, length 1"),
    ] {
        let (abort, got) = aborts(
            TABLES,
            &format!(
                "{TABLE_IDS} @effects(alloc) let main() {{ let mut t: Table<Player> = Table.new(); \
                 Table.push(mut t, make(1)); {body} }}"
            ),
        );
        assert!(
            matches!(abort, Abort::OutOfBounds { .. }),
            "{body}: {abort:?}"
        );
        assert!(got.ends_with(report), "{body}: {got}");
    }
}

// A failed `tryExtend` gives the other table back whole: its handles
// still find their rows.
#[test]
fn accepts_a_failed_try_extend_giving_the_table_back_with_its_handles() {
    let run = run_with_budget(
        TABLES,
        &format!(
            "{TABLE_IDS}\
             @effects(alloc) let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let mut o: Table<Player> = Table.new();\
               let a = Table.pushHandle(mut o, make(1));\
               let b = Table.pushHandle(mut o, make(2));\
               return match (Table.tryExtend(mut t, move o)) {{\
                 Result.Ok ok => {{ 0 }}\
                 Result.Err err => {{\
                   let mut back = err.error.value;\
                   let first = Table.remove(mut back, 0);\
                   let n: usize = Table.len(t);\
                   n == 0 ? first.id * 100 + id(Table.get(back, b)) * 10 + id(Table.get(back, a)) : 9\
                 }}\
               }};\
             }}"
        ),
        1,
    );
    assert_eq!(
        run.outcome,
        Outcome::Returned("120".into()),
        "row 1 removed, b finds 2, a stale, t empty: {run:?}"
    );
}

#[test]
fn accepts_a_drain_leaving_the_vec_empty_and_table_rows() {
    let got = returns(
        "table Cask { v: usize; }",
        "@effects(alloc) let main(): usize { let mut v: Vec<usize> = Vec.new(); Vec.push(mut v, 4); Vec.push(mut v, 5);\
           let drained: Vec<usize> = Vec.drain(mut v) |> Sequence.collect();\
           let mut t: Table<Cask> = Table.new(); Table.push(mut t, Cask { v: 2; }); Table.push(mut t, Cask { v: 3; });\
           for (let r in Table.rowsMut(mut t)) { r.v = r.v * 10; }\
           let total = Table.rows(t) |> Sequence.fold(Vec.len(v), (acc: usize, r: Row<Cask>) => { return acc + r.v; });\
           return Vec.len(v) * 1000 + Slice.sum(drained) * 100 + total; }",
    );
    assert_eq!(got, "950", "empty v, 4 + 5, 20 + 30: {got}");
}

#[test]
fn accepts_chunks_of_size_zero_as_an_abort() {
    let (abort, _) = aborts(
        "",
        "let main(): usize { let v: Array<i32, 2> = Array.filled(1); return Slice.chunks(v, 0) |> Sequence.count(); }",
    );
    assert!(matches!(abort, Abort::Panic { .. }), "{abort:?}");
}

// A table of a union keeps one sub-table per variant (02 §07.01): a push
// goes to its variant's sub-table, `len` counts every sub-table, and a
// sub-table is a table of its own.
#[test]
fn accepts_a_table_of_a_union_run_per_variant() {
    let got = returns(
        "type Vec2 = { x: i32; y: i32; }\
         type schema Square = { side: i32; }\
         table Shape | Circle { @flatten centre: Vec2; radius: i32; } | Square | Dot;",
        "@effects(alloc) let main(): i32 {\
           let mut shapes: Table<Shape> = Table.new();\
           Table.push(mut shapes, Shape.Circle { centre: Vec2 { x: 1; y: 2; }; radius: 3; });\
           Table.push(mut shapes, Shape.Square { side: 4; });\
           Table.push(mut shapes, Shape.Dot);\
           Table.push(mut shapes, Shape.Circle { centre: Vec2 { x: 5; y: 6; }; radius: 7; });\
           let pushed = Table.tryPush(mut shapes, Shape.Dot);\
           let circles: ViewMut<Table<Shape.Circle, Global>> = shapes.Circle;\
           circles.radius[0] = circles.radius[0] + 10;\
           let mut sum = 0;\
           for (let c in shapes.Circle) { sum = sum + c.radius * 100 + c.centre.x; }\
           let removed = Table.swapRemove(mut shapes.Circle, 0);\
           let n: usize = Table.len(shapes);\
           let dots: usize = Table.len(shapes.Dot);\
           return sum * 100 + i32.fromLossy(n) * 10 + i32.fromLossy(dots) + shapes.Square.side[0] * 0 + shapes.Circle.centre.y[0] * 100000;\
         }",
    );
    // sum = 13 * 100 + 1 + 7 * 100 + 5 = 2006; n = 4; dots = 2; y = 6
    // once the first circle is swapped out.
    assert_eq!(got, "800642", "{got}");
}

#[test]
fn accepts_a_table_of_a_union_destroyed_sub_table_by_sub_table() {
    let (outcome, log) = drops(
        "table Held | First { a: Guard; b: Guard; } | Second { c: Guard; }",
        "@effects(alloc) let main(): i32 {\
           let mut t: Table<Held> = Table.new();\
           Table.push(mut t, Held.First { a: Guard { id: 1; }; b: Guard { id: 2; }; });\
           Table.push(mut t, Held.Second { c: Guard { id: 3; }; });\
           Table.push(mut t, Held.First { b: Guard { id: 5; }; a: Guard { id: 4; }; });\
           Table.push(mut t, Held.Second { c: Guard { id: 6; }; });\
           return 0; }",
    );
    assert_eq!(outcome, Outcome::Returned("0".into()), "{outcome:?}");
    // Sub-tables in reverse declaration order; in each, columns in reverse
    // declaration order, rows in reverse index order.
    let want = [6, 3, 5, 2, 4, 1].map(|id| format!("Guard {{ id: {id} }}"));
    assert_eq!(log, want, "{log:?}");
}
