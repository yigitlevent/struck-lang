// The Rust twin of `src/main.sr`: a `Vec` of an enum.
#[derive(Clone, Copy)]
enum Shape { Square { side: i64 }, Rect { w: i64, h: i64 }, Dot }

fn size() -> usize { 60 }
fn steps() -> usize { 8 }

fn main() {
    let mut shapes = Vec::new();
    for i in 0..size() {
        let n = (i % 100) as i64;
        shapes.push(match i % 3 {
            0 => Shape::Square { side: n },
            1 => Shape::Rect { w: n, h: n + 1 },
            _ => Shape::Dot,
        });
    }
    let mut total: i64 = 0;
    for _ in 0..steps() {
        for shape in &shapes {
            total += match *shape {
                Shape::Square { side } => side * side,
                Shape::Rect { w, h } => w * h,
                Shape::Dot => 1,
            };
        }
    }
    println!("{}", total);
}
