//! A std program that uses `no-std.rs` as a library. Built to unwind, it catches a panic that passes through the library.
//! Built with `panic = "abort"`, it lets C code (`foreign.c`) unwind into it from an `extern "C-unwind"` function: the
//! values there are dropped, one of which lets C unwind again through a function pointer, then Rust stops the program, here
//! with exit code 7 from the panic hook.

#[cfg(panic = "abort")]
use no_std::Noted;
use no_std::{no_std_run, through};

#[cfg(panic = "abort")]
unsafe extern "C-unwind" {
    fn unwind_foreign();
}

/// Its drop lets C unwind too, through a function pointer.
#[cfg(panic = "abort")]
struct Again;

#[cfg(panic = "abort")]
impl Drop for Again {
    fn drop(&mut self) {
        let _noted = Noted(c"dropped in the second unwind");
        let pointer: unsafe extern "C-unwind" fn() = std::hint::black_box(unwind_foreign);
        unsafe { pointer() };
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        println!("hook: {info}");
        if cfg!(panic = "abort") {
            std::process::exit(7);
        }
    }));
    println!("run: {}", no_std_run(5));
    #[cfg(panic = "unwind")]
    println!("caught: {}", std::panic::catch_unwind(|| through(|| panic!("passes"))).is_err());
    #[cfg(panic = "abort")]
    {
        println!("through: {}", through(|| 3));
        let _again = Again;
        let _noted = Noted(c"dropped before the stop");
        unsafe { unwind_foreign() };
        println!("not reached");
    }
}
