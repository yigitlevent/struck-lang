// The Rust twin of `src/main.sr`: the same C call per element.
extern "C" {
    fn mix(x: i64) -> i64;
}

fn size() -> usize { 64 }

fn main() {
    let mut total: i64 = 0;
    for i in 0..size() {
        total += unsafe { mix(i as i64) };
    }
    println!("{}", total);
}
