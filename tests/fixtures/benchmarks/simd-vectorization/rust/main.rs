// The Rust twin of `src/main.sr`: the same indexed loops.
fn size() -> usize { 64 }
fn steps() -> usize { 8 }

fn main() {
    let mut x: Vec<i32> = Vec::new();
    let mut y: Vec<i32> = Vec::new();
    for i in 0..size() {
        x.push((i % 100) as i32);
        y.push((i % 7) as i32);
    }
    let mut total: i64 = 0;
    for _ in 0..steps() {
        for i in 0..y.len() { y[i] = 3 * x[i] + y[i]; }
        let mut dot: i64 = 0;
        for i in 0..y.len() { dot += x[i] as i64 * y[i] as i64; }
        total += dot % 1000003;
    }
    println!("{}", total);
}
