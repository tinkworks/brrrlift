// What locals.sh stops in: arguments and local variables of many kinds. Each call of `stop` is a stop, where the
// variables of the calling function, and of its two callers, are printed. The comment on the line that such a function
// is at says what the backend must show there: `name` has LLVM's value, `!name` has none. For every other variable it may say either, but never another value than LLVM's.
// A number or pointer is asked for only where the code still needs it: after that the backend no longer keeps it.
#![allow(dead_code, unused_assignments, unused_variables)]
#![feature(coroutines, coroutine_trait, stmt_expr_attributes)]
use std::future::Future;
use std::hint::black_box;
use std::ops::{Coroutine, CoroutineState};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

#[inline(never)]
fn stop() {
    black_box(());
}

#[derive(Clone, Copy, Debug)]
struct Small {
    a: u16,
    b: u8,
}
#[derive(Clone, Copy, Debug)]
struct Pair {
    first: u64,
    second: u8,
}
#[derive(Clone, Debug)]
struct Large {
    id: u64,
    name: String,
    data: [u32; 6],
}
#[derive(Clone, Copy, Debug)]
#[repr(align(64))]
struct Aligned(u64);
#[derive(Clone, Copy, Debug)]
struct Unit;
#[derive(Debug)]
enum Shape {
    Dot,
    Circle(f64),
    Rect { w: u32, h: u32 },
}
struct Loud(u32);
impl Drop for Loud {
    fn drop(&mut self) {
        let was = self.0;
        stop(); // self was
        black_box((was, self.0));
    }
}

fn scalars(i: i8, j: i16, k: i32, l: i64, u: u128, b: bool, c: char, f: f32, d: f64) {
    stop(); // i j k l u b c f d
    let sum = l + i as i64;
    let half = d / 2.0;
    stop(); // sum half l d
    black_box((i, j, k, l, u, b, c, f, d));
    black_box((sum, half));
}

fn aggregates(small: Small, pair: Pair, large: Large, tuple: (u8, u64), array: [u16; 5], unit: Unit, shape: Shape) {
    stop(); // small pair large tuple array unit shape
    let Large { id, name, data } = large;
    let first = array[1];
    stop(); // id name data small pair array
    black_box((id, &name, &data, first, small, pair, tuple, array, unit, &shape));
}

fn references(r: &u32, m: &mut u64, s: &str, slice: &[u16], large: &Large, object: &dyn std::fmt::Debug, boxed: Box<u32>) {
    stop(); // r m s slice large boxed
    *m += 1;
    let copy = *m;
    let sub = &s[1..];
    stop(); // m copy sub s
    black_box((r, m, s, slice, large, object, &boxed, copy, sub));
}

fn many(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64, h: u64, i: u64, j: Pair, k: Large, l: u8) {
    stop(); // a b c d e f g h i j k l
    black_box((a, b, c, d, e, f, g, h, i, j, &k, l));
}

fn assigned_later(which: bool) {
    let late: u64;
    let text: String;
    stop(); // !late !text which
    if which {
        late = black_box(7);
        stop(); // late !text
        text = String::from("yes");
    } else {
        text = String::from("no");
        stop(); // !late text
        late = black_box(8);
    }
    stop(); // late text
    black_box((late, &text));
}

fn moved(text: String, loud: Loud) {
    stop(); // text loud
    let taken = text;
    stop(); // !text taken loud
    drop(loud);
    stop(); // !loud taken
    drop(taken);
    stop(); // !taken
}

fn shadowed(n: u32) {
    let n = u64::from(n) + 1;
    stop(); // n
    {
        let n = [n, n + 1];
        stop(); // n
        black_box(n);
    }
    let n = format!("{n}");
    stop(); // n
    black_box(n);
}

fn looped(limit: u32) {
    let mut total = 0;
    let mut last = Small { a: 0, b: 0 };
    for i in 0..limit {
        let each;
        let row: [u64; 5];
        stop(); // i total last limit !each !row
        let twice = i * 2;
        total += twice;
        each = black_box(twice + 1);
        last = Small { a: each as u16, b: i as u8 };
        row = [u64::from(i); 5];
        stop(); // i total last each row
        black_box((each, last, i, limit, &row));
    }
    stop(); // total last
    black_box((total, last));
}

fn swapped(mut a: u64, mut b: u64) {
    for _ in 0..3 {
        let old = a;
        a = b;
        b = old + b;
        stop(); // a b
    }
    black_box((a, b));
}

fn matched(shape: &Shape) {
    match shape {
        Shape::Dot => stop(), // shape
        Shape::Circle(radius) if *radius > 100.0 => stop(),
        Shape::Circle(radius) => {
            stop(); // radius shape
            black_box(radius);
        }
        &Shape::Rect { w, h } => {
            let area = w * h;
            stop(); // w h area shape
            black_box((w, h, area));
        }
    }
    black_box(shape);
}

fn closures(base: u32) {
    let name = String::from("captured");
    let mut count = 0u64;
    let by_reference = |x: u32| {
        let y = x + base;
        stop(); // x y name base
        black_box((x, y, &name, base));
    };
    by_reference(black_box(2));
    let mut by_mutable = || {
        count += 5;
        stop(); // count
        count += 1;
    };
    by_mutable();
    let pair = Pair { first: 9, second: 8 };
    let by_value = move |z: Small| {
        stop(); // z pair name
        black_box((pair, z, &name));
    };
    by_value(Small { a: 1, b: 2 });
    stop(); // count pair by_value !name
    black_box((count, pair));
}

struct Record<T: ?Sized> {
    id: u64,
    rest: T,
}
struct Token;

/// Where a variable of the calling closure is: locals.sh has the names, in the order of these calls.
#[inline(never)]
fn is_at(pointer: *const ()) {
    black_box(pointer);
}

// A closure that only uses what is behind a pointer captures that: the variable is a `str`, not a `&str`. lldb shows
// bytes up to a zero, so these end in one.
fn captured_unsized(text: Box<str>, items: &mut [u16], object: &dyn std::fmt::Debug, record: &Record<[u8]>) {
    let by_reference = || {
        stop(); // text items object record
        is_at(text.as_ptr().cast());
        is_at(items.as_ptr().cast());
        is_at((&raw const *object).cast());
        is_at((&raw const *record).cast());
        black_box(record.id);
    };
    by_reference();
    let mut by_mutable = || {
        items[0] += 1;
        stop(); // items
        is_at(items.as_ptr().cast());
        items[1] += 1;
    };
    by_mutable();
    // It is called with its captures, and they are one wide pointer: no memory holds it.
    let token = Token;
    let once = || {
        let taken = token;
        stop(); // text
        is_at(text.as_ptr().cast());
        black_box((&taken, text.len()));
    };
    once();
}

fn generic<T: Copy + std::fmt::Debug, const N: usize>(items: [T; N]) -> T {
    let first = items[0];
    stop(); // items first
    black_box(items);
    first
}

fn aligned(value: Aligned, plain: u64) {
    let other = Aligned(value.0 + 1);
    stop(); // plain
    black_box((value, other, plain));
}

fn constants() {
    let number = 42;
    let truth = true;
    let float = 1.5f32;
    let text = "literal";
    let nothing = ();
    let none: Option<u32> = None;
    stop(); // number truth float
    black_box((number, truth, float, text, nothing, none));
}

fn caught() {
    let before = String::from("before");
    let result = std::panic::catch_unwind(|| {
        let inside = Loud(77);
        std::panic::resume_unwind(Box::new(5u8));
    });
    stop(); // before
    black_box((&before, &result));
}

fn recursive(depth: u32) -> u32 {
    let here = depth * 10;
    if depth == 0 {
        stop(); // here depth
        return black_box(here) + depth;
    }
    let below = recursive(depth - 1);
    stop(); // here below depth
    black_box(here) + below + depth
}

impl Large {
    fn rename(&mut self, name: &str) {
        self.name = String::from(name);
        stop(); // self
        black_box(self.id);
    }
}

struct Holder {
    loud: Loud,
    text: String,
    number: u32,
}

fn field_assigned(which: bool) {
    let mut holder = Holder { loud: Loud(1), text: String::from("first"), number: 6 };
    stop(); // holder
    holder.text = String::from("second");
    stop(); // holder
    holder.loud = Loud(2);
    stop(); // holder
    if which {
        let taken = holder.text;
        stop(); // !holder taken
        black_box(&taken);
        return;
    }
    drop(holder.loud);
    stop(); // !holder
    black_box((&holder.text, holder.number));
}

fn passed_on(n: u64) {
    let sum = n + 1;
    used_up(sum); // !sum
}

#[inline(never)]
fn used_up(n: u64) {
    black_box((n ^ 0xffff, n * 3, n * 5, n * 7, n * 9));
    stop(); // !n
}

// 128-bit integers, which are in two registers: arguments, and values that are computed, extended and constant.
fn wide(a: i128, b: u128, small: u64, near: i32) {
    let sum = a + 1;
    let extended = u128::from(small);
    let negative = i128::from(near);
    let number = 0x0123_4567_89ab_cdef_1122_3344_5566_7788u128;
    let pair = (b, small);
    stop(); // a b small sum extended negative number pair
    black_box((a, b, small, sum, extended));
    black_box((negative, number, pair));
}

fn wide_looped(mut total: u128) {
    for i in 0..3 {
        total = total + total + i;
        stop(); // total i
        black_box(i);
    }
    black_box(total);
}

#[inline(never)]
fn wide_used_up(n: u128) {
    black_box((n ^ 0xffff, n + 3, n + 5, n + 7, n + 9));
    stop(); // !n
}

struct Counter {
    value: u32,
}
impl Counter {
    fn add(&mut self, by: u32) -> u32 {
        let old = self.value;
        self.value += by;
        stop(); // self old by
        black_box((by, self.value));
        old
    }
    fn finish(self) -> u32 {
        stop(); // self
        self.value
    }
}

/// Suspends once.
struct Later(bool);
impl Future for Later {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) { Poll::Ready(()) } else { Poll::Pending }
    }
}

/// Polls `future` to its end, or `most` times and then drops it.
fn poll(future: impl Future<Output = ()>, most: u32) {
    let mut future = Box::pin(future);
    for _ in 0..most {
        if future.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready() {
            break;
        }
    }
}

async fn kept(number: u32, text: String, pair: Pair) {
    let sum = number + 1;
    let late: u64;
    let list = vec![1u8, 2];
    stop(); // sum text pair list !late
    Later(false).await;
    stop(); // sum text pair list !late
    let taken = list;
    Later(false).await;
    late = black_box(3);
    stop(); // sum text pair !list taken late
    Later(false).await;
    stop(); // sum text pair !list taken late
    drop(text);
    Later(false).await;
    stop(); // sum !text pair taken late
    black_box((number, sum, pair, &taken, late));
}

async fn branches(which: bool, loud: Loud) {
    let late: Large;
    if which {
        let here = [7u64; 4];
        Later(false).await;
        stop(); // here !late which loud
        black_box(&here);
        drop(loud);
        Later(false).await;
        stop(); // here !late which !loud
        late = Large { id: 4, name: String::from("late"), data: [here[0] as u32; 6] };
    } else {
        let there = [Pair { first: 5, second: 6 }; 3];
        Later(false).await;
        stop(); // there !late which loud
        late = Large { id: there[0].first, name: String::from("other"), data: [8; 6] };
    }
    Later(false).await;
    stop(); // late which !loud
    black_box(&late);
}

async fn rounds(limit: u32) {
    let mut total = 0;
    for i in 0..limit {
        let each: u32;
        let row: [u64; 5];
        stop(); // i total limit !each !row
        Later(false).await;
        stop(); // i total limit !each !row
        each = i * 2;
        row = [u64::from(i); 5];
        total += each;
        Later(false).await;
        stop(); // i total limit each row
        black_box((each, &row));
    }
    stop(); // total limit
    Later(false).await;
    black_box(total);
}

async fn borrowed(numbers: &[u32], count: &mut u32) {
    let first = &numbers[0];
    let own = [*first; 3];
    let inside = &own[1..];
    Later(false).await;
    *count += 1;
    stop(); // numbers count first own inside
    black_box((first, inside, count));
}

async fn outer(name: &str) {
    let mut count = 7;
    let before = String::from(name);
    borrowed(&[4, 5], &mut count).await; // name count before
    stop(); // name count before
    let captured = Small { a: 21, b: 22 };
    let block = async {
        let own = u64::from(captured.a);
        Later(false).await;
        stop(); // own captured before
        black_box((own, &captured, &before));
    };
    block.await;
    let owned = Pair { first: 23, second: 24 };
    let block = async move {
        stop(); // owned before
        Later(false).await;
        stop(); // owned before
        let length = before.len();
        Later(false).await;
        stop(); // owned before length
        black_box((&owned, length));
    };
    block.await;
    stop(); // name count captured !before owned
    black_box((name, count, &captured, &owned));
}

/// Dropped in its first or its second state: each `Loud` then stops with this function's last line around it.
async fn dropped(number: u64, text: String) {
    let first = Loud(31);
    let pair = Pair { first: number, second: 32 };
    Later(false).await;
    let second = Loud(33);
    let array = [number; 3];
    Later(false).await;
    let never = Loud(34);
    black_box((&first, pair, &second, array, &never, &text));
} // number text

fn yields(start: u32) {
    let text = "yielded";
    let mut coroutine = #[coroutine]
    move |by: u32| {
        let next = start + by;
        stop(); // next by start text
        black_box(by);
        let sent = yield next;
        let both = [next, sent];
        stop(); // next sent both start text
        let last = yield sent;
        stop(); // next sent last both start text
        black_box((next, sent, last, both, start, text));
    };
    let first = Pin::new(&mut coroutine).resume(1);
    let mut moved = coroutine;
    let second = Pin::new(&mut moved).resume(2);
    let end = Pin::new(&mut moved).resume(3);
    stop(); // start
    assert!(matches!((first, second, end), (CoroutineState::Yielded(_), CoroutineState::Yielded(2), CoroutineState::Complete(()))));
    black_box(start);
}

fn main() {
    let large = Large { id: 1 << 40, name: String::from("large"), data: [1, 2, 3, 4, 5, 6] };
    scalars(-1, -300, 70_000, 1 << 40, 3 << 100, true, 'é', 1.25, -2.5);
    aggregates(
        Small { a: 500, b: 6 },
        Pair { first: 11, second: 12 },
        large.clone(),
        (3, 4),
        [10, 20, 30, 40, 50],
        Unit,
        Shape::Circle(0.5),
    );
    let mut m = 99;
    references(&31, &mut m, "string", &[7, 8, 9], &large, &Unit, Box::new(13));
    many(1, 2, 3, 4, 5, 6, 7, 8, 9, Pair { first: 10, second: 1 }, large.clone(), 12);
    assigned_later(black_box(true));
    assigned_later(black_box(false));
    moved(String::from("moved"), Loud(5));
    shadowed(1);
    looped(3);
    swapped(1, 1);
    for shape in [Shape::Dot, Shape::Circle(2.5), Shape::Rect { w: 3, h: 4 }] {
        matched(&shape);
    }
    closures(40);
    captured_unsized("behind\0".into(), &mut [7, 8, 9], &Unit, &Record { id: 21, rest: [1, 2, 3, 0] });
    black_box(generic([1u8, 2, 3]));
    black_box(generic([1.5f64, 2.5]));
    aligned(Aligned(64), 6);
    constants();
    caught();
    black_box(recursive(2));
    large.clone().rename("renamed");
    field_assigned(black_box(true));
    field_assigned(black_box(false));
    passed_on(black_box(20));
    wide(black_box(-(5 << 100)), black_box(7 << 90), black_box(8), black_box(-9));
    wide_looped(black_box(1 << 70));
    wide_used_up(black_box(1 << 80));
    let mut counter = Counter { value: 3 };
    black_box(counter.add(4));
    black_box(counter.finish());
    poll(kept(50, String::from("kept"), Pair { first: 51, second: 52 }), 9);
    poll(branches(black_box(true), Loud(60)), 9);
    poll(branches(black_box(false), Loud(61)), 9);
    poll(rounds(2), 9);
    poll(outer("outer"), 9);
    poll(dropped(70, String::from("first")), 1);
    poll(dropped(71, String::from("second")), 2);
    yields(80);
}
