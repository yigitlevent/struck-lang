// The Rust twin of `src/main.sr`: one `Vec` per variant.
struct Square { side: i64 }
struct Rect { w: i64, h: i64 }

fn size() -> usize { 60 }
fn steps() -> usize { 8 }

fn main() {
    let (mut squares, mut rects, mut dots) = (Vec::new(), Vec::new(), 0i64);
    for i in 0..size() {
        let n = (i % 100) as i64;
        match i % 3 {
            0 => squares.push(Square { side: n }),
            1 => rects.push(Rect { w: n, h: n + 1 }),
            _ => dots += 1,
        }
    }
    let mut total: i64 = 0;
    for _ in 0..steps() {
        for q in &squares { total += q.side * q.side; }
        for r in &rects { total += r.w * r.h; }
        total += dots;
    }
    println!("{}", total);
}
