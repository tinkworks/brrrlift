// What debugger.sh drives gdb through: a breakpoint on the line ending in `// break`, then the call stack, stepping
// over and into a closure, `finish` with its return value, and the locals of `main`.
#![allow(clippy::all)]
#[derive(Debug)]
struct Point {
    x: i32,
    y: i32,
}

fn add<T: std::ops::Add<Output = T> + Copy>(a: T, b: T) -> T {
    let sum = a + b;
    sum
}

fn work(p: &Point, scale: i32) -> i32 {
    let name = String::from("pt");
    let v = vec![p.x, p.y, scale];
    let total = add(p.x * scale, p.y);
    let f = |k: i32| k + total;
    println!("{name} {v:?}"); // break
    f(1)
}

fn main() {
    let p = Point { x: 3, y: 4 };
    let n: u64 = 42;
    let r = work(&p, 2);
    println!("{r} {n} {p:?}");
}
