//! Panics, caught in every way tests catch them. Prints what was caught and what was dropped, in order, so that
//! `scripts/check-panics.sh` can compare a program built by the backend with one built by LLVM. With the argument
//! `uncaught` it panics and catches nothing, for `panic = "abort"`.

use std::any::Any;
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, resume_unwind};
use std::sync::{Mutex, Once};

use dep::{DROPS, Noted};

fn text(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else if let Some(n) = payload.downcast_ref::<u64>() {
        format!("u64 {n}")
    } else {
        "another type".to_owned()
    }
}

/// Runs `f` and prints how it ended and what it dropped.
fn case<T>(name: &str, f: impl FnOnce() -> T) {
    let ended = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(_) => "returned".to_owned(),
        Err(payload) => format!("caught {:?}", text(&*payload)),
    };
    println!("{name}: {ended}; dropped {:?}", std::mem::take(&mut *DROPS.lock().unwrap()));
}

fn noted(name: impl Into<String>) -> Noted {
    Noted(name.into())
}

#[inline(never)]
fn deep(depth: u32) -> u32 {
    let _noted = (depth % 500 == 0).then(|| noted(format!("depth {depth}")));
    if depth == 0 {
        panic!("bottom");
    }
    black_box(deep(depth - 1)) + 1
}

/// One function with many landing pads: a panic at step `at` drops exactly the values made before it.
#[inline(never)]
fn steps(at: u32) -> u32 {
    let step = |n: u32| if n == at { panic!("step {n}") } else { noted(format!("s{n}")) };
    let _a = step(1);
    let _b = step(2);
    {
        let _c = step(3);
        let _d = step(4);
    }
    let v = vec![step(5), step(6)];
    let moved = step(7);
    drop(v);
    let _e = (step(8), moved);
    for n in 9..12 {
        let _f = step(n);
    }
    at
}

struct PanicsInDrop;

impl Drop for PanicsInDrop {
    fn drop(&mut self) {
        let _noted = noted("inside drop");
        panic!("drop");
    }
}

extern "C-unwind" fn c_unwind(n: u32) {
    let _noted = noted("c-unwind");
    assert!(n != 7, "through C-unwind");
}

/// 512 instances of a function that catches and drops, all in this crate: a Mach-O symbol can name 255 sections.
mod many {
    use super::{black_box, catch_unwind, noted};

    /// A number as a type: `()` is 0, and each pair adds a binary digit.
    trait Number {
        const N: usize;
    }

    impl Number for () {
        const N: usize = 0;
    }

    impl<T: Number> Number for (T, [u8; 0]) {
        const N: usize = T::N * 2;
    }

    impl<T: Number> Number for (T, [u8; 1]) {
        const N: usize = T::N * 2 + 1;
    }

    #[inline(never)]
    fn one<T: Number>(at: usize) -> usize {
        let _noted = (T::N == at).then(|| noted(format!("many {at}")));
        usize::from(catch_unwind(|| assert!(black_box(T::N) != at)).is_err())
    }

    /// Adds up `one` for every number of as many digits as there are tokens.
    macro_rules! each {
        ($at:expr, $n:ty;) => { one::<$n>($at) };
        ($at:expr, $n:ty; $digit:tt $($more:tt)*) => {
            each!($at, ($n, [u8; 0]); $($more)*) + each!($at, ($n, [u8; 1]); $($more)*)
        };
    }

    pub fn caught(at: usize) -> usize {
        each!(at, (); 1 2 3 4 5 6 7 8 9)
    }
}

#[inline(never)]
fn backtrace_inner() -> String {
    black_box(std::backtrace::Backtrace::force_capture().to_string())
}

#[inline(never)]
fn backtrace_outer() -> String {
    black_box(backtrace_inner())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    if std::env::args().nth(1).as_deref() == Some("uncaught") {
        let caught = catch_unwind(|| {
            let _noted = noted("never dropped under panic=abort");
            panic!("uncaught")
        });
        println!("caught {}", caught.is_err());
        return;
    }

    case("no panic", || noted("a"));
    case("plain", || {
        let _a = noted("a");
        let _b = noted("b");
        panic!("plain {}", black_box(1))
    });
    case("nested", || {
        let _outer = noted("outer");
        let inner = catch_unwind(|| {
            let _inner = noted("inner");
            let innermost = catch_unwind(|| panic!("innermost"));
            assert!(innermost.is_ok(), "inner after {}", text(&*innermost.unwrap_err()));
        });
        panic!("outer after {}", text(&*inner.unwrap_err()))
    });
    case("5000 frames", || deep(5000));
    for at in 1..=12 {
        case(&format!("landing pad {at}"), || steps(at));
    }
    case("resume_unwind", || {
        let payload = catch_unwind(|| panic_any(42_u64)).unwrap_err();
        let _a = noted("a");
        resume_unwind(payload)
    });
    case("a drop that panics", || {
        let _after = noted("after");
        let _panics = PanicsInDrop;
        let _before = noted("before");
    });
    case("C-unwind", || {
        let f: extern "C-unwind" fn(u32) = black_box(c_unwind);
        f(1);
        f(7);
    });

    case("dep calls back", || dep::through("a", &mut || dep::through("b", &mut || panic!("in main"))));
    case("dep catches and resumes", || dep::catch_and_resume(&mut || dep::through("c", &mut || panic!("resumed"))));
    case("dep's generic", || dep::generic(("x", 1)));

    case("Vec::sort_by", || {
        let mut v: Vec<u32> = (0..100).rev().collect();
        v.sort_by(|a, b| if *a == 50 { panic!("compare") } else { a.cmp(b) });
    });
    case("Vec::retain", || {
        let mut v: Vec<Noted> = (0..4).map(|n| noted(format!("r{n}"))).collect();
        v.retain(|n| if n.0 == "r2" { panic!("retain") } else { n.0 != "r0" });
    });
    case("collect", || (0..5).map(|n| if n == 3 { panic!("map") } else { noted(format!("i{n}")) }).collect::<Vec<_>>());
    case("Once", || {
        let once = Once::new();
        let first = catch_unwind(AssertUnwindSafe(|| once.call_once(|| panic!("once"))));
        assert!(first.is_err() && !once.is_completed());
        once.call_once_force(|state| panic!("again, poisoned: {}", state.is_poisoned()));
    });
    case("thread join", || {
        let joined = std::thread::spawn(|| {
            let _t = noted("thread");
            panic!("in a thread")
        })
        .join();
        panic!("joined: {}", text(&*joined.unwrap_err()))
    });
    case("thread scope", || std::thread::scope(|s| s.spawn(|| panic!("scoped")).join().map_err(|p| resume_unwind(p))));
    case("poison", || {
        let lock = Mutex::new(0);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _guard = lock.lock().unwrap();
            panic!("held")
        }));
        assert!(!lock.is_poisoned(), "poisoned");
    });
    case("again and again", || {
        let caught = (0..2000).filter(|n| catch_unwind(|| assert!(black_box(n % 2) == 0)).is_err()).count();
        panic!("{caught} of 2000")
    });
    case("many functions", || assert!(many::caught(300) == 1 && many::caught(511) == 1 && many::caught(512) == 0));

    let backtrace = backtrace_outer();
    let at = |name: &str| backtrace.find(name).unwrap_or_else(|| panic!("no {name} in the backtrace:\n{backtrace}"));
    assert!(at("backtrace_inner") < at("backtrace_outer") && at("backtrace_outer") < at("main::main"), "{backtrace}");
    println!("backtrace: names the functions, inner to outer");
}
