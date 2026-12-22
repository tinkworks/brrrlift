// The build script of both libraries: it computes, catches a panic, and writes `BUILT` for its crate.
fn main() {
    let primes = (2u64..20_000)
        .filter(|n| (2..).take_while(|d| d * d <= *n).all(|d| n % d != 0))
        .fold(0u64, |a, p| a.wrapping_mul(31).wrapping_add(p));
    std::panic::set_hook(Box::new(|_| {}));
    let caught = std::panic::catch_unwind(|| panic!("in a build script")).is_err();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("built.rs");
    std::fs::write(out, format!("pub const BUILT: (u64, bool) = ({primes}, {caught});\n")).unwrap();
}
