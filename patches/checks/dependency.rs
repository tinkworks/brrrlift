// A dependency of dependent.rs, for locals.sh: generic functions, which rustc compiles in the crate that uses them, from
// the MIR of this crate's build. Built with `-O`, that MIR can have made one local of two (as optimized.rs says), also where
// the program itself isn't optimized. The comment on a line with a call of `stop` says what the backend must show there
// then: `name` has its value, `!name` and `?name` have none. Built without `-O`, `name` and `?name` have their value.
use std::hint::black_box;

#[inline(never)]
pub fn stop() {
    black_box(());
}

#[inline(never)]
fn use_it(n: u64) {
    black_box(n);
}

#[inline(never)]
fn use_both(n: u64, m: u64) {
    black_box((n, m));
}

#[inline(never)]
fn stop_with(n: u64) -> u64 {
    stop();
    black_box(n)
}

// `new` goes on in `old`.
#[inline(never)]
pub fn joined<T: Copy + Into<u64>>(n: T) -> u64 {
    let mut old = n.into();
    while old < 30 {
        old += n.into();
    }
    stop(); // n !old
    let mut new = old;
    while new < 60 {
        new += n.into();
    }
    stop(); // !old !new
    new
}

// As in `merge` of the standard library's sort: what is chosen goes on in the parameter.
#[inline(never)]
pub fn parameter<T: Copy + Into<u64>>(mid: u64, n: T) {
    let len = black_box(140);
    let right = len - mid + n.into();
    stop(); // !mid right
    let save = if mid <= right { mid } else { right };
    stop(); // !mid !save right
    use_both(save, right);
}

// So few lines that the optimized MIR has no storage markers. `mine` has two names.
#[inline(never)]
pub fn named<T: Copy + Into<u64>>(which: bool, mine: u64, n: T) {
    let given = if which { mine } else { n.into() };
    stop(); // !mine !given
    use_it(given);
}

// The same without a second name: the parameter isn't `mut`.
#[inline(never)]
pub fn unnamed<T: Copy + Into<u64>>(which: bool, mine: u64, n: T) {
    use_both(if which { mine } else { n.into() }, stop_with(1)); // !mine
}

// Variables that are assigned more than once, and are nothing else.
#[inline(never)]
pub fn counted<T: Copy + Into<u64>>(n: T, mut left: u64) {
    let mut total = 0u64;
    while left > 0 {
        total += n.into();
        left -= 1;
        stop(); // n ?total ?left
    }
    use_it(total);
}
