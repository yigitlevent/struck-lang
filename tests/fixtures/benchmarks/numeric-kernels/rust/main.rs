// The Rust twin of `../src/main.sr`: the same kernels,
// in the same order of operations, so both give the same checksum. The
// timing harness rewrites `size()` in both.
fn size() -> usize { 64 }
fn steps() -> usize { 8 }

/// A float sum in Struck's balanced-tree order (03 §10.2).
fn tree_sum(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut level: Vec<f64> = values.to_vec();
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|pair| if pair.len() == 2 { pair[0] + pair[1] } else { pair[0] })
            .collect();
    }
    level[0]
}

fn filled(n: usize, scale: f64) -> Vec<f64> {
    (0..n).map(|i| i as f64 * scale).collect()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut total = 0.0;
    for i in 0..a.len() {
        total += a[i] * b[i];
    }
    total
}

fn prefix(v: &mut [i64]) {
    for i in 1..v.len() {
        v[i] += v[i - 1];
    }
}

fn stencil(source: &[f64], target: &mut [f64]) {
    for i in 1..source.len() - 1 {
        target[i] = (source[i - 1] + source[i] + source[i + 1]) / 3.0;
    }
}

fn main() {
    let n = size();
    let a = filled(n, 0.5);
    let b = filled(n, 2.0);
    let mut sums: Vec<i64> = (0..n).map(|i| i as i64).collect();
    prefix(&mut sums);
    let mut grid = filled(n, 1.0);
    let mut next = filled(n, 0.0);
    for _ in 0..steps() {
        stencil(&grid, &mut next);
        stencil(&next, &mut grid);
    }
    println!("{}", dot(&a, &b) as i64 + sums[n - 1] + tree_sum(&grid) as i64);
}
