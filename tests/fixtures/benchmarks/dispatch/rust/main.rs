// The Rust twin of `../src/main.sr`: the same areas
// through an enum `match`, a static trait bound, a `dyn` trait and a
// function value.
fn size() -> usize { 48 }

trait Area {
    fn area(&self) -> i32;
}

#[derive(Clone, Copy)]
enum Shape {
    Square { side: i32 },
    #[allow(dead_code)]
    Rect { w: i32, h: i32 },
    #[allow(dead_code)]
    Dot,
}

struct Square {
    side: i32,
}

impl Area for Square {
    fn area(&self) -> i32 { self.side * self.side }
}

fn by_match(s: &Shape) -> i32 {
    match *s {
        Shape::Square { side } => side * side,
        Shape::Rect { w, h } => w * h,
        Shape::Dot => 0,
    }
}

fn by_bound<A: Area>(item: &A) -> i32 { item.area() }

fn by_dyn(item: &dyn Area) -> i32 { item.area() }

fn by_value(f: &dyn Fn(i32) -> i32, x: i32) -> i32 { f(x) }

fn main() {
    let mut shapes: Vec<Shape> = Vec::new();
    let mut squares: Vec<Square> = Vec::new();
    for i in 0..size() {
        shapes.push(Shape::Square { side: (i % 7) as i32 });
        squares.push(Square { side: (i % 7) as i32 });
    }
    let mut matched = 0;
    for s in &shapes {
        matched += by_match(s);
    }
    let mut bound = 0;
    let mut dynamic = 0;
    for q in &squares {
        bound += by_bound(q);
        dynamic += by_dyn(q);
    }
    let mut valued = 0;
    for i in 0..size() {
        valued += by_value(&|x: i32| x * x, (i % 7) as i32);
    }
    println!(
        "{}",
        if matched == bound && bound == dynamic && dynamic == valued { matched } else { -1 }
    );
}
