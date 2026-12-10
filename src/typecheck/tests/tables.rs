use super::*;

// Tables (02 §07.01, §07.02).
const TABLE_TYPES: &str = "type Vec2 = { x: f32; y: f32; }\
     impl Copy for Vec2 = {}\
     impl Vec2 = { let size(this): f32; }\
     impl AddAssign for Vec2 = { let addAssign(mut this, other: Self): unit; }\
     type Pair = { a: Vec<i32>; b: i32; }\
     @handles table Player { id: u32; position: Vec2; velocity: Vec2; health: f32; }\
     table Particle { @flatten position: Vec2; mass: f32; }\
     table Bag { @flatten pair: Pair; }";

const TABLE_CODE: &str = "impl Vec2 = { let size(this) { return this.x; } }\
     impl AddAssign for Vec2 = { let addAssign(this, other) { this.x += other.x; } }";

fn check_table(code: &str) -> Vec<Diagnostic> {
    check_source(TABLE_TYPES, &format!("{TABLE_CODE} {code}"))
}

#[test]
fn accepts_table_columns_rows_and_handles() {
    let diagnostics = check_table(
        "@effects(alloc) let main(): f32 {\
           let mut t: Table<Player> = Table.new();\
           let v = Vec2 { x: 1.0; y: 2.0; };\
           Table.push(mut t, Player { id: 1; position: v; velocity: v; health: 10.0; });\
           let h = Table.pushHandle(mut t, Player { id: 2; position: v; velocity: v; health: 5.0; });\
           let n: usize = Table.len(t);\
           let first: f32 = t.health[0];\
           t.health[0] = first + 1.0;\
           t.position[0] = t.velocity[1];\
           let ps: ViewMut<Slice<Vec2>> = t.position;\
           ps[0] = v;\
           let k: usize = Slice.len(t.velocity);\
           let r: Row<Player> = Table.row(t, 0);\
           let again = r;\
           let read: f32 = again.health + r.position.x;\
           let m: RowMut<Player> = Table.rowMut(mut t, 1);\
           m.health = 3.0;\
           m.position.x = 2.0;\
           let found: Option<Row<Player>> = Table.get(t, h);\
           let same: bool = h == h;\
           let gone: Option<Player> = Table.removeHandle(mut t, h);\
           for (let row in t) { let x: f32 = row.health; }\
           for (let mut row in t) { row.health = 0.0; }\
           return read;\
         }\
         @effects(alloc) let flat(): f32 {\
           let mut t: Table<Particle> = Table.new();\
           Table.push(mut t, Particle { position: Vec2 { x: 1.0; y: 2.0; }; mass: 1.0; });\
           let p: Vec2 = t.position[0];\
           t.position[0] = p;\
           t.position.x[0] = 3.0;\
           t.position[0].y = 4.0;\
           let xs: ViewMut<Slice<f32>> = t.position.x;\
           xs[0] = 1.0;\
           let r = Table.rowMut(mut t, 0);\
           r.position = p;\
           r.position.x = 5.0;\
           let whole: Vec2 = r.position;\
           return whole.y + t.mass[0];\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_table_row_that_is_not_a_record() {
    for (types, code) in [
        ("type W = { t: Table<i32>; }", ""),
        ("", "let f(t: Table<Option<i32>>) { }"),
        ("", "let f<T>(t: Table<T>): unit { }"),
        ("", "let f(r: Row<bool>) { }"),
        (
            "",
            "@effects(alloc) let main() { let mut t = Table.new(); Table.push(mut t, 5); }",
        ),
    ] {
        let diagnostics = check_source(types, code);
        assert_eq!(
            codes(&diagnostics),
            ["T0063"],
            "{types}{code}: {diagnostics:?}"
        );
    }
}

#[test]
fn rejects_a_table_row_with_a_destructor() {
    let guard = "type G = { a: i32; } impl G = { let drop(mut this): unit; }";
    let body = "impl G = { let drop(this) { } }";
    let diagnostics = check_source(guard, &format!("{body} let f(t: Table<G>) {{ }}"));
    assert_eq!(codes(&diagnostics), ["T0064"], "{diagnostics:?}");
    let diagnostics = check_source(
        "table P { a: i32; } impl P = { let drop(mut this): unit; }",
        "impl P = { let drop(this) { } }",
    );
    assert_eq!(codes(&diagnostics), ["T0064"], "{diagnostics:?}");
    // A flattened field is split into columns too: no whole `G` is stored
    // for its `drop` to borrow.
    let diagnostics = check_source(&format!("{guard} table P {{ @flatten g: G; }}"), body);
    assert_eq!(codes(&diagnostics), ["T0064"], "{diagnostics:?}");
}

#[test]
fn rejects_flattening_a_field_that_is_not_a_record() {
    for types in [
        "table P { @flatten a: i32; }",
        "table P { @flatten a: Option<i32>; }",
    ] {
        let diagnostics = check_source(types, "");
        assert_eq!(codes(&diagnostics), ["T0065"], "{types}: {diagnostics:?}");
    }
}

#[test]
fn rejects_a_reference_to_a_whole_flattened_element() {
    for (code, expected) in [
        ("let a: View<Vec2> = t.position[0];", "T0066"),
        ("let a: ViewMut<Vec2> = t.position[0];", "T0066"),
        ("let a = t.position[0].size();", "T0066"),
        ("t.position[0] += Vec2 { x: 1.0; y: 1.0; };", "T0066"),
        ("let a = t.position;", "T0066"),
        ("let a = b.pair[0];", "T0066"),
        ("let r = Table.row(b, 0); let a = r.pair;", "T0066"),
        ("let a = t.mass;", "T0061"),
        ("let a = t[0];", "T0067"),
        ("let a = Table.pushHandle(mut t, Particle { position: Vec2 { x: 1.0; y: 1.0; }; mass: 1.0; });", "T0068"),
    ] {
        let diagnostics = check_table(&format!(
            "@effects(alloc) let main() {{ let mut t: Table<Particle> = Table.new(); \
             let mut b: Table<Bag> = Table.new(); {code} }}"
        ));
        assert_eq!(codes(&diagnostics), [expected], "{code}: {diagnostics:?}");
    }
}

#[test]
fn rejects_handle_operations_on_a_table_without_handles() {
    for call in [
        "Table.get(t, h)",
        "Table.getMut(t, h)",
        "Table.removeHandle(t, h)",
        // The `try` form, and an operation named as a
        // function value gets the checks a direct call gets.
        "Table.tryPushHandle(t, move p)",
    ] {
        let diagnostics = check_table(&format!(
            "@effects(alloc) let f(mut t: Table<Particle>, h: Handle<Particle>, move p: Particle) {{ let a = {call}; }}"
        ));
        assert_eq!(codes(&diagnostics), ["T0068"], "{call}: {diagnostics:?}");
    }
}

// A table operation named as a value gets the checks a direct call
// gets (03 §09.01, 02 §07.04).
#[test]
fn rejects_a_handle_operation_value_on_a_table_without_handles() {
    let diagnostics = check_table(
        "let apply<F: Fn(mut Table<Particle>, Handle<Particle>) -> Option<Particle>>(move op: F, mut t: Table<Particle>, h: Handle<Particle>): Option<Particle> { return op(t, h); }\
         let f(mut t: Table<Particle>, h: Handle<Particle>) { let a = apply(Table.removeHandle, t, h); }",
    );
    assert_eq!(codes(&diagnostics), ["T0068"], "{diagnostics:?}");
}

#[test]
fn accepts_a_handle_operation_value_on_a_table_with_handles() {
    let diagnostics = check_table(
        "let apply<F: Fn(mut Table<Player>, Handle<Player>) -> Option<Player>>(move op: F, mut t: Table<Player>, h: Handle<Player>): Option<Player> { return op(t, h); }\
         let f(mut t: Table<Player>, h: Handle<Player>) { let a = apply(Table.removeHandle, t, h); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_table_operation_value_with_a_non_record_row() {
    let diagnostics = check_table(
        "let apply<F: Fn(Table<i32>) -> usize>(move op: F, t: Table<i32>): usize { return op(t); }\
         let f(t: Table<i32>): usize { return apply(Table.len, t); }",
    );
    assert!(codes(&diagnostics).contains(&"T0063"), "{diagnostics:?}");
}

// Every operation of 02 §07.06 on every column together,
// and the `try` forms, which give the row back.
#[test]
fn accepts_table_mutation_operations() {
    let diagnostics = check_table(
        "@effects(alloc) let f(mut t: Table<Player>, move other: Table<Player>, move rows: Vec<Player>, move p: Player, move q: Player, move r: Player, move s: Player): unit {\
           Table.insert(t, 0, move p);\
           Table.reserve(t, 4);\
           let a: Player = Table.remove(t, 0);\
           let b: Player = Table.swapRemove(t, 0);\
           Table.sortBy(t, (row: Row<Player>) => { return row.id; });\
           Table.retain(t, (row: Row<Player>) => { return row.health > 0.0; });\
           Table.extend(t, move other);\
           Table.extendRows(t, move rows);\
           let pushed: Result<unit, AllocError<Player>> = Table.tryPush(t, move q);\
           let inserted: Result<unit, AllocError<Player>> = Table.tryInsert(t, 0, move r);\
           let handle: Result<Handle<Player>, AllocError<Player>> = Table.tryPushHandle(t, move s);\
           let reserved: Result<unit, AllocError<unit>> = Table.tryReserve(t, 1);\
           let more: Table<Player> = Table.new();\
           let extended: Result<unit, AllocError<Table<Player>>> = Table.tryExtend(t, move more);\
           let list: Vec<Player> = Vec.new();\
           let listed: Result<unit, AllocError<Vec<Player>>> = Table.tryExtendRows(t, move list);\
           Table.clear(t);\
           return;\
         }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_writing_through_a_shared_row_view() {
    let diagnostics =
        check_table("let f(t: Table<Player>) { let r = Table.row(t, 0); r.health = 1.0; }");
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
    let diagnostics = check_table("let f(t: Table<Player>) { t.health[0] = 1.0; }");
    assert_eq!(codes(&diagnostics), ["T0013"], "{diagnostics:?}");
}

// A table of a union: one sub-table per variant (02 §07.01).
const SHAPE_TABLE: &str = "type schema Square = { side: f32; }\
     table Shape | Circle { radius: f32; } | Rect { width: f32; height: f32; } | Square | Dot;";

#[test]
fn accepts_a_table_declaration_of_a_union() {
    let diagnostics = check_source(
        SHAPE_TABLE,
        "@effects(alloc) let f(): Table<Shape> { return Table.new(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn accepts_a_union_type_as_a_row_type() {
    let diagnostics = check_source(
        "type Shape = | Circle { radius: f32; } | Dot;",
        "@effects(alloc) let f(): Table<Shape> { return Table.new(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn rejects_a_table_of_a_union_with_handles() {
    let diagnostics = check_source("@handles table Shape | Circle { radius: f32; } | Dot;", "");
    assert_eq!(codes(&diagnostics), ["T0077"], "{diagnostics:?}");
}

#[test]
fn rejects_a_table_of_a_union_whose_variant_has_a_destructor() {
    let diagnostics = check_source(
        "table Shape | Circle { radius: f32; } | Dot; impl Shape = { let drop(mut this): unit; }",
        "impl Shape = { let drop(this) {} }",
    );
    assert_eq!(codes(&diagnostics), ["T0064"], "{diagnostics:?}");
}

#[test]
fn rejects_a_table_of_a_union_with_an_anonymous_variant() {
    for union in [
        "| Circle { radius: f32; } | { side: f32; }",
        "| Circle { radius: f32; } | 42;",
    ] {
        let diagnostics = check_source(&format!("table Shape {union}"), "");
        assert_eq!(codes(&diagnostics), ["T0063"], "{union}: {diagnostics:?}");
        let diagnostics = check_source(
            &format!("type Shape = {union}"),
            "@effects(alloc) let f(): Table<Shape> { return Table.new(); }",
        );
        assert_eq!(codes(&diagnostics), ["T0063"], "{union}: {diagnostics:?}");
    }
}

#[test]
fn rejects_a_flattened_variant_field_that_is_not_a_record() {
    let diagnostics = check_source(
        "type Vec2 = { x: f32; y: f32; } table Shape | Circle { @flatten centre: Vec2; radius: f32; } | Dot { @flatten at: f32; }",
        "",
    );
    assert_eq!(codes(&diagnostics), ["T0065"], "{diagnostics:?}");
}

#[test]
fn accepts_a_table_of_a_union_of_unit_variants_with_codes() {
    let diagnostics = check_source(
        "table Status | Ready = 1 | Busy = 4;",
        "@effects(alloc) let f(): Table<Status> { return Table.new(); }",
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

// A schema's field types are resolved, so a variant that adopts the schema
// has a laid-out payload (01 §05.03).
#[test]
fn accepts_a_schema_whose_fields_have_their_declared_types() {
    let project = TempProject::with_files(
        "schema-field-types",
        "type schema Square = { side: f64; } type Shape = | Square | Dot;",
        "let x: i32 = 0;",
    );
    let out = project.check();
    let square = out
        .declared_shapes
        .iter()
        .find(|(key, _)| key.name == "Square")
        .map(|(_, shape)| format!("{:?}", shape.body));
    assert!(
        square
            .as_deref()
            .is_some_and(|body| body.contains("Float { bits: 64 }")),
        "schema field type {square:?}"
    );
}

// A sub-table of a table of a union, named by its variant (02 §07.01).
const SHAPES: &str =
    "table Shape | Circle { radius: i32; } | Rect { width: i32; height: i32; } | Dot;";

#[test]
fn accepts_a_sub_table_named_by_its_variant() {
    let found = check_codes(
        SHAPES,
        "@effects(alloc) let main(): i32 {
             let mut shapes: Table<Shape> = Table.new();
             Table.push(mut shapes, Shape.Circle { radius: 2 });
             let circles: View<Table<Shape.Circle>> = shapes.Circle;
             let n: usize = Table.len(circles);
             return shapes.Circle.radius[0] + i32.fromLossy(n);
         }",
    );
    assert!(found.is_empty(), "sub-table access {found:?}");
}

#[test]
fn accepts_mutable_borrows_of_two_sub_tables_at_once() {
    let found = check_codes(
        SHAPES,
        "@effects(alloc) let main(): i32 {
             let mut shapes: Table<Shape> = Table.new();
             let circles: ViewMut<Table<Shape.Circle, Global>> = shapes.Circle;
             let rects: ViewMut<Table<Shape.Rect, Global>> = shapes.Rect;
             Table.push(circles, Shape.Circle { radius: 2 });
             Table.push(rects, Shape.Rect { width: 1; height: 3 });
             return 0;
         }",
    );
    assert!(found.is_empty(), "two sub-tables are disjoint {found:?}");
}

#[test]
fn rejects_two_mutable_borrows_of_one_sub_table() {
    let found = check_codes(
        SHAPES,
        "@effects(alloc) let main(): i32 {
             let mut shapes: Table<Shape> = Table.new();
             let a: ViewMut<Table<Shape.Circle>> = shapes.Circle;
             let b: ViewMut<Table<Shape.Circle>> = shapes.Circle;
             Table.push(a, Shape.Circle { radius: 2 });
             Table.push(b, Shape.Circle { radius: 3 });
             return 0;
         }",
    );
    assert!(
        found.contains(&"O0004".to_string()),
        "one sub-table twice {found:?}"
    );
}

#[test]
fn rejects_rows_of_a_whole_union_table() {
    let diagnostics = check_source(
        SHAPES,
        "@effects(alloc) let main(): i32 {
             let mut shapes: Table<Shape> = Table.new();
             Table.push(mut shapes, Shape.Dot);
             let r = Table.row(shapes, 0);
             return 0;
         }",
    );
    let found = diagnostics.iter().find(|d| d.code == "T0078");
    assert!(
        found.is_some_and(|d| d.message.contains("shapes.Circle")),
        "whole-table row {diagnostics:?}"
    );
}

#[test]
fn accepts_a_push_of_any_variant() {
    let found = check_codes(
        SHAPES,
        "@effects(alloc) let main(): usize {
             let mut shapes: Table<Shape> = Table.new();
             Table.push(mut shapes, Shape.Circle { radius: 2 });
             Table.push(mut shapes, Shape.Rect { width: 1; height: 3 });
             Table.push(mut shapes, Shape.Dot);
             let pushed = Table.tryPush(mut shapes, Shape.Dot);
             Table.clear(mut shapes);
             return Table.len(shapes);
         }",
    );
    assert!(found.is_empty(), "push of any variant {found:?}");
}

#[test]
fn rejects_a_loop_over_a_whole_union_table() {
    let diagnostics = check_source(
        SHAPES,
        "let count(shapes: Table<Shape>): i32 {
             let mut n = 0;
             for (let row in shapes) { n = n + 1; }
             return n;
         }",
    );
    assert_eq!(codes(&diagnostics), ["T0078"], "{diagnostics:?}");
}

#[test]
fn rejects_an_operation_value_on_a_whole_union_table() {
    let diagnostics = check_source(
        SHAPES,
        "let apply<F: Fn(Table<Shape>) -> usize>(move op: F, t: Table<Shape>): usize { return op(t); }\
         let f(t: Table<Shape>): usize { return apply(Table.len, t); }",
    );
    assert_eq!(codes(&diagnostics), ["T0078"], "len value {diagnostics:?}");
}
