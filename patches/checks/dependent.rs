// The program that uses dependency.rs's generic functions, for locals.sh. It is never optimized.
use std::hint::black_box;

fn main() {
    black_box(dependency::joined(black_box(7u32)));
    dependency::parameter(black_box(100), black_box(2u32));
    dependency::named(black_box(true), 5, black_box(9u32));
    dependency::named(black_box(false), 5, black_box(9u32));
    dependency::unnamed(black_box(true), 5, black_box(9u32));
    dependency::unnamed(black_box(false), 5, black_box(9u32));
    dependency::counted(black_box(4u32), 3);
}
