// Prints backtraces taken in a generic function, a closure, a trait object's method, a `Drop`, an iterator adapter and
// a chain of calls over several lines, some through a dependency (backtrace-dep.rs, its own crate), then panics through the dependency. A line
// ending in `// frame` is one a backtrace passes through: built with LLVM and with the Cranelift backend at
// `-C debuginfo=2` and `line-tables-only`, every frame in these two files must name the same function, file, line and
// column on both, and each line must be a `// frame` line. Backends runs it with backtrace.sh.
#![allow(clippy::all)]
use std::backtrace::Backtrace;
use std::hint::black_box;

fn capture(what: &str) {
    println!("== {what}");
    println!("{}", Backtrace::force_capture()); // frame
}

fn check<T: std::fmt::Debug + PartialEq>(v: T, bad: T) -> T {
    if v == bad {
        panic!("bad value {v:?}"); // frame
    }
    v
}

trait Shape {
    fn area(&self) -> u32;
}

struct Square(u32);

impl Shape for Square {
    fn area(&self) -> u32 {
        generic_area(self.0, "dyn") // frame
    }
}

fn generic_area<T: Copy + std::ops::Mul<Output = T>>(side: T, what: &str) -> T {
    capture(what); // frame
    side * side
}

struct Loud;

impl Drop for Loud {
    fn drop(&mut self) {
        capture("drop"); // frame
    }
}

#[inline(never)]
fn outer(n: u32) -> u32 {
    let k = 7;
    dep::apply(|x| check(x + k, 10), n) // frame
}

// The first statement, which borrows `*square` again, has no code: the call is the function's first.
fn no_code_first(
    square: &Square,
) -> u32 {
    square.area() // frame
}

fn main() {
    let s: Box<dyn Shape> = Box::new(Square(black_box(3)));
    println!("{}", s.area()); // frame
    println!("{}", no_code_first(&Square(4))); // frame
    {
        let _l = Loud;
    } // frame
    let f = |i: u32| {
        capture("map"); // frame
        i + 1
    };
    let v: Vec<u32> = (0..black_box(1)).map(f).collect(); // frame
    println!("{v:?}");
    let w: Vec<u32> = (0..black_box(1))
        .map(|i| {
            capture("chain"); // frame
            i + 2
        })
        .collect(); // frame
    println!("{w:?}");
    let h = dep::Holder(black_box(5u8));
    println!("{}", h.with(|x| generic_area(x, "holder"))); // frame
    println!("{}", outer(black_box(1)));
    println!("{}", outer(black_box(3))); // frame
}
