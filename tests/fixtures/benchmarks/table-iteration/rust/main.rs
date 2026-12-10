// The Rust twin of `../src/main.sr`: the same bodies
// as structs of arrays, one with `Vec2` columns and one with each
// coordinate its own column, integrated in the same order.
fn size() -> usize { 32 }
fn steps() -> usize { 16 }

#[derive(Clone, Copy)]
struct Vec2 {
    x: f32,
    y: f32,
}

struct Bodies {
    position: Vec<Vec2>,
    velocity: Vec<Vec2>,
    mass: Vec<f32>,
}

struct FlatBodies {
    position_x: Vec<f32>,
    position_y: Vec<f32>,
    velocity_x: Vec<f32>,
    velocity_y: Vec<f32>,
    mass: Vec<f32>,
}

fn main() {
    let mut bodies = Bodies { position: Vec::new(), velocity: Vec::new(), mass: Vec::new() };
    let mut flat = FlatBodies {
        position_x: Vec::new(),
        position_y: Vec::new(),
        velocity_x: Vec::new(),
        velocity_y: Vec::new(),
        mass: Vec::new(),
    };
    for i in 0..size() {
        let p = Vec2 { x: i as f32, y: 0.0 };
        let v = Vec2 { x: 1.0, y: i as f32 * 0.5 };
        bodies.position.push(p);
        bodies.velocity.push(v);
        bodies.mass.push(1.0);
        flat.position_x.push(p.x);
        flat.position_y.push(p.y);
        flat.velocity_x.push(v.x);
        flat.velocity_y.push(v.y);
        flat.mass.push(1.0);
    }
    for _ in 0..steps() {
        for (p, v) in bodies.position.iter_mut().zip(&bodies.velocity) {
            *p = Vec2 { x: p.x + v.x, y: p.y + v.y };
        }
        for i in 0..flat.position_x.len() {
            flat.position_x[i] += flat.velocity_x[i];
            flat.position_y[i] += flat.velocity_y[i];
        }
    }
    // Both sums run in the same order, in `f64`, so they agree exactly.
    let mut a: f64 = 0.0;
    for p in &bodies.position {
        a = a + p.x as f64 + p.y as f64;
    }
    let mut b: f64 = 0.0;
    for i in 0..flat.position_x.len() {
        b = b + flat.position_x[i] as f64 + flat.position_y[i] as f64;
    }
    println!("{}", if a == b { a as i64 } else { -1 });
}
