//! Tables, row views and handles across the C bridge (04 §12.06).

use super::*;

/// C sums two columns, writes one through a `mut` table, resolves a live
/// and a stale handle, echoes an optional handle, reads and writes one row
/// through a row view, and walks a table of a union.
#[test]
fn accepts_c_code_that_reads_and_writes_a_tables_columns() {
    let project = TempProject::with_files(
        "native",
        "@repr(u8) type Kind = | Star = 1 | Planet;\n\
         type Vec2 = { x: f64; y: f64; }\n\
         @handles table Body { name: String; @flatten position: Vec2; mass: f64; kind: Kind; }\n\
         table Shape | Circle { radius: f64 } | Dot;",
        "extern \"C\" {
            @effects() import let cMass(bodies: Table<Body>): f64;
            @effects() import let cDamp(mut bodies: Table<Body>, factor: f64): unit;
            @effects() import let cRow(bodies: Table<Body>, body: Handle<Body>): u64;
            @effects() import let cEcho(body: Option<Handle<Body>>): Option<Handle<Body>>;
            @effects() import let cKind(body: Row<Body>): u8;
            @effects() import let cStop(body: RowMut<Body>): unit;
            @effects() import let cShapes(shapes: Table<Shape>): f64;
        }
        let body(move name: String, x: f64, mass: f64, move kind: Kind): Body {
            return Body { name: name; position: Vec2 { x: x; y: 0.0; }; mass: mass; kind: kind; };
        }
        let main(): i32 {
            let mut bodies: Table<Body> = Table.new();
            let a = Table.pushHandle(mut bodies, body(String.from(\"a\"), 1.0, 10.0, Kind.Star));
            let b = Table.pushHandle(mut bodies, body(String.from(\"b\"), 3.0, 20.0, Kind.Planet));
            let c = Table.pushHandle(mut bodies, body(String.from(\"c\"), 5.0, 30.0, Kind.Planet));
            let _ = Table.removeHandle(mut bodies, b);
            let mut shapes: Table<Shape> = Table.new();
            Table.push(mut shapes, Shape.Circle { radius: 2.0; });
            Table.push(mut shapes, Shape.Dot);
            Table.push(mut shapes, Shape.Circle { radius: 3.0; });
            Table.push(mut shapes, Shape.Dot);
            let mut total = 0;
            unsafe {
                if (cMass(bodies) == 46.0) { total = total + 1; }
                cDamp(mut bodies, 0.5);
                if (cMass(bodies) == 26.0) { total = total + 2; }
                if (cRow(bodies, a) == 0 && cRow(bodies, c) == 1) { total = total + 4; }
                if (cRow(bodies, b) == 18446744073709551615) { total = total + 8; }
                if (cEcho(.Some(c)) is .Some(h)) { if (h == c && cEcho(.None) is .None) { total = total + 16; } }
                if (cKind(Table.row(bodies, 1)) == 112) { total = total + 32; }
                cStop(Table.rowMut(mut bodies, 0));
                if (Table.row(bodies, 0).position.x == 0.0) { total = total + 64; }
                if (cShapes(shapes) == 205.0) { total = total + 128; }
            }
            return total;
        }",
    );
    let dir = project.path().to_owned();
    let ran = linked(&project, move |_| {
        let file = dir.join("tables.c");
        std::fs::write(
            &file,
            "#include <stdbool.h>\n#include <stddef.h>\n#include <stdint.h>\n\
             typedef struct struck_handles struck_handles;\n\
             uint64_t struck_handle_row(const struck_handles *handles, uint64_t handle);\n\
             typedef struct { const double *position_x, *position_y, *mass; const uint8_t *kind; size_t count; const struck_handles *handles; } BodyColumns;\n\
             typedef struct { double *position_x, *position_y, *mass; uint8_t *kind; size_t count; const struck_handles *handles; } BodyColumnsMut;\n\
             typedef struct { const double *radius; size_t count; } ShapeCircleColumns;\n\
             typedef struct { size_t count; } ShapeDotColumns;\n\
             typedef struct { ShapeCircleColumns Circle; ShapeDotColumns Dot; } ShapeColumns;\n\
             double cMass(const BodyColumns *b) {\n\
               double total = 0;\n\
               for (size_t i = 0; i < b->count; i++) total += b->mass[i] + b->position_x[i];\n\
               return total;\n\
             }\n\
             void cDamp(BodyColumnsMut *b, double factor) {\n\
               for (size_t i = 0; i < b->count; i++) b->mass[i] *= factor;\n\
             }\n\
             uint64_t cRow(const BodyColumns *b, uint64_t body) { return struck_handle_row(b->handles, body); }\n\
             uint64_t cEcho(uint64_t body) { return body; }\n\
             uint8_t cKind(const BodyColumns *b) {\n\
               return (uint8_t)(*b->kind + b->count * 10 + (b->handles == NULL && struck_handle_row(b->handles, 1) == UINT64_MAX ? 100 : 0));\n\
             }\n\
             void cStop(BodyColumnsMut *b) { *b->position_x = 0; }\n\
             double cShapes(const ShapeColumns *s) {\n\
               double total = 0;\n\
               for (size_t i = 0; i < s->Circle.count; i++) total += s->Circle.radius[i];\n\
               return total + s->Dot.count * 100;\n\
             }\n",
        )
        .unwrap();
        Link {
            files: vec![file],
            libraries: Vec::new(),
        }
    });
    if let Some(ran) = ran {
        let values = ran.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(values, ["255", "255"], "every check passes {values:?}");
    }
}
