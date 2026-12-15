use super::*;

#[test]
fn accepts_pipelines_natively() {
    logs(
        "",
        "let add(a: i32, b: i32): i32 { return a * 10 + b; }
        let inc(n: i32): i32 { return n + 1; }
        let keep(move g: Guard, n: i32): i32 { return g.id + n; }
        let main(): i32 {
            let a = 2 |> inc;
            let b = 3 |> add(4);
            let c = 3 |> add(4, $);
            let d = Guard { id: 5; } |> keep(1);
            let e = Option.Some { value: 6i32; } |> Option.unwrapOr($, 0);
            return a * 10000 + b * 100 + c + d * 1000 + e;
        }",
        "39449",
        &["Guard { id: 5 }"],
    );
}

// `String.fromUtf8` keeps the buffer or gives it back;
// `fromUtf8Lossy` replaces each invalid sequence; pipelines go into calls
// the compiler lowers itself.
#[test]
fn accepts_utf8_conversions_and_pipelines_into_at_call_operations_natively() {
    returns(
        "let main(): usize {\
           let mut b: Vec<u8> = Vec.new();\
           Vec.push(mut b, 104u8); Vec.push(mut b, 195u8); Vec.push(mut b, 169u8);\
           let good = match (String.fromUtf8(move b)) { Ok { value: s } => { String.len(s) } Err { error: e } => { 99usize } };\
           let mut c: Vec<u8> = Vec.new();\
           Vec.push(mut c, 104u8); Vec.push(mut c, 237u8); Vec.push(mut c, 160u8); Vec.push(mut c, 128u8); Vec.push(mut c, 240u8); Vec.push(mut c, 159u8);\
           let lossy = String.fromUtf8Lossy(c);\
           let bad = match (String.fromUtf8(move c)) { Ok { value: s } => { 99usize } Err { error: e } => { Vec.len(e) } };\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 1); Vec.push(mut v, 2); Vec.push(mut v, 3);\
           let p: ViewMut<Vec<i32>> = v;\
           let x = p |> Vec.remove(0);\
           let n = v |> Slice.len();\
           let (lo, hi) = v |> Slice.splitAt(1);\
           return good * 10000 + String.len(lossy) * 100 + bad * 10 + n + Slice.len(lo) * 1000 + Slice.len(hi) + usize.fromLossy(x);\
         }",
        "32364",
    );
}

#[test]
fn accepts_a_partial_application_holding_an_owned_value_natively() {
    logs(
        "",
        "let keep(move g: Guard, n: i32): i32 { return g.id * 10 + n; } \
         let main(): i32 { \
             let k = keep(Guard { id: 3; }, $); \
             let unused = keep(Guard { id: 9; }, $); \
             let r = k(4); \
             return r; \
         }",
        "34",
        &["Guard { id: 3 }", "Guard { id: 9 }"],
    );
}

#[test]
fn accepts_pipelines_into_closures_and_partial_methods_natively() {
    returns_project(
        "type Square = { side: i64; } \
         impl Square = { let make(side: i64): Square; let area(this): i64; let scaled(this, by: i64): i64; }",
        "impl Square = { \
             let make(side) { return Square { side: side; }; } \
             let area(this) { return this.side * this.side; } \
             let scaled(this, by) { return this.side * by; } \
         } \
         let main(): i64 { \
             let base: i64 = 7; \
             let add = (x: i64) => { return x + base; }; \
             let five: i64 = 5; \
             let piped = five |> add; \
             let s = Square.make(3); \
             let scale = s.scaled($); \
             return piped * 10000 + s.area() * 100 + (2 |> Square.make($)).area() + scale(2) * 1000000; \
         }",
        "6120904",
    );
}

// A number conversion is a call stage like any other (06 §15.09).
#[test]
fn accepts_a_number_conversion_as_a_pipeline_stage_natively() {
    returns(
        "let main(): i64 {
           let mut v: Vec<i64> = Vec.new();
           Vec.push(mut v, 4);
           let n = Vec.len(v) |> i64.fromLossy();
           let m = 300i32 |> u8.fromLossy();
           return n * 1000 + i64.from(m);
         }",
        "1044",
    );
}
