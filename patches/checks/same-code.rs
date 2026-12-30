//! Functions whose code patch 0008 could change: each keeps an `i128` or `u128` in a variable, computed by one operation,
//! and uses it in another. same-code.sh compares their code with full debug info and without variables.

#![no_std]
#![allow(unused_variables, reason = "every function has the same parameters")]
#![allow(arithmetic_overflow, reason = "`0 - 7`: overflow checks are off")]

/// A function for each operation on the variable, all with the same first one.
macro_rules! uses {
    ($int:ty, $x:ident, $y:ident, $small:ident, $made:expr) => {
        pub fn not($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = !m; r }
        pub fn neg($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = 0 - m; r }
        pub fn and_right($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y & m; r }
        pub fn and_left($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = m & $y; r }
        pub fn or_right($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y | m; r }
        pub fn or_left($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = m | $y; r }
        pub fn xor_right($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y ^ m; r }
        pub fn xor_left($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = m ^ $y; r }
        pub fn both($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let n = !$y; let r = m & n; r }
        pub fn twice($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y & m; let s = r + m; s }
        pub fn branches($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = if $small == 0 { $y | m } else { m }; r }
        pub fn add($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y + m; r }
        pub fn sub($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y - m; r }
        pub fn mul($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = $y * m; r }
        pub fn mul_small($x: $int, $y: $int, $small: u64) -> $int {
            let m: $int = $made; let n = $small as $int; let r = n * m; r
        }
        pub fn shl($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = m << $small; r }
        pub fn shr($x: $int, $y: $int, $small: u64) -> $int { let m: $int = $made; let r = m >> 64; r }
        pub fn low($x: $int, $y: $int, $small: u64) -> u64 { let m: $int = $made; let r = m as u64; r }
        pub fn high($x: $int, $y: $int, $small: u64) -> u64 { let m: $int = $made; let r = (m >> 64) as u64; r }
        pub fn less($x: $int, $y: $int, $small: u64) -> bool { let m: $int = $made; let r = m < $y; r }
        pub fn zero($x: $int, $y: $int, $small: u64) -> bool { let m: $int = $made; let r = m == 0; r }
        pub fn stored($x: $int, $y: $int, $small: u64, to: &mut $int) { let m: $int = $made; *to = m; }
    };
}

/// A module for each first operation, of either type.
macro_rules! made_by {
    ($($name:ident: |$x:ident, $y:ident, $small:ident| $made:expr;)*) => {
        pub mod unsigned { $(pub mod $name { uses!(u128, $x, $y, $small, $made); })* }
        pub mod signed { $(pub mod $name { uses!(i128, $x, $y, $small, $made); })* }
    };
}

made_by! {
    argument: |x, y, small| x;
    complement: |x, y, small| !x;
    negated: |x, y, small| 0 - x;
    and: |x, y, small| x & y;
    or: |x, y, small| x | y;
    xor: |x, y, small| x ^ y;
    sum: |x, y, small| x + y;
    difference: |x, y, small| x - y;
    product: |x, y, small| x * y;
    extended: |x, y, small| small as _;
    sign_extended: |x, y, small| small as i64 as _;
    shifted_left: |x, y, small| x << 3;
    shifted_right: |x, y, small| x >> 64;
    constant: |x, y, small| 7;
}
