// The Rust twin of `src/main.sr`: the same sums, from 64-byte records and
// from the one field.
#![allow(dead_code)]
struct Particle { x: i64, y: i64, z: i64, vx: i64, vy: i64, vz: i64, mass: i64, id: i64 }

fn size() -> usize { 64 }
fn steps() -> usize { 8 }

fn main() {
    let mut wide = Vec::new();
    let mut narrow = Vec::new();
    for i in 0..size() {
        let n = (i % 1000) as i64;
        wide.push(Particle { x: n, y: n + 1, z: n + 2, vx: 1, vy: 2, vz: 3, mass: 7, id: n });
        narrow.push(n);
    }
    let (mut a, mut b) = (0i64, 0i64);
    for s in 0..steps() {
        for p in &wide { a = a + p.x + s as i64; }
        for x in &narrow { b = b + *x + s as i64; }
    }
    println!("{}", if a == b { a % 1000000 } else { -1 });
}
