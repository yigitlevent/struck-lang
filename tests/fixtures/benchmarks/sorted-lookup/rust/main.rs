// The Rust twin of `../src/main.sr`: the same rows as a struct of
// arrays kept in key order, searched with `partition_point`.
fn size() -> usize { 64 }
fn steps() -> usize { 32 }

struct Offers {
    market: Vec<u32>,
    material: Vec<u32>,
    tonnes: Vec<i64>,
}

impl Offers {
    fn key(&self, i: usize) -> (u32, u32) {
        (self.market[i], self.material[i])
    }

    // The first row whose key is not less than `key`, and the first
    // greater than it: rows are in key order, so both are binary searches.
    fn bounds(&self, key: (u32, u32)) -> (usize, usize) {
        let n = self.market.len();
        let mut lo = 0;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.key(mid) < key { lo = mid + 1 } else { hi = mid }
        }
        let start = lo;
        hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.key(mid) <= key { lo = mid + 1 } else { hi = mid }
        }
        (start, lo)
    }
}

fn main() {
    let mut offers = Offers { market: Vec::new(), material: Vec::new(), tonnes: Vec::new() };
    for i in 0..size() {
        offers.market.push((i / 16) as u32);
        offers.material.push((i % 16 / 4) as u32);
        offers.tonnes.push((i % 7) as i64);
    }
    let markets = size() / 16;
    let mut sum: i64 = 0;
    for s in 0..steps() {
        let key = ((s * 7 % markets) as u32, (s % 4) as u32);
        let (start, end) = offers.bounds(key);
        sum += offers.tonnes[start..end].iter().sum::<i64>();
        let first = if start < end { offers.tonnes[start] } else { 0 };
        sum += first * 100;
    }
    println!("{}", sum);
}
