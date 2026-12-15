// The Rust twin of `../src/main.sr`: the same keys in a `HashMap` and a
// `BTreeMap`.
use std::collections::{BTreeMap, HashMap};

fn size() -> usize { 64 }
fn steps() -> usize { 128 }

fn next(seed: u64) -> u64 {
    seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)
}

fn main() {
    let mut hashed: HashMap<u64, i64> = HashMap::new();
    let mut sorted: BTreeMap<u64, i64> = BTreeMap::new();
    let span = size() as u64 * 4;
    let mut seed: u64 = 7;
    for i in 0..size() {
        seed = next(seed);
        let key = (seed >> 33) % span;
        hashed.insert(key, i as i64);
        sorted.insert(key, i as i64);
    }
    let mut sum: i64 = 0;
    for _ in 0..steps() {
        seed = next(seed);
        let key = (seed >> 33) % span;
        sum += hashed.get(&key).copied().unwrap_or(1);
        sum += sorted.get(&key).copied().unwrap_or(1);
    }
    for k in 0..size() * 4 {
        if k % 3 == 0 {
            hashed.remove(&(k as u64));
            sorted.remove(&(k as u64));
        }
    }
    for (_, value) in sorted.range(span / 4..span / 2) {
        sum += value;
    }
    sum += hashed.len() as i64 * 1000 + sorted.len() as i64;
    println!("{}", sum);
}
