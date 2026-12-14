//! A checked loop's fast copy (04 §11.04) does what the interpreter does:
//! the same result, or the same abort report at the same place.
use super::*;

fn two_vectors(x_length: usize, y_length: usize) -> String {
    format!(
        "let main(): i32 {{\
           let mut x: Vec<i32> = Vec.new();\
           let mut y: Vec<i32> = Vec.new();\
           for (let k in 0..{x_length}) {{ Vec.push(mut x, i32.fromLossy(k)); }}\
           for (let k in 0..{y_length}) {{ Vec.push(mut y, 2); }}\
           for (let i in 0..Vec.len(y)) {{ y[i] = x[i] + y[i]; }}\
           return y[0] + y[Vec.len(y) - 1];\
         }}"
    )
}

fn each_pass(source: &str) {
    super::try_operator::each_pass_alone(&TempProject::with_source("loops", source), None);
}

#[test]
fn accepts_a_loop_copy_returning_what_the_interpreter_does() {
    let source = two_vectors(5, 5);
    returns(&source, "8");
    each_pass(&source);
}

#[test]
fn rejects_a_shorter_second_vector_with_the_same_report() {
    let source = two_vectors(3, 5);
    let Some((did, _)) = compare(&source) else {
        return;
    };
    match &did {
        Did::Aborted(report) => {
            assert!(report.contains("index 3, length 3"), "{report}")
        }
        other => panic!("x[3] is past x's end: {other:?}"),
    }
    each_pass(&source);
}

/// `y[i] = x[i] * 3 + y[i]` over vectors `x` and `y` written out.
/// `y[i] = body` over two `i32` vectors holding `x` and `y`.
fn vectors_loop(x: &[i32], y: &[i32], body: &str) -> String {
    let fill = |name: &str, values: &[i32]| {
        values
            .iter()
            .map(|value| format!("Vec.push(mut {name}, {value});"))
            .collect::<String>()
    };
    format!(
        "let main(): i32 {{\
           let mut x: Vec<i32> = Vec.new();\
           let mut y: Vec<i32> = Vec.new();\
           {}{}\
           for (let i in 0..Vec.len(y)) {{ {} }}\
           return y[0];\
         }}",
        fill("x", x),
        fill("y", y),
        body
    )
}

/// Two overflow checks, in two statements so their reports differ.
fn scaled(x: &[i32], y: &[i32]) -> String {
    vectors_loop(x, y, "let scaled = x[i] * 3; y[i] = scaled + y[i];")
}

fn overflow_report(source: &str) -> Option<String> {
    let (did, _) = compare(source)?;
    each_pass(source);
    match did {
        Did::Aborted(report) => Some(report),
        other => panic!("the loop overflows: {other:?}"),
    }
}

#[test]
fn rejects_an_overflow_in_one_iteration_with_the_report_of_o0() {
    // One overflow check, which the loop's copy delays.
    let max = i32::MAX;
    let source = vectors_loop(&[1, 2, 3, 4, 5], &[0, 0, 0, max, 0], "y[i] = x[i] + y[i];");
    let Some(report) = overflow_report(&source) else {
        return;
    };
    assert!(report.starts_with("overflow"), "{report}");
}

#[test]
fn rejects_two_overflowing_sites_with_the_earlier_iteration() {
    // The add overflows in iteration 1, the multiply in iteration 3.
    let (big, max) = (1_000_000_000, i32::MAX);
    let Some(add_first) = overflow_report(&scaled(&[1, 1, 1, big], &[0, max, 0, 0])) else {
        return;
    };
    // Both in iteration 2: the multiply comes first in the body.
    let Some(same) = overflow_report(&scaled(&[1, 1, big, 1], &[0, 0, max, 0])) else {
        return;
    };
    assert_ne!(add_first, same, "different sites: {add_first} / {same}");
}

const BODIES: &str = "type Vec2 = { x: f32; y: f32; }\n\
     impl Vec2 = { when Copy; }\n\
     table Body { position: Vec2; velocity: Vec2; mass: f32; }\n";

/// A `rowsMut` loop whose body is `body`, over four rows, returning the
/// sum of the positions.
fn rows_loop(body: &str) -> String {
    format!(
        "let main(): i64 {{\
           let mut bodies: Table<Body> = Table.new();\
           for (let k in 0..4) {{\
             let p = Vec2 {{ x: f32.fromLossy(k); y: 0.5; }};\
             let v = Vec2 {{ x: 1.0; y: f32.fromLossy(k) * 2.0; }};\
             Table.push(mut bodies, Body {{ position: p; velocity: v; mass: 1.0; }});\
           }}\
           for (let s in 0..3) {{\
             for (let r in Table.rowsMut(mut bodies)) {{ {body} }}\
           }}\
           let mut total: f64 = 0.0;\
           for (let r in Table.rows(bodies)) {{ total = total + f64.from(r.position.x) + f64.from(r.position.y); }}\
           return i64.fromLossy(total * 10.0);\
         }}"
    )
}

fn rows_each_pass(source: &str) {
    super::try_operator::each_pass_alone(&TempProject::with_files("loops", BODIES, source), None);
}

#[test]
fn accepts_a_rows_loop_writing_one_column_from_another() {
    let source = rows_loop(
        "r.position = Vec2 { x: r.position.x + r.velocity.x; y: r.position.y + r.velocity.y; };",
    );
    // x: 0+1+2+3 + 4·3 = 18; y: 4·0.5 + 3·(0+2+4+6) = 38; (18 + 38)·10.
    returns_project(BODIES, &source, "560");
    rows_each_pass(&source);
}

#[test]
fn accepts_a_rows_loop_with_a_call() {
    // `swapped` isn't inlined at `-O0`, so its loop is left as written.
    let source = format!(
        "let swapped(v: Vec2): Vec2 {{ return Vec2 {{ x: v.y; y: v.x; }}; }}\
         {}",
        rows_loop("r.position = swapped(r.velocity);")
    );
    // x is each velocity's y (0 + 2 + 4 + 6), y its x (4 · 1): (12 + 4) · 10.
    returns_project(BODIES, &source, "160");
    rows_each_pass(&source);
}

// Two elements at a loop index and an offset are lent to one call: the
// proof makes them two addresses that don't alias (07 §16.03).
#[test]
fn accepts_a_loop_index_and_an_offset_lent_together_natively() {
    returns(
        "let order(mut low: i32, mut high: i32): unit {\
           if (low > high) { let kept: i32 = low + 0; low = high; high = kept; }\
         }\
         let pass(mut v: Vec<i32>): unit {\
           let mut i: usize = 0;\
           while (i + 1 < Vec.len(v)) { order(mut v[i], mut v[i + 1]); i = i + 1; }\
         }\
         let main(): i32 {\
           let mut v: Vec<i32> = Vec.new();\
           Vec.push(mut v, 3); Vec.push(mut v, 1); Vec.push(mut v, 2);\
           pass(mut v);\
           return v[0] * 100 + v[1] * 10 + v[2];\
         }",
        "123",
    );
}

// 02 §06.01.07: a loop over a slice of `str` binds each element as a
// `str`, which a native build passes on as it is.
#[test]
fn accepts_a_loop_over_strs_natively() {
    returns(
        "let joined(parts: Slice<str>): String {\
           let mut text = String.new();\
           for (let part in parts) { let s: str = part; String.push(mut text, \"{part}{s}\"); String.push(mut text, part); }\
           String.push(mut text, parts[1]);\
           return text;\
         }\
         let main(): i32 { return i32.fromLossy(String.len(joined([\"a\", \"bc\"]))); }",
        "11",
    );
}
