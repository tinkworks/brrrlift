// Two statics that lldb.sh prints at the line ending in `// break`: a constant, and a counter that has changed by then.
// They are data, so the debug info has to name addresses in other sections than the code's.
static LIMIT: u32 = 4242;
static mut COUNT: u64 = 77;

fn main() {
    unsafe { COUNT += u64::from(LIMIT) };
    println!("{}", unsafe { *(&raw const COUNT) }); // break
}
