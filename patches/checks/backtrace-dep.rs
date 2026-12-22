// The dependency of backtrace.rs, built as its own crate: generic functions whose frames a backtrace must name with
// this file and line. A line ending in `// frame` is one a backtrace.rs backtrace passes through.
pub fn apply<T, F: Fn(T) -> T>(f: F, x: T) -> T {
    f(x) // frame
}

pub struct Holder<T>(pub T);

impl<T: Copy> Holder<T> {
    pub fn with<R>(&self, f: impl FnOnce(T) -> R) -> R {
        f(self.0) // frame
    }
}
