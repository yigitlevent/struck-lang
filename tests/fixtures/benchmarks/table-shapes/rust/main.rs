// The Rust twin of `src/main.sr`: a struct of `Vec`s per variant, one per
// field, and a count of the variant without fields.
struct Squares { side: Vec<i64> }
struct Rects { w: Vec<i64>, h: Vec<i64> }

fn size() -> usize { 60 }
fn steps() -> usize { 8 }

fn main() {
    let mut squares = Squares { side: Vec::new() };
    let mut rects = Rects { w: Vec::new(), h: Vec::new() };
    let mut dots: usize = 0;
    for i in 0..size() {
        let n = (i % 100) as i64;
        match i % 3 {
            0 => squares.side.push(n),
            1 => {
                rects.w.push(n);
                rects.h.push(n + 1);
            }
            _ => dots += 1,
        }
    }
    let mut total: i64 = 0;
    for _ in 0..steps() {
        for side in &squares.side { total += side * side; }
        for (w, h) in rects.w.iter().zip(&rects.h) { total += w * h; }
        total += dots as i64;
    }
    println!("{}", total);
}
