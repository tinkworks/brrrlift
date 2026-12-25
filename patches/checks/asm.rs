// Runs each kind of inline assembly Rust has on stable, on x86_64 and aarch64, and prints one line per case with
// its result; each case also asserts the value it must give, so a build where both back ends are wrong fails too.
// The cases: inputs and outputs (`in`, `out`, `inout`, `inlateout`, `lateout`, fixed registers), a scratch register
// (`out(reg) _`), `clobber_abi("C")` around asm that zeroes every caller-saved register, `options(pure, nomem,
// nostack, preserves_flags, readonly, att_syntax)` (aarch64 has no AT&T syntax), a `const` operand, `sym` operands
// naming a private function, a generic one and a static, `label` blocks (asm goto: one and two, with
// `noreturn`, with callee-saved registers overwritten), `global_asm!` and a naked function. One more is behind a cfg,
// because it doesn't build on the Cranelift backend: `--cfg asm_global_sym` (a `sym` operand of `global_asm!` naming a
// function only its own codegen unit uses, which the backend doesn't export). `--cfg asm_label_output` adds a `label`
// block with an output, which rustc has as an unstable feature only. Backends runs it with asm.sh.
#![allow(clippy::all)]
#![cfg_attr(asm_label_output, feature(asm_goto_with_outputs))]
use std::arch::{asm, global_asm, naked_asm};

static mut COUNTER: u64 = 0;

extern "C" fn bump(by: u64) -> u64 {
    unsafe {
        COUNTER += by;
        COUNTER
    }
}

extern "C" fn plus_size<T>(x: u64) -> u64 {
    x + std::mem::size_of::<T>() as u64
}

// Named by nothing but `global_asm!`.
#[cfg(asm_global_sym)]
extern "C" fn plus_two(x: u64) -> u64 {
    x + 2
}

const SHIFT: u32 = 3;

#[cfg(target_arch = "x86_64")]
mod arch {
    #[allow(unused_imports)]
    use super::*;

    global_asm!(".globl brrrlift_asm_triple", "brrrlift_asm_triple:", "lea rax, [rdi + rdi*2]", "ret");
    extern "C" {
        pub fn brrrlift_asm_triple(x: u64) -> u64;
    }

    #[cfg(asm_global_sym)]
    global_asm!(".globl brrrlift_asm_global_sym", "brrrlift_asm_global_sym:", "jmp {f}", f = sym plus_two);
    #[cfg(asm_global_sym)]
    extern "C" {
        pub fn brrrlift_asm_global_sym(x: u64) -> u64;
    }

    #[unsafe(naked)]
    pub extern "C" fn naked_add(a: u64, b: u64) -> u64 {
        naked_asm!("lea rax, [rdi + rsi]", "ret")
    }

    pub fn add(a: u64, b: u64) -> u64 {
        let r: u64;
        unsafe { asm!("lea {r}, [{a} + {b}]", a = in(reg) a, b = in(reg) b, r = out(reg) r, options(pure, nomem, nostack)) };
        r
    }

    pub fn inout(mut x: u64) -> u64 {
        unsafe { asm!("add {0}, 5", inout(reg) x, options(nomem, nostack)) };
        x
    }

    pub fn inlateout(mut x: u64, y: u64) -> u64 {
        unsafe { asm!("imul {0}, {1}", inlateout(reg) x, in(reg) y, options(pure, nomem, nostack)) };
        x
    }

    // Two outputs in fixed registers: `div` divides rdx:rax, the quotient in rax and the remainder in rdx.
    pub fn divmod(n: u64, d: u64) -> (u64, u64) {
        let (q, r): (u64, u64);
        unsafe {
            asm!("div {d}", d = in(reg) d, inlateout("rax") n => q, inlateout("rdx") 0u64 => r, options(pure, nomem, nostack))
        };
        (q, r)
    }

    // A scratch register and a `const` operand; nothing here changes the flags.
    pub fn scratch(x: u64) -> u64 {
        let r: u64;
        unsafe {
            asm!(
                "mov {t}, {x}",
                "shl {t}, {s}",
                "mov {r}, {t}",
                x = in(reg) x, t = out(reg) _, r = lateout(reg) r, s = const SHIFT,
                options(pure, nomem, nostack, preserves_flags),
            )
        };
        r
    }

    pub fn att(x: u32) -> u32 {
        let r: u32;
        unsafe { asm!("movl {1:e}, {0:e}", "addl $7, {0:e}", out(reg) r, in(reg) x, options(att_syntax, pure, nomem, nostack)) };
        r
    }

    // A load through a pointer operand, with `readonly`.
    pub fn load(p: &u64) -> u64 {
        let r: u64;
        unsafe { asm!("mov {r}, qword ptr [{p}]", p = in(reg) p, r = out(reg) r, options(readonly, nostack, preserves_flags)) };
        r
    }

    // Zeroes every register the C ABI lets a call change: the values live across it must survive.
    pub fn clobber_c() {
        unsafe {
            asm!(
                "xor eax, eax", "xor ecx, ecx", "xor edx, edx", "xor esi, esi", "xor edi, edi",
                "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
                "xorps xmm0, xmm0", "xorps xmm1, xmm1", "xorps xmm2, xmm2", "xorps xmm3, xmm3",
                "xorps xmm4, xmm4", "xorps xmm5, xmm5", "xorps xmm6, xmm6", "xorps xmm7, xmm7",
                "xorps xmm8, xmm8", "xorps xmm9, xmm9", "xorps xmm10, xmm10", "xorps xmm11, xmm11",
                "xorps xmm12, xmm12", "xorps xmm13, xmm13", "xorps xmm14, xmm14", "xorps xmm15, xmm15",
                clobber_abi("C"),
                options(nostack),
            )
        }
    }

    // A call from asm through a `sym` operand.
    pub fn call_sym(by: u64) -> u64 {
        let r: u64;
        unsafe { asm!("call {f}", f = sym bump, in("rdi") by, lateout("rax") r, clobber_abi("C")) };
        r
    }

    // The same, naming a function generic in the caller's own type parameter.
    pub fn call_sym_generic<T>(x: u64) -> u64 {
        let r: u64;
        unsafe { asm!("call {f}", f = sym plus_size::<T>, in("rdi") x, lateout("rax") r, clobber_abi("C")) };
        r
    }

    // A `sym` operand naming a static, read with `readonly`.
    pub fn read_static() -> u64 {
        let r: u64;
        unsafe { asm!("mov {r}, qword ptr [rip + {s}]", s = sym COUNTER, r = out(reg) r, options(readonly, nostack, preserves_flags)) };
        r
    }

    // asm goto: jumps to the label block when x is zero.
    pub fn is_zero(x: u64) -> bool {
        unsafe { asm!("test {0}, {0}", "jz {1}", in(reg) x, label { return true; }, options(nomem, nostack)) };
        false
    }

    // Two label blocks and the way past them, with an output that each of the three reads.
    #[cfg(asm_label_output)]
    pub fn label_compare(a: u64, b: u64) -> (i32, u64) {
        let diff: u64;
        let mut order = 0;
        unsafe {
            asm!(
                "mov {d}, {a}", "sub {d}, {b}", "jb {less}", "ja {more}",
                a = in(reg) a, b = in(reg) b, d = out(reg) diff,
                less = label { order = -1; }, more = label { order = 1; },
                options(nomem, nostack),
            );
        }
        (order, diff)
    }

    // `noreturn`: only the label blocks go on.
    pub fn label_noreturn(x: u64) -> u64 {
        unsafe {
            asm!(
                "test {x}, {x}", "jz {zero}", "jmp {other}",
                x = in(reg) x, zero = label { return 10; }, other = label { return 20; },
                options(noreturn, nomem, nostack),
            )
        }
    }

    // Overwrites the registers a callee must save, then jumps: the caller's values in them must survive.
    pub fn label_clobber(x: u64) -> bool {
        unsafe {
            asm!(
                "xor r12d, r12d", "xor r13d, r13d", "xor r14d, r14d", "xor r15d, r15d", "test rdi, rdi", "jnz {l}",
                in("rdi") x, l = label { return true; },
                out("r12") _, out("r13") _, out("r14") _, out("r15") _,
                options(nomem, nostack),
            )
        };
        false
    }

    pub fn label_att(x: u32) -> bool {
        unsafe { asm!("testl {0:e}, {0:e}", "jz {1}", in(reg) x, label { return true; }, options(att_syntax, nomem, nostack)) };
        false
    }
}

#[cfg(target_arch = "aarch64")]
mod arch {
    #[allow(unused_imports)]
    use super::*;

    // Mach-O prefixes C symbols with an underscore; ELF doesn't.
    #[cfg(target_vendor = "apple")]
    global_asm!(".globl _brrrlift_asm_triple", ".p2align 2", "_brrrlift_asm_triple:", "add x0, x0, x0, lsl #1", "ret");
    #[cfg(not(target_vendor = "apple"))]
    global_asm!(".globl brrrlift_asm_triple", ".p2align 2", "brrrlift_asm_triple:", "add x0, x0, x0, lsl #1", "ret");
    extern "C" {
        pub fn brrrlift_asm_triple(x: u64) -> u64;
    }

    #[cfg(all(asm_global_sym, target_vendor = "apple"))]
    global_asm!(".globl _brrrlift_asm_global_sym", ".p2align 2", "_brrrlift_asm_global_sym:", "b {f}", f = sym plus_two);
    #[cfg(all(asm_global_sym, not(target_vendor = "apple")))]
    global_asm!(".globl brrrlift_asm_global_sym", ".p2align 2", "brrrlift_asm_global_sym:", "b {f}", f = sym plus_two);
    #[cfg(asm_global_sym)]
    extern "C" {
        pub fn brrrlift_asm_global_sym(x: u64) -> u64;
    }

    #[unsafe(naked)]
    pub extern "C" fn naked_add(a: u64, b: u64) -> u64 {
        naked_asm!("add x0, x0, x1", "ret")
    }

    pub fn add(a: u64, b: u64) -> u64 {
        let r: u64;
        unsafe { asm!("add {r}, {a}, {b}", a = in(reg) a, b = in(reg) b, r = out(reg) r, options(pure, nomem, nostack)) };
        r
    }

    pub fn inout(mut x: u64) -> u64 {
        unsafe { asm!("add {0}, {0}, #5", inout(reg) x, options(nomem, nostack)) };
        x
    }

    pub fn inlateout(mut x: u64, y: u64) -> u64 {
        unsafe { asm!("mul {0}, {0}, {1}", inlateout(reg) x, in(reg) y, options(pure, nomem, nostack)) };
        x
    }

    // Two outputs in fixed registers.
    pub fn divmod(n: u64, d: u64) -> (u64, u64) {
        let (q, r): (u64, u64);
        unsafe {
            asm!(
                "udiv x9, x0, x1",
                "msub x10, x9, x1, x0",
                in("x0") n, in("x1") d, out("x9") q, out("x10") r,
                options(pure, nomem, nostack),
            )
        };
        (q, r)
    }

    // A scratch register and a `const` operand; nothing here changes the flags.
    pub fn scratch(x: u64) -> u64 {
        let r: u64;
        unsafe {
            asm!(
                "mov {t}, {x}",
                "lsl {t}, {t}, #{s}",
                "mov {r}, {t}",
                x = in(reg) x, t = out(reg) _, r = lateout(reg) r, s = const SHIFT,
                options(pure, nomem, nostack, preserves_flags),
            )
        };
        r
    }

    // aarch64 has no AT&T syntax: the same sum through 32-bit register operands.
    pub fn att(x: u32) -> u32 {
        let r: u32;
        unsafe { asm!("add {0:w}, {1:w}, #7", out(reg) r, in(reg) x, options(pure, nomem, nostack)) };
        r
    }

    // A load through a pointer operand, with `readonly`.
    pub fn load(p: &u64) -> u64 {
        let r: u64;
        unsafe { asm!("ldr {r}, [{p}]", p = in(reg) p, r = out(reg) r, options(readonly, nostack, preserves_flags)) };
        r
    }

    // Zeroes every register the C ABI lets a call change (x18 is the platform's, left alone): the values live
    // across it must survive.
    pub fn clobber_c() {
        unsafe {
            asm!(
                "mov x0, #0", "mov x1, #0", "mov x2, #0", "mov x3, #0", "mov x4, #0", "mov x5, #0",
                "mov x6, #0", "mov x7, #0", "mov x8, #0", "mov x9, #0", "mov x10, #0", "mov x11, #0",
                "mov x12, #0", "mov x13, #0", "mov x14, #0", "mov x15, #0", "mov x16, #0", "mov x17, #0",
                "movi v0.2d, #0", "movi v1.2d, #0", "movi v2.2d, #0", "movi v3.2d, #0",
                "movi v4.2d, #0", "movi v5.2d, #0", "movi v6.2d, #0", "movi v7.2d, #0",
                "movi v16.2d, #0", "movi v17.2d, #0", "movi v18.2d, #0", "movi v19.2d, #0",
                "movi v20.2d, #0", "movi v21.2d, #0", "movi v22.2d, #0", "movi v23.2d, #0",
                "movi v24.2d, #0", "movi v25.2d, #0", "movi v26.2d, #0", "movi v27.2d, #0",
                "movi v28.2d, #0", "movi v29.2d, #0", "movi v30.2d, #0", "movi v31.2d, #0",
                clobber_abi("C"),
                options(nostack),
            )
        }
    }

    pub fn call_sym(by: u64) -> u64 {
        let r: u64;
        unsafe { asm!("bl {f}", f = sym bump, inlateout("x0") by => r, clobber_abi("C")) };
        r
    }

    pub fn call_sym_generic<T>(x: u64) -> u64 {
        let r: u64;
        unsafe { asm!("bl {f}", f = sym plus_size::<T>, inlateout("x0") x => r, clobber_abi("C")) };
        r
    }

    pub fn read_static() -> u64 {
        let r: u64;
        #[cfg(target_vendor = "apple")]
        unsafe {
            asm!("adrp {r}, {s}@PAGE", "ldr {r}, [{r}, {s}@PAGEOFF]", s = sym COUNTER, r = out(reg) r, options(readonly, nostack, preserves_flags))
        };
        #[cfg(not(target_vendor = "apple"))]
        unsafe {
            asm!("adrp {r}, {s}", "ldr {r}, [{r}, :lo12:{s}]", s = sym COUNTER, r = out(reg) r, options(readonly, nostack, preserves_flags))
        };
        r
    }

    pub fn is_zero(x: u64) -> bool {
        unsafe { asm!("cbz {0}, {1}", in(reg) x, label { return true; }, options(nomem, nostack)) };
        false
    }

    #[cfg(asm_label_output)]
    pub fn label_compare(a: u64, b: u64) -> (i32, u64) {
        let diff: u64;
        let mut order = 0;
        unsafe {
            asm!(
                "subs {d}, {a}, {b}", "b.lo {less}", "b.hi {more}",
                a = in(reg) a, b = in(reg) b, d = out(reg) diff,
                less = label { order = -1; }, more = label { order = 1; },
                options(nomem, nostack),
            );
        }
        (order, diff)
    }

    pub fn label_noreturn(x: u64) -> u64 {
        unsafe {
            asm!(
                "cbz {x}, {zero}", "b {other}",
                x = in(reg) x, zero = label { return 10; }, other = label { return 20; },
                options(noreturn, nomem, nostack),
            )
        }
    }

    pub fn label_clobber(x: u64) -> bool {
        unsafe {
            asm!(
                "mov x20, #0", "mov x21, #0", "mov x22, #0", "mov x23, #0", "mov x24, #0",
                "mov x25, #0", "mov x26, #0", "mov x27, #0", "mov x28, #0", "cbnz x0, {l}",
                in("x0") x, l = label { return true; },
                out("x20") _, out("x21") _, out("x22") _, out("x23") _, out("x24") _,
                out("x25") _, out("x26") _, out("x27") _, out("x28") _,
                options(nomem, nostack),
            )
        };
        false
    }

    // aarch64 has no AT&T syntax: the same test on a 32-bit register operand.
    pub fn label_att(x: u32) -> bool {
        unsafe { asm!("cbz {0:w}, {1}", in(reg) x, label { return true; }, options(nomem, nostack)) };
        false
    }
}

use arch::*;
use std::hint::black_box as bb;

fn check<T: PartialEq + std::fmt::Debug>(name: &str, got: T, want: T) {
    println!("{name} {got:?}");
    assert_eq!(got, want, "{name}");
}

fn main() {
    check("add", add(bb(40), bb(2)), 42);
    check("inout", inout(bb(37)), 42);
    check("inlateout", inlateout(bb(6), bb(7)), 42);
    check("divmod", divmod(bb(100), bb(7)), (14, 2));
    check("scratch+const", scratch(bb(5)), 40);
    check("att", att(bb(35)), 42);
    check("readonly", load(bb(&42)), 42);
    check("global_asm", unsafe { brrrlift_asm_triple(bb(14)) }, 42);
    check("naked", naked_add(bb(40), bb(2)), 42);
    // More values live across the clobber than there are callee-saved registers, integers and floats.
    let ints: [u64; 12] = std::array::from_fn(|i| bb(i as u64 * 3 + 1));
    let (i0, i1, i2, i3, i4, i5, i6, i7, i8, i9, i10, i11) =
        (ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], ints[6], ints[7], ints[8], ints[9], ints[10], ints[11]);
    let floats: [f64; 10] = std::array::from_fn(|i| bb(i as f64 + 0.5));
    let (f0, f1, f2, f3, f4, f5, f6, f7, f8, f9) =
        (floats[0], floats[1], floats[2], floats[3], floats[4], floats[5], floats[6], floats[7], floats[8], floats[9]);
    clobber_c();
    check("clobber_abi-ints", i0 + i1 + i2 + i3 + i4 + i5 + i6 + i7 + i8 + i9 + i10 + i11, 210);
    check("clobber_abi-floats", f0 + f1 + f2 + f3 + f4 + f5 + f6 + f7 + f8 + f9, 50.0);
    check("sym-fn", call_sym(bb(40)), 40);
    check("sym-fn-again", call_sym(bb(2)), 42);
    check("sym-static", read_static(), 42);
    check("sym-generic-u8", call_sym_generic::<u8>(bb(41)), 42);
    check("sym-generic-u64", call_sym_generic::<u64>(bb(34)), 42);
    #[cfg(asm_global_sym)]
    check("global-sym", unsafe { brrrlift_asm_global_sym(bb(40)) }, 42);
    check("label-taken", is_zero(bb(0)), true);
    check("label-not-taken", is_zero(bb(1)), false);
    #[cfg(asm_label_output)]
    check("label-output-less", label_compare(bb(40), bb(42)), (-1, 2u64.wrapping_neg()));
    #[cfg(asm_label_output)]
    check("label-output-more", label_compare(bb(42), bb(40)), (1, 2));
    #[cfg(asm_label_output)]
    check("label-output-past", label_compare(bb(42), bb(42)), (0, 0));
    check("label-noreturn-first", label_noreturn(bb(0)), 10);
    check("label-noreturn-second", label_noreturn(bb(1)), 20);
    check("label-att", (label_att(bb(0)), label_att(bb(1))), (true, false));
    // As many values live across the asm as above, on the way through the label and past it.
    let ints: [u64; 12] = std::array::from_fn(|i| bb(i as u64 * 3 + 1));
    let (i0, i1, i2, i3, i4, i5, i6, i7, i8, i9, i10, i11) =
        (ints[0], ints[1], ints[2], ints[3], ints[4], ints[5], ints[6], ints[7], ints[8], ints[9], ints[10], ints[11]);
    let taken = (label_clobber(bb(1)), label_clobber(bb(0)));
    check("label-clobber", taken, (true, false));
    check("label-clobber-ints", i0 + i1 + i2 + i3 + i4 + i5 + i6 + i7 + i8 + i9 + i10 + i11, 210);
}
