// What locals.sh builds with `-O` and goes through one instruction at a time: each function is one way in which an optimized
// build could show a value that isn't the variable's. The comment on a line with a call of `stop` says what the backend must
// show there, as in locals.rs: `name` has its value, `!name` has none.
// Not here: `let x;` without a value. Where rustc's copy propagation has removed its assignment, it shows the value it gets
// before it has it.
#![allow(dead_code, unused_assignments, unused_variables)]
use std::hint::black_box;

#[inline(never)]
fn stop() {
    black_box(());
}

#[derive(Clone, Copy)]
struct Two {
    a: u64,
    b: u64,
    c: [u64; 3],
}

// `old` isn't needed once `new` is there, so rustc makes them one local, which then goes on as `new`.
#[inline(never)]
fn joined(n: u64) -> u64 {
    let mut old = n;
    while old < 30 {
        old += n;
    }
    stop(); // n
    let mut new = old;
    while new < 60 {
        new += n;
    }
    stop(); // !old
    black_box(new)
}

// The same with the value of an `if`, which has no name: in the other branch it is 1,000.
#[inline(never)]
fn chosen(which: bool, n: u64) -> u64 {
    let mine = black_box(n) + 1;
    stop(); // which
    let given = black_box(if which {
        mine
    } else {
        let other = black_box(1000);
        stop(); // !mine
        other
    });
    stop(); // given
    given
}

// Cranelift leaves out `two.a = 10` and `two.b = y`, so `two` is never as it is between those lines and the next.
#[inline(never)]
fn overwritten(n: u64) {
    let mut two = Two { a: 1, b: 2, c: [n; 3] };
    black_box(&two);
    two.a = 10;
    let x = n * 7;
    let y = x ^ n;
    two.a = 11;
    two.b = y;
    two.b = x;
    black_box(&two);
    stop(); // n two
    two.a = n + 1;
    let z = black_box(n + 3);
    two.a = z;
    black_box(&two);
}

// `n * m` is computed once, before the loop, and what is computed for a later statement comes before or after the
// instructions of others.
#[inline(never)]
fn moved(n: u64, m: u64) {
    let mut last = [0u64; 4];
    for i in 0..3u64 {
        let same = n * m;
        let other = same + i;
        last[(i & 3) as usize] = other;
        black_box(&last);
        stop(); // n m last same other
        let twice = other * 2;
        let again = n * m;
        black_box((same, twice, again));
    }
    stop(); // last
    black_box(last);
}

#[inline(never)]
fn nested(n: u64) {
    let mut total = 0u64;
    for i in 0..3 {
        let row = i * n;
        for j in 0..2 {
            let cell = row + j;
            total += cell;
            if cell & 1 == 0 {
                stop(); // n row
                continue;
            }
            black_box(cell);
        }
        black_box(row);
    }
    black_box(total);
}

#[inline(never)]
fn changed(mut n: u64) -> u64 {
    n += 5;
    let kept = n;
    n = black_box(n * 2);
    stop();
    black_box(kept) + n
}

// The last value of `x` is never read.
#[inline(never)]
fn unread(n: u64) -> u64 {
    let mut x = black_box(n);
    black_box(x);
    x = 6;
    stop(); // n
    let r = &n;
    let again = r;
    stop(); // n
    *again
}

#[inline(never)]
fn swapped(mut one: Two, other: &mut Two) {
    let old = one;
    one = *other;
    *other = old;
    stop(); // one other old
    one.a += 1;
    let sum = one.a + other.a;
    other.a = sum;
    other.a = sum + 1;
    let twice = sum * 2;
    stop(); // one other old
    black_box((&one, &other, twice));
}

fn main() {
    black_box(joined(black_box(7)));
    black_box(chosen(black_box(true), 5));
    black_box(chosen(black_box(false), 5));
    overwritten(black_box(9));
    moved(black_box(3), black_box(5));
    nested(black_box(3));
    black_box(changed(black_box(2)));
    black_box(unread(black_box(3)));
    let mut two = Two { a: 100, b: 200, c: [1, 2, 3] };
    swapped(Two { a: 5, b: 6, c: [7, 8, 9] }, &mut two);
}
