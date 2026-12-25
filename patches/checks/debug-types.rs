// The statics debug-types.sh prints in gdb and lldb at the line ending in `// break`, built with LLVM and with the
// backend: every kind of type patch 0006 describes. The `static mut`s are filled in by `main` first. A closure's or
// coroutine's type has no name to give a static, so those are locals of `main`, on the lines ending in `// shown`, or in
// `// shown in gdb` where lldb without formatters would also print bytes that nothing has written yet.
// A line ending in `// shows <text>` isn't compared with LLVM, whose description no debugger reads right: gdb must
// print the text on the backend's build.
#![allow(dead_code, static_mut_refs, clippy::all)]
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Debug;
use std::future::Future;
use std::marker::PhantomData;
use std::num::{NonZeroU32, NonZeroU128, Wrapping};
use std::ops::Range;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU32};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

#[derive(Debug)]
pub struct Point {
    x: i32,
    y: i32,
}

struct Pair(u8, i64);

struct Unit;

struct Generic<T, const N: usize> {
    items: [T; N],
    marker: PhantomData<T>,
}

#[repr(C, packed)]
struct Packed {
    a: u8,
    b: u32,
}

enum Color {
    Red,
    Green = 5,
    Blue,
}

#[repr(i8)]
enum Signed {
    Low = -3,
    High = 100,
}

enum Shape {
    Circle { r: f64 },
    Rect(u32, u32),
    Empty,
}

#[repr(i16)]
enum Tagged {
    Neg(u8) = -2,
    Pos { v: u32 } = 7,
}

enum Only {
    One(u16),
}

#[repr(u8)]
enum Lone {
    Single = 7,
}

union Bits {
    int: u32,
    float: f32,
}

struct Node {
    value: i32,
    next: Option<&'static Node>,
}

struct List {
    value: u8,
    next: Option<Box<List>>,
}

struct Tree {
    name: &'static str,
    children: &'static [Tree],
}

struct Wrap<T>(T);

// Each level names a larger type, without end.
enum Grows<T> {
    More(fn(&Grows<Wrap<T>>)),
    Item(T),
}

#[repr(u128)]
enum Wide {
    Small = 1,
    Big = 1 << 100 | 7,
}

#[repr(i128)]
enum WideSigned {
    Zero = 0,
    Minus = -1,
}

#[repr(u128)]
enum WideFields {
    Tuple(u8) = 3,
    Named { z: u32 } = 1 << 64,
}

// The low 32 bits of the tag are the same in both variants.
#[repr(u128)]
enum WideSame {
    A = 1,
    B = 1 << 100 | 1,
}

// Tags of 128 bits. gdb can't read one, and lldb shows LLVM's `Some(1 << 100)` as `None`. The backend describes the
// low 32 bits as the tag, and where they don't tell the variants apart it shows bytes, never a wrong variant.
mod wide {
    use super::*;
    pub static OPTION: Option<u128> = Some(1 << 100); // shows core::option::Option<u128>::Some(1267650600228229401496703205376)
    pub static NO_OPTION: Option<u128> = None; // shows core::option::Option<u128>::None
    pub static SMALL: Wide = Wide::Small; // shows debug_types::Wide::Small
    pub static BIG: Wide = Wide::Big; // shows debug_types::Wide::Big
    pub static ZERO: WideSigned = WideSigned::Zero; // shows debug_types::WideSigned::Zero
    pub static MINUS: WideSigned = WideSigned::Minus; // shows debug_types::WideSigned::Minus
    pub static TUPLE_LIKE: WideFields = WideFields::Tuple(5); // shows debug_types::WideFields::Tuple(5)
    pub static STRUCT_LIKE: WideFields = WideFields::Named { z: 6 }; // shows debug_types::WideFields::Named{z: 6}
    pub static NICHE: Option<NonZeroU128> = NonZeroU128::new(5); // shows [5, 0 <repeats 15 times>]
    pub static SAME: WideSame = WideSame::A; // shows [1, 0 <repeats 15 times>]
}

fn triple(x: i32) -> i32 {
    x * 3
}

static POINT: Point = Point { x: 1, y: -2 };
static PAIR: Pair = Pair(7, -9_000_000_000);
static UNIT: Unit = Unit;
static GENERIC: Generic<u16, 3> = Generic { items: [1, 2, 3], marker: PhantomData };
static PACKED: Packed = Packed { a: 1, b: 0x0102_0304 };
static POINTS: [Point; 2] = [Point { x: 5, y: 6 }, Point { x: 7, y: 8 }];
static TUPLE: (Point, &str, char) = (Point { x: 9, y: 10 }, "tuple", 'λ');

static GREEN: Color = Color::Green;
static BLUE: Color = Color::Blue;
static LOW: Signed = Signed::Low;
static LESS: Ordering = Ordering::Less;
static CIRCLE: Shape = Shape::Circle { r: 1.5 };
static RECT: Shape = Shape::Rect(3, 4);
static EMPTY: Shape = Shape::Empty;
static NEG: Tagged = Tagged::Neg(200);
static POS: Tagged = Tagged::Pos { v: 77 };
static ONLY: Only = Only::One(65535);
static LONE: Lone = Lone::Single;

static SOME_INT: Option<i32> = Some(42);
static NONE_INT: Option<i32> = None;
static SOME_REF: Option<&Point> = Some(&POINT);
static NONE_REF: Option<&Point> = None;
static SOME_BOOL: Option<Option<bool>> = Some(Some(true));
static INNER_NONE: Option<Option<bool>> = Some(None);
static OUTER_NONE: Option<Option<bool>> = None;
static SOME_ORDER: Option<Ordering> = Some(Ordering::Greater);
static NONE_ORDER: Option<Ordering> = None;
static SOME_NONZERO: Option<NonZeroU32> = NonZeroU32::new(9);
static SOME_DURATION: Option<Duration> = Some(Duration::from_millis(1500));
static NONE_DURATION: Option<Duration> = None;
static SOME_FN: Option<fn(i32) -> i32> = Some(triple);
static OK: Result<u8, i16> = Ok(1);
static ERR: Result<u8, i16> = Err(-1);

static STR: &str = "hello, debugger";
static EMPTY_STR: &str = "";
static SLICE: &[u16] = &[10, 20, 30];
static SLICE_OF_POINTS: &[Point] = &[Point { x: 11, y: 12 }];
static REF: &Point = &POINT;
static REF_REF: &&i64 = &&-5;
static mut RAW: *const Point = &POINT as *const Point;
static mut NULL: *const u8 = std::ptr::null();
static DYN: &(dyn Debug + Sync) = &POINT;
static UNION: Bits = Bits { int: 0x3f80_0000 };
static FN: fn(i32) -> i32 = triple;
static UNIT_FN: fn() = print_nothing;

static ATOMIC_U32: AtomicU32 = AtomicU32::new(4319);
static ATOMIC_BOOL: AtomicBool = AtomicBool::new(true);
static ATOMIC_I64: AtomicI64 = AtomicI64::new(-64);
static ATOMIC_PTR: AtomicPtr<Point> = AtomicPtr::new(std::ptr::null_mut());
static WRAPPING: Wrapping<u8> = Wrapping(250);
static RANGE: Range<u32> = 3..8;
static NONZERO: NonZeroU32 = NonZeroU32::new(5).unwrap();
static DURATION: Duration = Duration::from_secs(3);

static LAST: Node = Node { value: 2, next: None };
static LIST: Node = Node { value: 1, next: Some(&LAST) };
static TREE: Tree = Tree { name: "root", children: &[Tree { name: "leaf", children: &[] }] };

static GROWS: Grows<u8> = Grows::Item(5);

static mut STRING: String = String::new();
static mut VEC: Vec<i32> = Vec::new();
static mut BOXED: Option<Box<Point>> = None;
static mut BOXED_STR: Option<Box<str>> = None;
static mut RC: Option<Rc<u8>> = None;
static mut ARC: Option<Arc<str>> = None;
static mut CELL: Cell<i32> = Cell::new(12);
static mut REF_CELL: RefCell<i32> = RefCell::new(13);
static mut MAP: Option<HashMap<u8, u8>> = None;
static mut BOX_LIST: Option<Box<List>> = None;

fn print_nothing() {}

fn adder(n: i32) -> impl Fn(i32) -> i32 {
    move |x| x + n
}

// Its type names itself.
fn myself() -> impl Copy {
    myself
}

struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = u8;
    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<u8> {
        if std::mem::replace(&mut self.0, true) { Poll::Ready(3) } else { Poll::Pending }
    }
}

async fn fetch(id: u32) -> u32 {
    let kept = id + 1;
    let got = YieldOnce(false).await;
    kept + u32::from(got)
}

fn poll_once<F: Future>(future: &mut F) -> bool {
    // It isn't moved after this: each is a local of `main` that stays where it is.
    let future = unsafe { Pin::new_unchecked(future) };
    future.poll(&mut Context::from_waker(Waker::noop())).is_ready()
}

// LLVM leaves out the debug info of a static the program never uses.
macro_rules! keep {
    ($($name:ident),* $(,)?) => {
        $(std::hint::black_box(&raw const $name);)*
    };
}

fn main() {
    keep!(
        POINT,
        PAIR,
        UNIT,
        GENERIC,
        PACKED,
        POINTS,
        TUPLE,
        GREEN,
        BLUE,
        LOW,
        LESS,
        CIRCLE,
        RECT,
        EMPTY,
        NEG,
        POS,
        ONLY,
        LONE,
        SOME_INT,
        NONE_INT,
        SOME_REF,
        NONE_REF,
        SOME_BOOL,
        INNER_NONE,
        OUTER_NONE,
        SOME_ORDER,
        NONE_ORDER,
        SOME_NONZERO,
        SOME_DURATION,
        NONE_DURATION,
        SOME_FN,
        OK,
        ERR,
        STR,
        EMPTY_STR,
        SLICE,
        SLICE_OF_POINTS,
        REF,
        REF_REF,
        RAW,
        NULL,
        DYN,
        UNION,
        FN,
        UNIT_FN,
        ATOMIC_U32,
        ATOMIC_BOOL,
        ATOMIC_I64,
        ATOMIC_PTR,
        WRAPPING,
        RANGE,
        NONZERO,
        DURATION,
        LAST,
        LIST,
        TREE,
        GROWS,
        STRING,
        VEC,
        BOXED,
        BOXED_STR,
        RC,
        ARC,
        CELL,
        REF_CELL,
        MAP
    );
    std::hint::black_box((&wide::OPTION, &wide::NO_OPTION, &wide::SMALL, &wide::BIG, &wide::ZERO, &wide::MINUS));
    std::hint::black_box((&wide::TUPLE_LIKE, &wide::STRUCT_LIKE, &wide::NICHE, &wide::SAME));
    unsafe {
        STRING.push_str("owned");
        VEC.extend([4, 5, 6]);
        BOXED = Some(Box::new(Point { x: 21, y: 22 }));
        BOXED_STR = Some("boxed".into());
        RC = Some(Rc::new(8));
        ARC = Some("arc".into());
        MAP = Some(HashMap::from([(1, 2)]));
        BOX_LIST = Some(Box::new(List { value: 1, next: Some(Box::new(List { value: 2, next: None })) }));
        ATOMIC_PTR.store(&raw const POINT as *mut Point, std::sync::atomic::Ordering::SeqCst);
    }

    let (n, text, pair) = (7u16, String::from("captured"), (1u8, 2u32));
    let mut count = 1u64;
    let no_captures = || 1; // shown
    let by_reference = |x: u16| x + n + text.len() as u16; // shown
    let mut by_mutable = || count += 1; // shown
    let by_value = move || u32::from(pair.0) + pair.1; // shown
    let nested = move || by_value() + 1; // shown
    let returned = adder(5); // shown
    let in_a_struct = (0..3).map(|x| x + i32::from(n)); // shown
    let async_closure = async |x: u16| x + n; // shown
    let not_started = fetch(1); // shown in gdb
    let mut waiting = fetch(10); // shown
    let mut finished = fetch(20); // shown in gdb
    let mut block = async { [YieldOnce(false).await, n as u8] }; // shown in gdb
    assert!(!poll_once(&mut waiting) && !poll_once(&mut block));
    assert!(!poll_once(&mut finished) && poll_once(&mut finished));

    let function = triple; // shows fn(i32) -> i32 {debug_types::triple}
    let constructor = Some::<u8>; // shows fn(u8) -> core::option::Option<u8> {core::option::Option::Some<u8>}
    let generic = std::mem::size_of::<Point>; // shows fn() -> usize {core::mem::size_of<debug_types::Point>}
    let itself = myself(); // shows fn() -> <recursive_type> {debug_types::myself}
    let beside = (triple, 5u8); // shows (fn(i32) -> i32 {debug_types::triple}, 5)

    // Their addresses keep them all in memory, before the stop and after it.
    macro_rules! keep_locals {
        () => {
            std::hint::black_box((&no_captures, &by_reference, &mut by_mutable, &by_value, &nested, &returned));
            std::hint::black_box((&in_a_struct, &async_closure, &not_started, &waiting, &finished, &block));
            std::hint::black_box((&function, &constructor, &generic, &itself, &beside));
        };
    }
    keep_locals!();
    println!("{}", unsafe { STRING.len() } + FN(1) as usize + SOME_FN.map_or(0, |f| f(1)) as usize); // break
    keep_locals!();
    UNIT_FN();
}
