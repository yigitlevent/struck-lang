use super::*;

#[test]
fn accepts_disjoint_column_and_row_field_borrows() {
    let source = "let step(mut t: Table<Player>, dt: f32) {\
           let ps: SliceMut<Vec2> = t.position; let vs: Slice<Vec2> = t.velocity; let hs: SliceMut<f32> = t.health;\
           ps[0].x = ps[0].x + vs[0].x * dt; hs[0] = 2.0; ps[1].y = 1.0; }\
         let flat(mut t: Table<Particle>) {\
           let xs: SliceMut<f32> = t.position.x; let ys: SliceMut<f32> = t.position.y; xs[0] = ys[0]; t.mass[0] = 1.0;\
           let e: ViewMut<f32> = t.position.x[0]; let g: View<f32> = t.position[1].y; e = g; }\
         let rows(t: Table<Player>): f32 {\
           let a = Table.row(t, 0); let b = Table.row(t, 1); let c = a; return a.health + b.health + c.position.x; }\
         let fields(mut t: Table<Player>): u32 {\
           let r = Table.rowMut(t, 0); let h: ViewMut<f32> = r.health; let i: View<u32> = r.id; h = 1.0; return i; }\
         let loops(mut t: Table<Player>): f32 {\
           for (let mut r in t) { r.health = r.health + 1.0; }\
           let mut sum: f32 = 0.0; for (let r in t) { sum = sum + r.health; }\
           for (let mut h in t.health) { h = 0.0; } return sum; }";
    let diagnostics = check_source(TABLES, source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// Distinct constant indexes of one column are distinct elements (07 §16.03).
#[test]
fn accepts_distinct_constant_indexes_of_one_column() {
    let diagnostics = check_source(
        TABLES,
        "let f(mut t: Table<Player>) { let a: ViewMut<f32> = t.health[0]; let b: View<f32> = t.health[1]; a = b; }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_overlapping_column_and_row_borrows() {
    for (source, code) in [
        // The same column twice.
        (
            "let f(mut t: Table<Player>) { let a: SliceMut<Vec2> = t.position; let b: SliceMut<Vec2> = t.position; a[0] = b[0]; }",
            "O0004",
        ),
        // Two indexes of one column that may be equal overlap.
        (
            "let f(mut t: Table<Player>, i: usize, j: usize) { let a: ViewMut<f32> = t.health[i]; let b: View<f32> = t.health[j]; a = b; }",
            "O0004",
        ),
        // A row view kept across `Table.push`.
        (
            "let f(mut t: Table<Player>, move p: Player): f32 { let r = Table.row(t, 0); \
             Table.push(t, move p); return r.health; }",
            "O0004",
        ),
        (
            "let f(move p: Player, move q: Player): f32 { let mut t: Table<Player> = Table.new(); \
             Table.push(mut t, move p); let r = Table.row(t, 0); Table.push(mut t, move q); return r.health; }",
            "O0004",
        ),
        // A row view or a handle lookup kept across an
        // operation that moves or removes rows.
        (
            "let f(mut t: Table<Player>): f32 { let r = Table.row(t, 0); let g = Table.remove(t, 1); return r.health; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Player>): f32 { let r = Table.row(t, 0); let g = Table.swapRemove(t, 1); return r.health; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Player>): f32 { let r = Table.row(t, 0); Table.clear(t); return r.health; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Player>): f32 { let r = Table.row(t, 0); \
             Table.sortBy(t, (q: Row<Player>) => { return q.id; }); return r.health; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Player>, h: Handle<Player>): f32 { let found = Table.get(t, h); \
             let g = Table.removeHandle(t, h); return match (found) { Some { value: r } => { r.health } None => { 0.0 } }; }",
            "O0004",
        ),
        // A row view while a `ViewMut` column is live.
        (
            "let f(mut t: Table<Player>) { let a: SliceMut<f32> = t.health; let r = Table.row(t, 0); a[0] = r.health; }",
            "O0004",
        ),
        // `rowMut` while a shared row view is live.
        (
            "let f(mut t: Table<Player>) { let r = Table.row(t, 0); let m = Table.rowMut(t, 1); m.health = r.health; }",
            "O0004",
        ),
        // Writing a column while the loop's row views borrow the table.
        (
            "let f(mut t: Table<Player>) { for (let r in t) { t.health[0] = r.health; } }",
            "O0004",
        ),
        // A non-`Copy` field moved out through a row view.
        (
            "let f(t: Table<Player>): String { let r = Table.row(t, 0); return r.name; }",
            "O0010",
        ),
        // A flattened subcolumn and an element of it written the other way.
        (
            "let f(mut t: Table<Particle>) { let c: SliceMut<f32> = t.position.x; let e: ViewMut<f32> = t.position[0].x; e = 1.0; c[0] = 2.0; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Particle>) { let e: ViewMut<f32> = t.position.x[0]; let g: View<f32> = t.position[1].x; e = g; }",
            "O0004",
        ),
        // A field borrowed out of a row view keeps the view's borrow of
        // the table.
        (
            "let f(mut t: Table<Player>, move p: Player) { let r = Table.rowMut(t, 0); \
             let h: ViewMut<f32> = r.health; Table.push(t, move p); h = 1.0; }",
            "O0004",
        ),
        (
            "let f(mut t: Table<Player>, h: Handle<Player>): f32 { let r = Table.row(t, 0); \
             let x: View<f32> = r.health; let gone = Table.removeHandle(t, h); return x; }",
            "O0004",
        ),
    ] {
        let diagnostics = check_source(TABLES, source);
        assert_eq!(count_code(&diagnostics, code), 1, "{source} {diagnostics:?}");
        assert_eq!(diagnostics.len(), 1, "{source} {diagnostics:?}");
    }
}

// A column of a field without `pub` is reachable only in the mirrored
// module, as the field is (02 §07.02). Reading counts, as writing always did (06 §15.12).
// The halves of `Slice.splitAtMut` are disjoint, so they
// are used together, split again, and taken from two columns of one table;
// both borrow the parent for as long as either is used (02 §07.04).
#[test]
fn accepts_split_halves_used_together() {
    let source = "let halves(mut v: Vec<f32>) {\
           let (a, b) = Slice.splitAtMut(v, 1); a[0] = b[0]; b[0] = a[0] + 1.0;\
           let (c, d) = Slice.splitAtMut(b, 1); c[0] = d[0]; a[0] = c[0]; }\
         let shared(v: Vec<f32>): usize {\
           let (a, b) = Slice.splitAt(v, 1); let (c, d) = Slice.splitAt(v, 0);\
           return Slice.len(a) + Slice.len(b) + Slice.len(c) + Slice.len(d); }\
         let columns(mut t: Table<Player>) {\
           let (lo, hi) = Slice.splitAtMut(mut t.health, 1);\
           let (p, q) = Slice.splitAtMut(mut t.position, 1);\
           lo[0] = hi[0]; p[0] = q[0]; hi[0] = lo[0]; }\
         let flat(mut t: Table<Particle>) {\
           let (a, b) = Slice.splitAtMut(mut t.position.x, 1);\
           let (c, d) = Slice.splitAtMut(mut t.position.y, 1);\
           a[0] = d[0]; c[0] = b[0]; }\
         let back(mut v: Vec<f32>) {\
           let (a, _) = Slice.splitAtMut(v, 1); a[0] = 1.0; let n = Vec.len(v); }\
         let pair() { let mut p: f32 = 1.0; let mut q: f32 = 2.0;\
           let ra: ViewMut<f32> = p; let rb: ViewMut<f32> = q;\
           let (a, b) = (ra, rb); a = b; b = 3.0; a = 4.0; }";
    let diagnostics = check_source(TABLES, source);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_private_column_outside_its_module() {
    let project = TempProject::new("ownership");
    project.write(
        "types/game.srd",
        "table Hidden { secret: i32; pub open: i32; }",
    );
    project.write(
        "src/main.sr",
        "import game(Hidden); let f(t: Table<Hidden>): i32 { return t.secret[0] + t.open[0]; }",
    );
    let diagnostics = project.diagnostics();
    assert_eq!(count_code(&diagnostics, "R0024"), 1, "{diagnostics:?}");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
}

// `Table.newIn(&arena)` holds the arena's borrow, as `Vec.newIn` does
// (02 §06.03).
#[test]
fn rejects_an_arena_table_that_outlives_its_arena() {
    let source = "let make(): Table<Player, Arena> { let arena = Arena.new(); \
                  let t: Table<Player, Arena> = Table.newIn(arena); return t; }";
    let diagnostics = check_source(TABLES, source);
    assert_eq!(count_code(&diagnostics, "O0005"), 1, "{diagnostics:?}");
}
