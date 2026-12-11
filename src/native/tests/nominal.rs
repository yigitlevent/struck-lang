use super::*;

const LENGTHS: &str = "type Length = nominal f32;\
     type Area = nominal f32;\
     type Route = nominal Vec<Length>;\
     type Stack<T> = nominal Vec<T>;\
     impl Length = { when Mul { type Output = Area; } when Show; }";

// A nominal value is its base's bytes, with its own impls (01 §05.07).
#[test]
fn accepts_nominal_types_natively() {
    prints_project(
        LENGTHS,
        "impl Length = {\
           when Mul { let mul(this, other) { return Area.from(f32.from(this) * f32.from(other)); } }\
           when Show { let show(this, out) { f32.from(this).show(mut out); String.push(mut out, \" m\"); } }\
         }\
         let total(a: Length, b: Length): Length { return Length.from(f32.from(a) + f32.from(b)); }\
         let depth<T>(s: Stack<T>): usize { return Vec.view(s) |> len; }\
         let extended(move route: Route, move leg: Length): Route {\
           let mut legs = Vec.from(route);\
           Vec.push(mut legs, leg);\
           return Route.from(legs);\
         }\
         let main() {\
           let side = Length.from(2.0);\
           let t = total(side, side);\
           let area = t * t;\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1);\
           Vec.push(mut v, 2);\
           let s = Stack.from(v);\
           let route = extended(extended(Route.from(Vec.new()), side), t);\
           let legs = Vec.view(route);\
           let raw = f32.from(area);\
           let deep = depth(s);\
           let count = Vec.len(legs);\
           let same = side == t;\
           let less = side < t;\
           let line = \"{t} {raw} {deep} {count} {same} {less}\";\
           print(line);\
         }",
        &["4.0 m 16.0 2 2 false true"],
    );
}

/// A nominal type crosses `extern "C"` as its base (04 §12.05): C sees a
/// `float` where Struck wrote `Length`.
#[test]
fn accepts_a_nominal_type_across_the_c_bridge() {
    let project = TempProject::with_files(
        "native",
        "type Length = nominal f32;",
        "extern \"C\" {
            @effects() import let cScale(x: Length, by: f32): Length;
            export let twice(n: Length): Length;
            @effects() import let cDrive(): i32;
        }
        let twice(n: Length): Length {
            return Length.from(f32.from(n) * 2.0);
        }
        let main(): i32 {
            let mut total: i32 = 0;
            unsafe {
                let scaled = cScale(Length.from(1.5), 4.0);
                total = i32.fromLossy(f32.from(scaled)) + cDrive();
            }
            return total;
        }",
    );
    let dir = project.path().to_owned();
    let ran = linked(&project, move |_| {
        let file = dir.join("lengths.c");
        std::fs::write(
            &file,
            "#include <stdint.h>\n\
             float twice(float n);\n\
             float cScale(float x, float by) { return x * by; }\n\
             int32_t cDrive(void) { return (int32_t)(twice(2.5f) * 100.0f); }\n",
        )
        .unwrap();
        Link {
            files: vec![file],
            libraries: Vec::new(),
        }
    });
    if let Some(ran) = ran {
        // 1.5 * 4 from C, then 2.5 * 2 * 100 from Struck called by C.
        let values = ran.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(values, ["506", "506"], "{values:?}");
    }
}
