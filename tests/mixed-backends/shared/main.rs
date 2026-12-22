// The program both binaries build: `run-o0` at `opt-level = 0`, `run-o2` at 2. Prints one line per check, then `ok`.

include!("exercise.rs");

fn main() {
    let mut lines = exercise!(plain);
    lines.extend(exercise!(opt));
    lines.extend(opt::report());
    lines.push(format!("proc macros: {:?} {:?} {:?} {:?}", plain::PM_PLAIN, plain::PM_OPT, opt::PM_PLAIN, opt::PM_OPT));
    lines.push(format!("build scripts: {:?} {:?}", plain::BUILT, opt::BUILT));
    std::panic::set_hook(Box::new(|_| {}));
    let drops = || plain::DROPS.load(std::sync::atomic::Ordering::SeqCst) + opt::DROPS.load(std::sync::atomic::Ordering::SeqCst);
    let before = drops();
    let r = opt::catch(std::panic::AssertUnwindSafe(|| plain::call(|| opt::call(|| plain::panic_here("three frames")))));
    lines.push(format!("panic from plain through opt and plain, caught in opt: {r:?} drops {}", drops() - before));
    for line in lines {
        println!("{line}");
    }
    println!("ok");
}
