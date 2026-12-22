//! A `no_std` crate that `scripts/check-panics.sh` builds with `panic = "abort"` as a program (`--cfg program`), as a
//! staticlib for `no-std.c` (`--cfg staticlib`), and as a library for `no-std-user.rs` (neither).
//!
//! With `--cfg core_code` it runs generic code of core, which was built to unwind and so has values to drop on the way
//! out of a panic. LLVM's programs that use it need a `rust_eh_personality` too, for core's own objects: `--cfg stub`
//! is the empty one that such programs define, here in the same object as a call that can unwind and so needs it.
#![no_std]
#![cfg_attr(program, no_main)]

use core::ffi::{CStr, c_char, c_int};

unsafe extern "C" {
    fn puts(line: *const c_char) -> c_int;
}

#[cfg(any(program, staticlib))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe extern "C" {
        fn _exit(code: c_int) -> !;
    }
    unsafe { _exit(9) }
}

#[cfg(stub)]
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

/// Prints its text when it is dropped.
pub struct Noted(pub &'static CStr);

impl Drop for Noted {
    fn drop(&mut self) {
        unsafe { puts(self.0.as_ptr()) };
    }
}

/// Calls `f` with a value to drop on the way out.
#[inline(never)]
pub fn through<R>(f: impl FnOnce() -> R) -> R {
    let _noted = Noted(c"no_std: through");
    f()
}

#[unsafe(no_mangle)]
pub extern "C" fn no_std_run(n: c_int) -> c_int {
    let _noted = Noted(c"no_std: run");
    #[cfg(stub)]
    if n == 99 {
        unsafe extern "C-unwind" {
            fn unwind_foreign();
        }
        unsafe { unwind_foreign() };
    }
    #[cfg(core_code)]
    let n = {
        let moved = Noted(c"no_std: moved");
        let more = Some(n).map(move |n| {
            let _moved = &moved;
            core::hint::black_box(n).wrapping_add(1)
        });
        through(|| (0..n).filter(|i| i % 2 == 0).fold(more.unwrap_or(0), c_int::wrapping_add))
    };
    n
}

#[cfg(program)]
#[unsafe(no_mangle)]
extern "C" fn main(argc: c_int, _argv: *const *const c_char) -> c_int {
    no_std_run(argc)
}
