use super::*;

// ----- Tables (02 §07.01–§07.04) -------------------------------

const POINTS: &str = "table Point { x: i32; big: i64; tag: u8; }";

// Rows go in whole; each column is a slice over every row.
#[test]
fn accepts_table_pushes_columns_and_rows_natively() {
    returns_project(
        POINTS,
        "let main(): i64 {\
           let mut t: Table<Point> = Table.new();\
           for (let mut k: i32 = 0; k < 9; k = k + 1) {\
             Table.push(mut t, Point { x: k; big: 100 + i64.from(k); tag: 7; });\
           }\
           t.x[2] = 50;\
           t.big[3] += 1000;\
           let r = Table.row(t, 2);\
           let mut w = Table.rowMut(mut t, 4);\
           w.tag = 9;\
           let xs: Slice<i32> = t.x;\
           let mut sum: i64 = 0;\
           for (let x in xs) { sum = sum + i64.from(x); }\
           let tail: Slice<i64> = t.big[7..9];\
           return sum * 1000000 + t.big[3] + i64.fromLossy(Slice.len(t.x)) * 10000 + tail[1] + i64.fromLossy(Table.len(t)) + i64.from(t.tag[4]);\
         }",
        "84091229",
    );
}

const PLAYERS: &str = "type Vec2 = { x: i32; y: i32; } impl Vec2 = { when Copy; }\
     @handles table Player { id: i32; position: Vec2; health: i32; }";

const PLAYER_IDS: &str = "let id(found: Option<Row<Player>>): i32 {\
       return match (found) { Some { value: r } => { r.id } None => { 0 } };\
     }\
     let make(n: i32): Player { return Player { id: n; position: Vec2 { x: n; y: 0; }; health: n * 10; }; }";

// Every operation moves whole rows, and a handle follows its row until the
// row is removed; a removed row's handle is stale (02 §07.02, §07.04).
#[test]
fn accepts_table_mutation_keeping_rows_and_handles_together_natively() {
    returns_project(
        PLAYERS,
        &format!(
            "{PLAYER_IDS}\
             let main(): i64 {{\
               let mut t: Table<Player> = Table.new();\
               let a = Table.pushHandle(mut t, make(1));\
               let b = Table.pushHandle(mut t, make(2));\
               Table.insert(mut t, 0, make(3));\
               let c = Table.pushHandle(mut t, make(4));\
               let gone = Table.remove(mut t, 1);\
               let mut other: Table<Player> = Table.new();\
               Table.push(mut other, make(5));\
               Table.extend(mut t, move other);\
               let mut list: Vec<Player> = Vec.new();\
               Vec.push(mut list, make(6));\
               Table.extendRows(mut t, move list);\
               Table.reserve(mut t, 8);\
               let moved = Table.swapRemove(mut t, 0);\
               for (let row in t) {{ if (row.health != row.id * 10 || row.position.x != row.id) {{ return 0; }} }}\
               let ids = t.id[0] * 1000 + t.id[1] * 100 + t.id[2] * 10 + t.id[3];\
               let handles = id(Table.get(t, a)) * 100 + id(Table.get(t, b)) * 10 + id(Table.get(t, c));\
               let same = if (a == a && a != b) {{ 1 }} else {{ 0 }};\
               match (Table.getMut(mut t, c)) {{ Some {{ value: r }} => {{ r.health = 7; }} None => {{ }} }};\
               let removed = match (Table.removeHandle(mut t, b)) {{ Some {{ value: p }} => {{ p.id }} None => {{ 0 }} }};\
               let again = match (Table.removeHandle(mut t, b)) {{ Some {{ value: p }} => {{ p.id }} None => {{ 9 }} }};\
               let d = Table.pushHandle(mut t, make(8));\
               let reused = id(Table.get(t, d)) * 10 + id(Table.get(t, b));\
               Table.clear(mut t);\
               if (Table.len(t) != 0 || id(Table.get(t, a)) != 0) {{ return 1; }}\
               return i64.from(ids) * 1000000000000 + i64.from(handles) * 1000000000 + i64.from(gone.id) * 100000000 + i64.from(moved.id) * 10000000 + i64.from(same) * 1000000 + i64.from(removed) * 100000 + i64.from(again) * 10000 + i64.from(reused);\
             }}"
        ),
        "6245024131290080",
    );
}

// A handle shows as the interpreter shows it, and `Option<Handle<T>>`
// uses the handle's niche: generation 0 is `None` (02 §07.05).
#[test]
fn accepts_handles_shown_and_held_in_an_option_natively() {
    returns_project(
        PLAYERS,
        &format!(
            "{PLAYER_IDS}\
             let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let a = Table.pushHandle(mut t, make(1));\
               let mut kept: Option<Handle<Player>> = Option.None;\
               let before = match (kept) {{ Some {{ value: h }} => {{ 1 }} None => {{ 0 }} }};\
               kept = Option.Some {{ value: a }};\
               let after = match (kept) {{ Some {{ value: h }} => {{ id(Table.get(t, h)) }} None => {{ 0 }} }};\
               return before * 10 + after;\
             }}"
        ),
        "1",
    );
}

// Rows are destroyed as the interpreter destroys them: a removed row's
// fields in reverse declaration order, a whole table column by column
// from the last, rows last first within each (02 §07.04).
#[test]
fn accepts_table_rows_destroyed_in_the_interpreters_order_natively() {
    logs(
        "table Pack { first: Guard; last: Guard; }",
        "let g(n: i32): Guard { return Guard { id: n; }; }\
         let take(mut t: Table<Pack>) { let r = Table.remove(t, 0); }\
         let swap(mut t: Table<Pack>) { let r = Table.swapRemove(t, 0); }\
         let main(): i32 {\
           let mut t: Table<Pack> = Table.new();\
           for (let mut k = 0; k < 4; k = k + 1) {\
             Table.push(mut t, Pack { last: g(k * 2 + 2); first: g(k * 2 + 1); });\
           }\
           take(mut t);\
           swap(mut t);\
           Table.push(mut t, Pack { first: g(9); last: g(10); });\
           Table.clear(mut t);\
           let mut whole: Table<Pack> = Table.new();\
           Table.push(mut whole, Pack { first: g(11); last: g(12); });\
           Table.push(mut whole, Pack { first: g(13); last: g(14); });\
           return if (Table.len(t) == 0) { 0 } else { 1 }; }",
        "0",
        &[
            "Guard { id: 2 }",
            "Guard { id: 1 }",
            "Guard { id: 4 }",
            "Guard { id: 3 }",
            "Guard { id: 10 }",
            "Guard { id: 6 }",
            "Guard { id: 8 }",
            "Guard { id: 9 }",
            "Guard { id: 5 }",
            "Guard { id: 7 }",
            "Guard { id: 14 }",
            "Guard { id: 12 }",
            "Guard { id: 13 }",
            "Guard { id: 11 }",
        ],
    );
}

// A table in an arena, and each `try` form past the budget giving its
// rows back (02 §06.03, §07.04).
#[test]
fn accepts_tables_in_an_arena_and_try_forms_past_the_budget_natively() {
    returns_project(
        PLAYERS,
        &format!(
            "{PLAYER_IDS}\
             let main(): i32 {{\
               let arena = Arena.new();\
               let mut t: Table<Player, Arena> = Table.newIn(arena);\
               let mut handles: Vec<Handle<Player>> = Vec.new();\
               for (let mut k: i32 = 1; k < 40; k = k + 1) {{ Vec.push(mut handles, Table.pushHandle(mut t, make(k))); }}\
               let gone = Table.remove(mut t, 3);\
               let found = id(Table.get(t, handles[30]));\
               let mut sum: i32 = 0;\
               for (let row in t) {{ sum = sum + row.health; }}\
               return sum + found * 100000 + gone.id;\
             }}"
        ),
        "3107764",
    );
    let project = TempProject::with_files(
        "native",
        PLAYERS,
        &format!(
            "{PLAYER_IDS}\
             let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let a = match (Table.tryPush(mut t, make(1))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let b = match (Table.tryPushHandle(mut t, make(2))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let c = match (Table.tryInsert(mut t, 0, make(3))) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ err.error.value.id }} }};\
               let d = match (Table.tryReserve(mut t, 1)) {{ Result.Ok ok => {{ 0 }} Result.Err err => {{ 4 }} }};\
               let list: Vec<Player> = Vec.new();\
               let e = match (Table.tryExtendRows(mut t, move list)) {{ Result.Ok ok => {{ 5 }} Result.Err err => {{ 0 }} }};\
               let mut o: Table<Player> = Table.new();\
               let f = match (Table.tryExtend(mut t, move o)) {{ Result.Ok ok => {{ 6 }} Result.Err err => {{ 0 }} }};\
               let n: usize = Table.len(t);\
               return if (n == 0) {{ a * 100000 + b * 10000 + c * 1000 + d * 100 + e * 10 + f }} else {{ 0 }};\
             }}"
        ),
    );
    if let Some((did, _)) = compare_within(&project, Some(0)) {
        assert_eq!(did, Did::Returned("123456".to_owned()), "{did:?}");
    }
    let project = TempProject::with_files(
        "native",
        PLAYERS,
        &format!(
            "{PLAYER_IDS}\
             let main(): i32 {{\
               let mut t: Table<Player> = Table.new();\
               let mut o: Table<Player> = Table.new();\
               let a = Table.pushHandle(mut o, make(1));\
               let b = Table.pushHandle(mut o, make(2));\
               return match (Table.tryExtend(mut t, move o)) {{\
                 Result.Ok ok => {{ 0 }}\
                 Result.Err err => {{\
                   let mut back = err.error.value;\
                   let first = Table.remove(mut back, 0);\
                   first.id * 100 + id(Table.get(back, b)) * 10 + id(Table.get(back, a))\
                 }}\
               }};\
             }}"
        ),
    );
    if let Some((did, _)) = compare_within(&project, Some(1)) {
        assert_eq!(did, Did::Returned("120".to_owned()), "{did:?}");
    }
}

// An index past the end aborts at the call, as in the interpreter.
#[test]
fn accepts_table_indexes_past_the_end_as_aborts_natively() {
    for (body, report) in [
        ("Table.insert(mut t, 2, make(2));", "1:"),
        ("let r = Table.remove(mut t, 1);", "1:"),
        ("let r = Table.swapRemove(mut t, 1);", "1:"),
        ("let r = Table.row(t, 1);", "1:"),
        ("let x = t.id[3];", "1:"),
        ("let r = Table.rowMut(mut t, 5);", "1:"),
    ] {
        let project = TempProject::with_files(
            "native",
            PLAYERS,
            &format!(
                "{PLAYER_IDS} let main() {{ let mut t: Table<Player> = Table.new(); \
                 Table.push(mut t, make(1)); {body} }}"
            ),
        );
        if let Some((did, _)) = compare_project(&project) {
            assert!(
                matches!(&did, Did::Aborted(text) if text.contains("index") && text.contains(report)),
                "{body}: {did:?}"
            );
        }
    }
}

// `Row.toOwned` of a row whose record writes no `clone` runs the derived
// one (01 §05.04.07).
#[test]
fn accepts_a_row_with_a_derived_clone_owned_natively() {
    returns_project(
        "table Player { hp: i32; }",
        "let main(): i32 { let mut t: Table<Player> = Table.new(); Table.push(mut t, Player { hp: 7 }); let p = Row.toOwned(Table.row(t, 0)); return p.hp; }",
        "7",
    );
}

// `Row.toOwned` clones the row out of its columns.
#[test]
fn accepts_a_row_cloned_out_of_its_table_natively() {
    logs(
        "impl Guard = { when Clone { let clone(this): Guard; } }\
         table Unit { guard: Guard; hp: i32; }\
         impl Unit = { when Clone { let clone(this): Unit; } }",
        "impl Guard = { when Clone { let clone(this) { return Guard { id: this.id + 100; }; } } }\
         impl Unit = { when Clone { let clone(this) { return Unit { guard: this.guard.clone(); hp: this.hp * 2; }; } } }\
         let main(): i32 {\
           let mut t: Table<Unit> = Table.new();\
           Table.push(mut t, Unit { guard: Guard { id: 1; }; hp: 5; });\
           Table.push(mut t, Unit { guard: Guard { id: 2; }; hp: 7; });\
           let twin = Table.row(t, 1) |> Row.toOwned();\
           return twin.guard.id * 100 + twin.hp;\
         }",
        "10214",
        &["Guard { id: 102 }", "Guard { id: 2 }", "Guard { id: 1 }"],
    );
}

/// A table whose row type flattens a field has
/// one column per subfield. Rows go in and out whole, subfield columns
/// and elements are places, a row view reads a subfield, `sortBy` and
/// `retain` move the subfield columns, and the table is destroyed in 02
/// §07.04's order (a flattened field's columns at its place, subfields last
/// first).
#[test]
fn accepts_a_table_with_a_flattened_field_natively() {
    logs(
        "type Pair = { g: Guard; k: i32; } \
         table Item { id: i32; @flatten pair: Pair; tail: Guard; }",
        "let main(): i32 { \
             let mut t: Table<Item> = Table.new(); \
             for (let mut n = 1; n < 5; n = n + 1) { \
                 Table.push(mut t, Item { id: n; pair: Pair { g: Guard { id: 10 + n; }; k: 5 - n; }; tail: Guard { id: 20 + n; }; }); \
             } \
             t.pair.k[1] = 9; \
             t.pair[2].k = t.pair[2].k + 30; \
             let r = Table.row(t, 0); \
             let read = r.pair.k + t.pair[1].k * 10 + t.pair.g[3].id * 100; \
             Table.sortBy(mut t, (row: Row<Item>) => { return row.pair.k; }); \
             Table.retain(mut t, (row: Row<Item>) => { return row.id != 4; }); \
             let out = Table.remove(mut t, 0); \
             let mut ids = 0; \
             for (let row in t) { ids = ids * 10 + row.id + row.pair.g.id - 10; } \
             return read * 1000 + ids * 10 + out.pair.k; \
         }",
        "1494464",
        &[
            "Guard { id: 24 }",
            "Guard { id: 14 }",
            "Guard { id: 21 }",
            "Guard { id: 11 }",
            "Guard { id: 23 }",
            "Guard { id: 22 }",
            "Guard { id: 13 }",
            "Guard { id: 12 }",
        ],
    );
}

/// A whole flattened element is read by
/// gathering its subfields and written by scattering them, through the
/// table and through row views, and a table of it is shown as the
/// interpreter shows it.
#[test]
fn accepts_whole_flattened_elements_read_and_written_natively() {
    returns_project(
        "@align(16) type Pair = { a: i32; b: i32; } impl Pair = { when Copy; } \
         table Span { @flatten ends: Pair; weight: i64; }",
        "let main(): (i64, Table<Span>) { \
             let mut s: Table<Span> = Table.new(); \
             Table.push(mut s, Span { ends: Pair { a: 1; b: 2; }; weight: 3; }); \
             Table.push(mut s, Span { ends: Pair { a: 4; b: 5; }; weight: 6; }); \
             s.ends.b[0] = 6; \
             s.ends[0] = Pair { a: s.ends[0].b; b: 7; }; \
             let view = Table.rowMut(mut s, 1); \
             view.ends = Pair { a: view.ends.b * 10; b: view.ends.a; }; \
             let whole = Table.row(s, 1).ends; \
             let mut total: i64 = 0; \
             for (let row in s) { let e = row.ends; total = total * 100 + i64.from(e.a + e.b) + row.weight; } \
             return (total * 1000 + i64.from(whole.a * 10 + whole.b), s); \
         }",
        "(1660504, Table [Span { ends: Pair { a: 6, b: 7 }, weight: 3 }, Span { ends: Pair { a: 50, b: 4 }, weight: 6 }])",
    );
}

/// A field of a row view that a
/// call returns, read without naming the view.
#[test]
fn accepts_a_field_of_a_returned_row_view_natively() {
    returns_project(
        POINTS,
        "let main(): i64 {\
           let mut t: Table<Point> = Table.new();\
           for (let mut k: i32 = 0; k < 5; k = k + 1) {\
             Table.push(mut t, Point { x: k; big: 100 + i64.from(k); tag: 7; });\
           }\
           return Table.row(t, 3).big * 10 + i64.from(Table.row(t, 1).x);\
         }",
        "1031",
    );
}

// A table of a union keeps one sub-table per variant (02 §07.01): natively
// as interpreted, under a budget that runs out at the third sub-table,
// at each level and with each pass alone.
#[test]
fn accepts_a_table_of_a_union_natively() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/tables/valid/union-table-run");
    let project = TempProject::with_files(
        "native",
        &std::fs::read_to_string(root.join("types/main.srd")).unwrap(),
        &std::fs::read_to_string(root.join("src/main.sr")).unwrap(),
    );
    if let Some((did, destroyed)) = compare_within(&project, Some(2)) {
        assert_eq!(did, Did::Returned("135132".to_owned()), "{did:?}");
        assert_eq!(destroyed.len(), 3, "{destroyed:?}");
        super::try_operator::each_pass_alone(&project, Some(2));
    }
}

// Pushes by variant, a sub-table's columns, rows and removal, a flattened
// variant field, and `len` over every sub-table.
#[test]
fn accepts_sub_tables_of_a_union_natively() {
    returns_project(
        "type Vec2 = { x: i32; y: i32; }\
         type schema Square = { side: i32; }\
         table Shape | Circle { @flatten centre: Vec2; radius: i32; } | Square | Dot;",
        "let main(): i32 {\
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
           Table.clear(mut shapes);\
           return sum * 100 + i32.fromLossy(n) * 10 + i32.fromLossy(dots) + i32.fromLossy(Table.len(shapes)) * 1000000 + removedRadius(move removed);\
         }\
         let removedRadius(move s: Shape): i32 { return match (s) { Circle c => { c.radius * 100000 } Square q => { 0 } Dot => { 0 } }; }",
        "1500642",
    );
}

// Sub-tables are destroyed last declared first, each column by column
// (02 §07.04).
#[test]
fn accepts_sub_tables_of_a_union_destroyed_in_order_natively() {
    logs(
        "table Held | First { a: Guard; b: Guard; } | Second { c: Guard; }",
        "let main(): i32 {\
           let mut t: Table<Held> = Table.new();\
           Table.push(mut t, Held.First { a: Guard { id: 1; }; b: Guard { id: 2; }; });\
           Table.push(mut t, Held.Second { c: Guard { id: 3; }; });\
           Table.push(mut t, Held.First { b: Guard { id: 5; }; a: Guard { id: 4; }; });\
           Table.push(mut t, Held.Second { c: Guard { id: 6; }; });\
           return 0; }",
        "0",
        &[
            "Guard { id: 6 }",
            "Guard { id: 3 }",
            "Guard { id: 5 }",
            "Guard { id: 2 }",
            "Guard { id: 4 }",
            "Guard { id: 1 }",
        ],
    );
}

// A sorted table's operations, searches and key comparisons give the
// interpreter's results natively (02 §07.02.06).
#[test]
fn accepts_sorted_table_fixtures_natively() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/conformance/sorted-tables/valid");
    for (fixture, value) in [
        (
            "add-and-search",
            "\"2: 7 1 2 3 9; 0..4 2..3 5..5; 22.0; 16.0 0.0\"",
        ),
        ("equal-keys-and-removal", "\"2 4 5 1 3 | 2 | 4 5 1 | 2..3\""),
        ("handles-follow-their-rows", "\"0 68 67 65 3 0 5\""),
        ("union-key-and-try-forms", "\"0 3 4 2 1 2..3\""),
    ] {
        let dir = root.join(fixture);
        let schema = std::fs::read_to_string(dir.join("types/main.srd")).unwrap();
        let source = std::fs::read_to_string(dir.join("src/main.sr")).unwrap();
        returns_project(&schema, &source, value);
    }
}

/// The tests that sweep every fixture, sample or case, on the parallel
/// runner: `scripts/quick.sh` skips them with `--skip sweep::`.
mod sweep {
    use super::*;

    /// Each table fixture with a pinned run gives its pin natively, under
    /// its budget: the handle bookkeeping is the prelude's (04 §11.02.18).
    #[test]
    fn accepts_each_table_run_fixture_natively() {
        if !clang_available() {
            eprintln!("skipping native runs: clang is not on PATH");
            return;
        }
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/conformance");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
                .unwrap();
        let fixtures: Vec<&serde_json::Value> = manifest["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|fixture| {
                fixture["run"].is_object()
                    && ["tables", "sorted-tables", "ffi-tables"]
                        .contains(&fixture["concern"].as_str().unwrap_or_default())
            })
            .collect();
        assert!(
            fixtures.len() >= 13,
            "the table run fixtures: {}",
            fixtures.len()
        );
        crate::test_support::for_each_fixture(
            &fixtures,
            |fixture| fixture["id"].as_str().unwrap_or("?").to_owned(),
            |fixture| {
                let run = &fixture["run"];
                let pinned = match (run["returns"].as_str(), run["aborts"].as_str()) {
                    (Some(value), _) => Did::Returned(value.to_owned()),
                    (None, Some(report)) => Did::Aborted(report.to_owned()),
                    (None, None) => panic!("{}: a run pin without its end", fixture["id"]),
                };
                let budget = run["budget"].as_u64().map(|budget| budget as usize);
                let dir = root.join(
                    fixture["source"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("tests/fixtures/conformance/")
                        .trim_end_matches("/src/main.sr"),
                );
                let project = TempProject::new("native-tables");
                for file in ["src/main.sr", "types/main.srd"] {
                    if let Ok(text) = std::fs::read_to_string(dir.join(file)) {
                        project.write(file, &text);
                    }
                }
                let (did, _) = compare_within(&project, budget).expect("clang is here");
                assert_eq!(did, pinned, "{}", fixture["id"]);
            },
        );
    }
}
