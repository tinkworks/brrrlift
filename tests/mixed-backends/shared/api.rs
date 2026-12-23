// The API both libraries compile, `plain` at `opt-level = 0` and `opt` at 2: whatever one back end calls in the other.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::panic::{self, UnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What this crate's name is, as the lines print it.
pub const NAME: &str = env!("CARGO_PKG_NAME");

pub static CALLS: AtomicUsize = AtomicUsize::new(0);
pub static DROPS: AtomicUsize = AtomicUsize::new(0);
pub static TABLE: [u32; 4] = [1, 2, 3, 5];

thread_local! {
    pub static TL_CONST: Cell<u64> = const { Cell::new(7) };
    pub static TL_LAZY: RefCell<Vec<u32>> = RefCell::new(vec![1, 2, 3]);
}

pub fn bump() -> usize {
    CALLS.fetch_add(1, Ordering::SeqCst) + 1
}

/// The address of `TABLE` as this crate sees it: the caller compares it with its own view.
pub fn table_addr() -> usize {
    TABLE.as_ptr() as usize
}

/// Adds `by` to this thread's `TL_CONST` and pushes it on `TL_LAZY`, and returns both.
pub fn tl_step(by: u64) -> (u64, Vec<u32>) {
    TL_CONST.with(|c| c.set(c.get() + by));
    let now = TL_CONST.with(Cell::get);
    TL_LAZY.with(|v| v.borrow_mut().push(u32::try_from(now % 1000).unwrap_or(0)));
    (now, TL_LAZY.with(|v| v.borrow().clone()))
}

/// Generic: instantiated in the crate that calls it, by that crate's back end.
pub fn sum<T: Copy + Into<i128>>(xs: &[T]) -> i128 {
    xs.iter().map(|&x| x.into()).sum()
}

/// Generic over a closure, with a generic struct by value.
pub fn fold_pairs<T: Copy, R>(xs: &[(T, T)], init: R, f: impl Fn(R, T, T) -> R) -> R {
    xs.iter().fold(init, |acc, &(a, b)| f(acc, a, b))
}

#[inline]
pub fn mix(a: u64, b: u64) -> u64 {
    a.rotate_left(7) ^ b.wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

#[inline(always)]
pub fn mix_always(a: u64, b: u64) -> u64 {
    mix(b, a).wrapping_add(a >> 3)
}

#[inline(never)]
pub fn mix_never(a: u64, b: u64) -> u64 {
    mix_always(a ^ 0xff, b)
}

pub fn mix_ptr() -> fn(u64, u64) -> u64 {
    mix_never
}

pub fn wide(a: i128, b: u128) -> (i128, u128) {
    (a.wrapping_mul(3).wrapping_sub(1), b.rotate_left(17) ^ a.cast_unsigned())
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wide {
    pub tag: u8,
    pub v: i128,
    pub w: u128,
}

pub extern "C" fn wide_c(x: Wide, y: i128) -> Wide {
    Wide { tag: x.tag.wrapping_add(1), v: x.v ^ y, w: x.w.wrapping_add(y.cast_unsigned()) }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Floats {
    pub x: f32,
    pub y: f32,
    pub z: f64,
}

/// Floats as scalars and in a struct, by value.
pub extern "C" fn floats_c(a: f32, b: f64, c: Floats) -> Floats {
    Floats { x: c.x * a, y: c.y - a, z: f64::from(a) * b + c.z }
}

pub fn vec_in_out(mut v: Vec<u64>, extra: Vec<String>) -> (Vec<u64>, String) {
    v.push(v.iter().sum());
    v.reverse();
    (v, extra.join("+"))
}

pub trait Shape {
    fn area(&self) -> f64;
    fn name(&self) -> String {
        format!("{NAME}-shape")
    }
}

pub struct Square(pub f64);

impl Shape for Square {
    fn area(&self) -> f64 {
        self.0 * self.0
    }
}

pub fn total(shapes: &[Box<dyn Shape>]) -> (f64, String) {
    (shapes.iter().map(|s| s.area()).sum(), shapes.iter().map(|s| s.name()).collect::<Vec<_>>().join(","))
}

/// Counts a drop, also one run while a panic unwinds through this crate.
pub struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn panic_here(what: &str) -> ! {
    let _guard = Guard;
    panic!("{NAME}: {what}")
}

/// Panics with a value of `Wide`, for the other crate to downcast.
pub fn panic_with_value(v: i128) -> ! {
    panic::panic_any(Wide { tag: 9, v, w: 1 })
}

/// Calls `f` with a frame of this crate, holding a `Guard`, between the caller and `f`.
#[inline(never)]
pub fn call<R>(f: impl FnOnce() -> R) -> R {
    let _guard = Guard;
    let r = f();
    std::hint::black_box(r)
}

/// Calls `f` through a `dyn FnMut`, which is not generic: the frame is this crate's own code.
#[inline(never)]
pub fn call_dyn(f: &mut dyn FnMut() -> u64) -> u64 {
    let _guard = Guard;
    f() + 1
}

pub fn catch<R>(f: impl FnOnce() -> R + UnwindSafe) -> Result<R, String> {
    panic::catch_unwind(f).map_err(message)
}

pub fn message(e: Box<dyn Any + Send>) -> String {
    if let Some(s) = e.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else {
        "a non-string payload".to_owned()
    }
}

pub fn resume(e: Box<dyn Any + Send>) -> ! {
    let _guard = Guard;
    panic::resume_unwind(e)
}

#[cfg(target_arch = "x86_64")]
pub mod simd {
    use std::arch::x86_64::{__m128, __m128i, __m256d, _mm_add_epi32, _mm_add_ps, _mm_mul_ps, _mm256_add_pd, _mm256_mul_pd};

    pub fn add(a: __m128, b: __m128) -> __m128 {
        // SAFETY: SSE is in x86_64's baseline.
        unsafe { _mm_mul_ps(_mm_add_ps(a, b), b) }
    }

    #[allow(improper_ctypes_definitions, reason = "a vector by value in the C ABI is what is checked")]
    pub extern "C" fn add_c(a: __m128i, b: __m128i) -> __m128i {
        // SAFETY: SSE2 is in x86_64's baseline.
        unsafe { _mm_add_epi32(a, b) }
    }

    /// # Safety
    /// The CPU has AVX.
    #[target_feature(enable = "avx")]
    pub unsafe fn add256(a: __m256d, b: __m256d) -> __m256d {
        _mm256_mul_pd(_mm256_add_pd(a, b), a)
    }
}
