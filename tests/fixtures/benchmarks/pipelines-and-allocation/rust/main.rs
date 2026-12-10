// The Rust twin of `../src/main.sr`: the same
// filter-map-sum, eagerly into a new `Vec`, lazily through iterators, and
// into a second `Vec` (Rust's standard library has no arena).
fn size() -> usize { 64 }

fn keep(x: &i64) -> bool { *x % 3 != 0 }
fn square(x: &i64) -> i64 { *x * *x }

fn main() {
    let v: Vec<i64> = (0..size()).map(|i| (i % 1024) as i64).collect();
    let eager: i64 = v.iter().map(square).collect::<Vec<i64>>().iter().sum();
    let lazy: i64 = v.iter().filter(|x| **x % 3 != 0).map(square).sum();
    let mut kept: Vec<i64> = Vec::new();
    for x in &v {
        if keep(x) {
            kept.push(square(x));
        }
    }
    let pooled: i64 = kept.iter().sum();
    println!("{}", if lazy == pooled { eager - lazy } else { -1 });
}
