//! The other crate of `main.rs`'s check: panics cross from one crate to the other in both directions, and
//! `scripts/check-panics.sh` builds each crate with LLVM and with Cranelift.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;

/// What was dropped, in order.
pub static DROPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Notes its name in `DROPS` when it is dropped.
pub struct Noted(pub String);

impl Drop for Noted {
    fn drop(&mut self) {
        DROPS.lock().unwrap().push(self.0.clone());
    }
}

/// Calls `f` with a value to drop on the way out.
#[inline(never)]
pub fn through(name: &str, f: &mut dyn FnMut()) {
    let _noted = Noted(format!("dep:{name}"));
    f();
}

/// Catches what `f` panics with and panics with it again.
#[inline(never)]
pub fn catch_and_resume(f: &mut dyn FnMut()) {
    let _noted = Noted("dep:resume".into());
    if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
        DROPS.lock().unwrap().push("dep:caught".into());
        resume_unwind(payload);
    }
}

/// Generic, so the crate that calls it generates its code.
pub fn generic<T: std::fmt::Debug>(value: T) -> usize {
    let _noted = Noted(format!("dep:{value:?}"));
    panic!("generic {value:?}")
}
