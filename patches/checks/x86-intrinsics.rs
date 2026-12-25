// Calls each x86 intrinsic patches/0001, 0002, 0007 and 0011 add or change, on edge and pseudo-random inputs, and prints every lane
// of every result as bits: built with LLVM and with the Cranelift backend, the two outputs must be identical. `min` and
// `max` also get NaN in either operand and in both, and +0 and -0 in both orders, where x86 returns the second
// operand; every form of them is also asserted equal to the instruction itself, run through `asm!`, and so are
// `__rdtscp` and `_mm_minpos_epu16`. `rcp` and `rsqrt` assert their error bound on normal inputs instead: the hardware's approximation is not
// the exact value. The 256- and 512-bit `clmulepi64` (0001) are asserted equal to a carry-less multiply in software, each
// on a CPU that has it, and so the AVX-512 and FP16 `min` and `max` (0011) to their instruction; on another, stderr says that
// it wasn't checked. Without the patches the Cranelift build aborts, naming the first intrinsic it lacks. Exits 2 on a
// host without AVX2 and F16C, where nothing is checked.
// Backends runs it: `rustc --edition 2021 -O x86-intrinsics.rs`, then the same with `-Zcodegen-backend=<backend>`.
#![allow(clippy::all)]
use std::arch::x86_64::*;

#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn bits128(v: __m128) -> String {
    let mut o = [0u32; 4];
    _mm_storeu_ps(o.as_mut_ptr() as *mut f32, v);
    o.map(|b| format!("{b:08x}")).join(" ")
}

#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn bits256(v: __m256) -> String {
    let mut o = [0u32; 8];
    _mm256_storeu_ps(o.as_mut_ptr() as *mut f32, v);
    o.map(|b| format!("{b:08x}")).join(" ")
}

// min and max on every pair of these, each pair in its own lane. Two NaNs with different payloads (and a negative
// one) show which operand came back.
#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn min_max_edges() {
    let special: [u32; 9] = [
        0x7fc0_0001, // NaN
        0xffc0_0002, // -NaN
        0x7fa0_0003, // signaling NaN
        0x0000_0000, // +0
        0x8000_0000, // -0
        0x3f80_0000, // 1
        0xbf80_0000, // -1
        0x7f80_0000, // inf
        0xff80_0000, // -inf
    ];
    let mut a = Vec::new();
    let mut b = Vec::new();
    for &x in &special {
        for &y in &special {
            a.push(f32::from_bits(x));
            b.push(f32::from_bits(y));
        }
    }
    // 81 pairs; pad to a multiple of 8 lanes.
    while a.len() % 8 != 0 {
        a.push(0.0);
        b.push(-0.0);
    }
    let (a, b) = (std::hint::black_box(a), std::hint::black_box(b));
    for i in (0..a.len()).step_by(8) {
        let (va, vb) = (_mm256_loadu_ps(a[i..].as_ptr()), _mm256_loadu_ps(b[i..].as_ptr()));
        println!("min256 {}", bits256(_mm256_min_ps(va, vb)));
        println!("max256 {}", bits256(_mm256_max_ps(va, vb)));
    }
    for i in (0..a.len()).step_by(4) {
        let (va, vb) = (_mm_loadu_ps(a[i..].as_ptr()), _mm_loadu_ps(b[i..].as_ptr()));
        println!("min128 {}", bits128(_mm_min_ps(va, vb)));
        println!("max128 {}", bits128(_mm_max_ps(va, vb)));
    }
}

// The bytes of an `__m128`, `__m128d`, `__m256` or `__m256d`.
unsafe fn bytes<T: Copy>(v: T) -> [u8; 32] {
    let mut o = [0u8; 32];
    std::ptr::copy_nonoverlapping(&v as *const T as *const u8, o.as_mut_ptr(), std::mem::size_of::<T>());
    o
}

// The intrinsic `$f` and the instruction `$insn` on the same operands: every bit of every lane must agree, the lanes
// the scalar forms pass through from `a` included. Prints the result when `$print`, for the LLVM comparison. The
// operands go to `$insn` through memory, in `$w`0 and `$w`1: Cranelift takes no 256-bit value in an `asm!` register.
macro_rules! against_insn {
    ($print:expr, $ty:ty, $f:ident, $insn:literal, $w:literal, $a:expr, $b:expr) => {{
        let (a, b): ($ty, $ty) = ($a, $b);
        let got = $f(a, b);
        let mut want = a;
        std::arch::asm!(
            concat!("vmovups ", $w, "0, [{a}]\nvmovups ", $w, "1, [{b}]\n", $insn, "\nvmovups [{o}], ", $w, "0"),
            a = in(reg) &a,
            b = in(reg) &b,
            o = in(reg) &mut want,
            out("ymm0") _,
            out("ymm1") _,
            options(nostack),
        );
        let size = std::mem::size_of::<$ty>();
        let (got, want) = (&bytes(got)[..size], &bytes(want)[..size]);
        let hex = |v: &[u8]| v.iter().rev().map(|b| format!("{b:02x}")).collect::<String>();
        assert!(
            got == want,
            "{}({}, {}) = {}, the instruction gives {}",
            stringify!($f),
            hex(&bytes(a)[..size]),
            hex(&bytes(b)[..size]),
            hex(got),
            hex(want)
        );
        if $print {
            println!("{} {}", stringify!($f), hex(got));
        }
    }};
}

// Every `min` and `max` form against the instruction itself (through `asm!`), on pairs of special values (every
// pair for the 256-bit and scalar forms, the low half of each step for the 128-bit packed ones) and on pseudo-random
// bits. x86 returns the second operand when either is NaN (quiet or signaling, any payload) and when both are zero, of
// either sign; Rust's `f64::min` doesn't, so a lowering through it or Cranelift's `fmin` fails here.
#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn min_max_against_insn(next: &mut dyn FnMut() -> u64) {
    let (special64, special32) = (SPECIAL_F64, SPECIAL_F32);
    // Each pair of specials, then random bits, then random bits against specials, four f64 or eight f32 lanes a step.
    let mut pairs64: Vec<(u64, u64)> = special64.iter().flat_map(|&x| special64.iter().map(move |&y| (x, y))).collect();
    let mut pairs32: Vec<(u32, u32)> = special32.iter().flat_map(|&x| special32.iter().map(move |&y| (x, y))).collect();
    let specials = (pairs64.len(), pairs32.len());
    for i in 0..4096 {
        let (r, s) = (next(), next());
        let (x, y) = (special64[(s % 16) as usize], special32[(s % 16) as usize]);
        pairs64.push([(r, s), (x, r), (r, x)][i % 3]);
        pairs32.push([(r as u32, s as u32), (y, r as u32), (r as u32, y)][i % 3]);
    }
    let mut steps = 0;
    for (i, c) in pairs64.chunks_exact(4).enumerate() {
        let print = i * 4 < specials.0;
        let a = _mm256_loadu_pd(<[_; 4]>::try_from(c).unwrap().map(|p| f64::from_bits(p.0)).as_ptr());
        let b = _mm256_loadu_pd(<[_; 4]>::try_from(c).unwrap().map(|p| f64::from_bits(p.1)).as_ptr());
        let (a128, b128) = (_mm256_castpd256_pd128(a), _mm256_castpd256_pd128(b));
        against_insn!(print, __m128d, _mm_min_pd, "minpd xmm0, xmm1", "xmm", a128, b128);
        against_insn!(print, __m128d, _mm_max_pd, "maxpd xmm0, xmm1", "xmm", a128, b128);
        against_insn!(print, __m256d, _mm256_min_pd, "vminpd ymm0, ymm0, ymm1", "ymm", a, b);
        against_insn!(print, __m256d, _mm256_max_pd, "vmaxpd ymm0, ymm0, ymm1", "ymm", a, b);
        for lane in 0..4 {
            let (x, y) = (_mm_set1_pd(f64::from_bits(c[lane].0)), _mm_set1_pd(f64::from_bits(c[lane].1)));
            // Lane 0 from the pair, the upper lane from `a128` and `b128`: the result's is `a128`'s.
            let (x, y) = (_mm_move_sd(a128, x), _mm_move_sd(b128, y));
            against_insn!(print && lane == 0, __m128d, _mm_min_sd, "minsd xmm0, xmm1", "xmm", x, y);
            against_insn!(print && lane == 0, __m128d, _mm_max_sd, "maxsd xmm0, xmm1", "xmm", x, y);
        }
        steps += 1;
    }
    for (i, c) in pairs32.chunks_exact(8).enumerate() {
        let print = i * 8 < specials.1;
        let a = _mm256_loadu_ps(<[_; 8]>::try_from(c).unwrap().map(|p| f32::from_bits(p.0)).as_ptr());
        let b = _mm256_loadu_ps(<[_; 8]>::try_from(c).unwrap().map(|p| f32::from_bits(p.1)).as_ptr());
        let (a128, b128) = (_mm256_castps256_ps128(a), _mm256_castps256_ps128(b));
        against_insn!(print, __m128, _mm_min_ps, "minps xmm0, xmm1", "xmm", a128, b128);
        against_insn!(print, __m128, _mm_max_ps, "maxps xmm0, xmm1", "xmm", a128, b128);
        against_insn!(print, __m256, _mm256_min_ps, "vminps ymm0, ymm0, ymm1", "ymm", a, b);
        against_insn!(print, __m256, _mm256_max_ps, "vmaxps ymm0, ymm0, ymm1", "ymm", a, b);
        for lane in 0..8 {
            let (x, y) = (_mm_set1_ps(f32::from_bits(c[lane].0)), _mm_set1_ps(f32::from_bits(c[lane].1)));
            // Lane 0 from the pair, the upper lanes from `a128` and `b128`: the result's are `a128`'s.
            let (x, y) = (_mm_move_ss(a128, x), _mm_move_ss(b128, y));
            against_insn!(print && lane == 0, __m128, _mm_min_ss, "minss xmm0, xmm1", "xmm", x, y);
            against_insn!(print && lane == 0, __m128, _mm_max_ss, "maxss xmm0, xmm1", "xmm", x, y);
        }
        steps += 1;
    }
    println!("min and max match the instruction: {} f64 and {} f32 pairs in {steps} steps", pairs64.len(), pairs32.len());
}

// Lanes of `$uint`'s bits, as bytes: every pair of 16 special values, then 4096 pairs of random bits and of random
// bits against a special value. Gives `a`'s bytes, `b`'s, and how many of each
// are the special pairs'.
macro_rules! lane_pairs {
    ($uint:ty, $special:expr, $next:expr) => {{
        let special: [$uint; 16] = $special;
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for x in special {
            for y in special {
                a.extend(x.to_le_bytes());
                b.extend(y.to_le_bytes());
            }
        }
        let specials = a.len();
        for i in 0..4096 {
            let (r, s) = ($next(), $next());
            let x = special[(s % 16) as usize];
            let (x, y) = [(r as $uint, (s >> 8) as $uint), (x, r as $uint), (r as $uint, x)][i % 3];
            a.extend(x.to_le_bytes());
            b.extend(y.to_le_bytes());
        }
        (a, b, specials)
    }};
}

// Each intrinsic of one family against its instruction, `$insn dst{k1}, a, b` with `src` in dst, for every
// `size_of::<$ty>()` bytes of `$pairs`. The unmasked forms are the instruction with every mask bit set, the `maskz` ones
// with 0 in dst. The masks are random but for the first two, which are all ones and all zeros. The scalar forms
// read mask bit 0 alone. Operands go through memory, as in `against_insn`.
macro_rules! masked_family {
    (
        $pairs:expr, $next:expr, $ty:ty, $mask:ty, $kmov:literal, $w:literal, $insn:literal,
        plain: [$($plain:ident)?], mask: $masked:ident, maskz: $maskz:ident,
        round: [$($round:ident $mask_round:ident $maskz_round:ident)?]
    ) => {{
        let size = std::mem::size_of::<$ty>();
        let (all_a, all_b, specials) = $pairs;
        for (i, (a, b)) in all_a.chunks_exact(size).zip(all_b.chunks_exact(size)).enumerate() {
            let src: [u64; 8] = std::array::from_fn(|_| $next());
            let src: $ty = std::ptr::read_unaligned(src.as_ptr().cast());
            let zero: $ty = std::mem::zeroed();
            let a: $ty = std::ptr::read_unaligned(a.as_ptr().cast());
            let b: $ty = std::ptr::read_unaligned(b.as_ptr().cast());
            let k: $mask = [<$mask>::MAX, 0, $next() as $mask][i.min(2)];
            let insn = |src: &$ty, k: $mask| {
                let mut out = [0u8; 64];
                std::arch::asm!(
                    concat!("vmovups ", $w, "0, [{src}]\nvmovups ", $w, "1, [{a}]\nvmovups ", $w, "2, [{b}]"),
                    concat!($kmov, " k1, {k:e}\n", $insn, " ", $w, "0{{k1}}, ", $w, "1, ", $w, "2"),
                    concat!("vmovups [{o}], ", $w, "0"),
                    src = in(reg) src,
                    a = in(reg) &a,
                    b = in(reg) &b,
                    k = in(reg) u32::from(k),
                    o = in(reg) out.as_mut_ptr(),
                    out("xmm0") _,
                    out("xmm1") _,
                    out("xmm2") _,
                    out("k1") _,
                    options(nostack),
                );
                out
            };
            let check = |name: &str, got: $ty, want: [u8; 64]| {
                let mut o = [0u8; 64];
                std::ptr::copy_nonoverlapping((&got as *const $ty).cast::<u8>(), o.as_mut_ptr(), size);
                let hex = |v: &[u8]| v[..size].iter().rev().map(|b| format!("{b:02x}")).collect::<String>();
                assert!(o == want, "{name}, step {i}, mask {k:#x}: {}, the instruction gives {}", hex(&o), hex(&want));
                if i * size < *specials {
                    println!("{name} {}", hex(&o));
                }
            };
            let (unmasked, merged, zeroed) = (insn(&zero, <$mask>::MAX), insn(&src, k), insn(&zero, k));
            $(check(stringify!($plain), $plain(a, b), unmasked);)?
            check(stringify!($masked), $masked(src, k, a, b), merged);
            check(stringify!($maskz), $maskz(k, a, b), zeroed);
            $(
                check(stringify!($round), $round::<_MM_FROUND_NO_EXC>(a, b), unmasked);
                check(stringify!($mask_round), $mask_round::<_MM_FROUND_NO_EXC>(src, k, a, b), merged);
                check(stringify!($maskz_round), $maskz_round::<_MM_FROUND_NO_EXC>(k, a, b), zeroed);
            )?
        }
    }};
}

const SPECIAL_F64: [u64; 16] = [
    0x7ff8_0000_0000_0001, // NaN with a payload
    0xfff8_0000_0000_0002, // -NaN
    0x7ff0_0000_0000_0003, // signaling NaN
    0xfff4_0000_0000_0004, // -signaling NaN
    0x0000_0000_0000_0000, // +0
    0x8000_0000_0000_0000, // -0
    0x3ff0_0000_0000_0000, // 1
    0xbff0_0000_0000_0000, // -1
    0x7ff0_0000_0000_0000, // inf
    0xfff0_0000_0000_0000, // -inf
    0x0000_0000_0000_0001, // smallest subnormal
    0x800f_ffff_ffff_ffff, // -largest subnormal
    0x0010_0000_0000_0000, // smallest normal
    0x8000_0000_0000_0001, // -smallest subnormal
    0x7fef_ffff_ffff_ffff, // MAX
    0xffef_ffff_ffff_ffff, // MIN
];
const SPECIAL_F32: [u32; 16] = [
    0x7fc0_0001, 0xffc0_0002, 0x7f80_0003, 0xffa0_0004, 0x0000_0000, 0x8000_0000, 0x3f80_0000, 0xbf80_0000,
    0x7f80_0000, 0xff80_0000, 0x0000_0001, 0x807f_ffff, 0x0080_0000, 0x8000_0001, 0x7f7f_ffff, 0xff7f_ffff,
];
// The same kinds of value in half precision: quiet and signaling NaNs, zeros, ones, infinities, subnormals, limits.
const SPECIAL_F16: [u16; 16] = [
    0x7e01, 0xfe02, 0x7c03, 0xfd04, 0x0000, 0x8000, 0x3c00, 0xbc00, 0x7c00, 0xfc00, 0x0001, 0x83ff, 0x0400, 0x8001, 0x7bff,
    0xfbff,
];

#[target_feature(enable = "avx512f")]
unsafe fn min_max_avx512(next: &mut dyn FnMut() -> u64) {
    let ps = lane_pairs!(u32, SPECIAL_F32, next);
    let pd = lane_pairs!(u64, SPECIAL_F64, next);
    masked_family!(&ps, next, __m512, __mmask16, "kmovw", "zmm", "vminps",
        plain: [_mm512_min_ps], mask: _mm512_mask_min_ps, maskz: _mm512_maskz_min_ps,
        round: [_mm512_min_round_ps _mm512_mask_min_round_ps _mm512_maskz_min_round_ps]);
    masked_family!(&ps, next, __m512, __mmask16, "kmovw", "zmm", "vmaxps",
        plain: [_mm512_max_ps], mask: _mm512_mask_max_ps, maskz: _mm512_maskz_max_ps,
        round: [_mm512_max_round_ps _mm512_mask_max_round_ps _mm512_maskz_max_round_ps]);
    masked_family!(&pd, next, __m512d, __mmask8, "kmovw", "zmm", "vminpd",
        plain: [_mm512_min_pd], mask: _mm512_mask_min_pd, maskz: _mm512_maskz_min_pd,
        round: [_mm512_min_round_pd _mm512_mask_min_round_pd _mm512_maskz_min_round_pd]);
    masked_family!(&pd, next, __m512d, __mmask8, "kmovw", "zmm", "vmaxpd",
        plain: [_mm512_max_pd], mask: _mm512_mask_max_pd, maskz: _mm512_maskz_max_pd,
        round: [_mm512_max_round_pd _mm512_mask_max_round_pd _mm512_maskz_max_round_pd]);
    // The scalar forms take lane 0 of the pairs, so each special pair needs a vector of its own.
    let (ss, sd) = (spread(&ps, 4, 16), spread(&pd, 8, 16));
    masked_family!(&ss, next, __m128, __mmask8, "kmovw", "xmm", "vminss",
        plain: [], mask: _mm_mask_min_ss, maskz: _mm_maskz_min_ss,
        round: [_mm_min_round_ss _mm_mask_min_round_ss _mm_maskz_min_round_ss]);
    masked_family!(&ss, next, __m128, __mmask8, "kmovw", "xmm", "vmaxss",
        plain: [], mask: _mm_mask_max_ss, maskz: _mm_maskz_max_ss,
        round: [_mm_max_round_ss _mm_mask_max_round_ss _mm_maskz_max_round_ss]);
    masked_family!(&sd, next, __m128d, __mmask8, "kmovw", "xmm", "vminsd",
        plain: [], mask: _mm_mask_min_sd, maskz: _mm_maskz_min_sd,
        round: [_mm_min_round_sd _mm_mask_min_round_sd _mm_maskz_min_round_sd]);
    masked_family!(&sd, next, __m128d, __mmask8, "kmovw", "xmm", "vmaxsd",
        plain: [], mask: _mm_mask_max_sd, maskz: _mm_maskz_max_sd,
        round: [_mm_max_round_sd _mm_mask_max_round_sd _mm_maskz_max_round_sd]);
    println!("AVX-512 min and max match the instruction");
}

#[target_feature(enable = "avx512fp16,avx512bw,avx512vl")]
unsafe fn min_max_fp16(next: &mut dyn FnMut() -> u64) {
    let ph = lane_pairs!(u16, SPECIAL_F16, next);
    masked_family!(&ph, next, __m128h, __mmask8, "kmovd", "xmm", "vminph",
        plain: [_mm_min_ph], mask: _mm_mask_min_ph, maskz: _mm_maskz_min_ph, round: []);
    masked_family!(&ph, next, __m128h, __mmask8, "kmovd", "xmm", "vmaxph",
        plain: [_mm_max_ph], mask: _mm_mask_max_ph, maskz: _mm_maskz_max_ph, round: []);
    masked_family!(&ph, next, __m256h, __mmask16, "kmovd", "ymm", "vminph",
        plain: [_mm256_min_ph], mask: _mm256_mask_min_ph, maskz: _mm256_maskz_min_ph, round: []);
    masked_family!(&ph, next, __m256h, __mmask16, "kmovd", "ymm", "vmaxph",
        plain: [_mm256_max_ph], mask: _mm256_mask_max_ph, maskz: _mm256_maskz_max_ph, round: []);
    masked_family!(&ph, next, __m512h, __mmask32, "kmovd", "zmm", "vminph",
        plain: [_mm512_min_ph], mask: _mm512_mask_min_ph, maskz: _mm512_maskz_min_ph,
        round: [_mm512_min_round_ph _mm512_mask_min_round_ph _mm512_maskz_min_round_ph]);
    masked_family!(&ph, next, __m512h, __mmask32, "kmovd", "zmm", "vmaxph",
        plain: [_mm512_max_ph], mask: _mm512_mask_max_ph, maskz: _mm512_maskz_max_ph,
        round: [_mm512_max_round_ph _mm512_mask_max_round_ph _mm512_maskz_max_round_ph]);
    let sh = spread(&ph, 2, 16);
    masked_family!(&sh, next, __m128h, __mmask8, "kmovd", "xmm", "vminsh",
        plain: [_mm_min_sh], mask: _mm_mask_min_sh, maskz: _mm_maskz_min_sh,
        round: [_mm_min_round_sh _mm_mask_min_round_sh _mm_maskz_min_round_sh]);
    masked_family!(&sh, next, __m128h, __mmask8, "kmovd", "xmm", "vmaxsh",
        plain: [_mm_max_sh], mask: _mm_mask_max_sh, maskz: _mm_maskz_max_sh,
        round: [_mm_max_round_sh _mm_mask_max_round_sh _mm_maskz_max_round_sh]);
    println!("FP16 min and max match the instruction");
}

// One vector of `size` bytes for each lane of `lane` bytes: that lane first, then the ones after it, cyclically.
fn spread((a, b, specials): &(Vec<u8>, Vec<u8>, usize), lane: usize, size: usize) -> (Vec<u8>, Vec<u8>, usize) {
    let each = |v: &[u8]| -> Vec<u8> {
        (0..v.len()).step_by(lane).flat_map(|at| v[at..].iter().chain(v).copied().take(size).collect::<Vec<u8>>()).collect()
    };
    (each(a), each(b), specials / lane * size)
}

// `_mm_minpos_epu16` against the instruction: random lanes, lanes of few values (the first of equal ones wins), the
// smallest in each place, and values on both sides of the sign bit.
#[target_feature(enable = "sse4.1")]
unsafe fn minpos_against_insn(next: &mut dyn FnMut() -> u64) {
    for round in 0..512 {
        let mut v: [u16; 8] = std::array::from_fn(|_| next() as u16);
        match round % 4 {
            0 => v = v.map(|x| x & 1),
            1 => v = v.map(|x| 0xffff - (x & 1)),
            2 => v = std::array::from_fn(|i| if i == round / 4 % 8 { 0x7fff } else { 0x8000 | v[i] }),
            _ => {}
        }
        if round < 2 {
            v = [[0; 8], [0xffff; 8]][round];
        }
        let v = std::hint::black_box(v);
        let mut want = [0u16; 8];
        std::arch::asm!(
            "movups xmm0, [{v}]", "phminposuw xmm0, xmm0", "movups [{o}], xmm0",
            v = in(reg) &v, o = in(reg) &mut want, out("xmm0") _, options(nostack),
        );
        let mut got = [0u16; 8];
        _mm_storeu_si128(got.as_mut_ptr().cast(), _mm_minpos_epu16(_mm_loadu_si128(v.as_ptr().cast())));
        assert_eq!(got, want, "_mm_minpos_epu16({v:x?}), against the instruction");
        println!("minpos {got:x?}");
    }
}

// `__rdtscp` against the instruction: the counter between two `rdtscp`s run through `asm!` (each waits for every
// instruction before it), and the same IA32_TSC_AUX (the CPU's number on Linux) as theirs when both agree.
#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn rdtscp_against_insn() {
    let insn = || {
        let (lo, hi, aux): (u32, u32, u32);
        std::arch::asm!("rdtscp", out("eax") lo, out("edx") hi, out("ecx") aux, options(nomem, nostack));
        ((u64::from(hi) << 32) | u64::from(lo), aux)
    };
    for _ in 0..1000 {
        let (before, aux_before) = insn();
        let mut aux = 0;
        let tsc = __rdtscp(&mut aux);
        let (after, aux_after) = insn();
        assert!(before <= tsc && tsc <= after, "__rdtscp = {tsc:#x}, not between {before:#x} and {after:#x}");
        if aux_before == aux_after {
            assert_eq!(aux, aux_before, "__rdtscp's aux differs from the instruction's");
            println!("rdtscp ok");
            return;
        }
    }
    panic!("rdtscp: the CPU changed under every one of 1000 tries");
}

// The carry-less multiply of two 64-bit values, bit by bit.
fn clmul(a: u64, b: u64) -> u128 {
    (0..64).filter(|i| b >> i & 1 == 1).fold(0, |r, i| r ^ (u128::from(a) << i))
}

// Asserts that each 128-bit lane of `got` is the product of the halves of `a`'s and `b`'s lane that `imm` picks (bit 0
// for `a`, bit 4 for `b`), and prints it.
fn check_clmul(name: &str, imm: usize, a: &[u64], b: &[u64], got: &[u64]) {
    print!("{name} {imm:02x}");
    for lane in (0..got.len()).step_by(2) {
        let (x, y) = (a[lane + (imm & 1)], b[lane + (imm >> 4 & 1)]);
        let product = u128::from(got[lane + 1]) << 64 | u128::from(got[lane]);
        assert_eq!(product, clmul(x, y), "{name}::<{imm:#x}> lane {}: {x:#x} by {y:#x}", lane / 2);
        print!(" {product:032x}");
    }
    println!();
}

// The 256-bit form, which crc32fast takes on a CPU with AVX2 and VPCLMULQDQ but no AVX-512, such as Zen 3.
#[target_feature(enable = "avx2,vpclmulqdq")]
unsafe fn clmul256<const IMM: i32>(a: &[u64; 4], b: &[u64; 4]) {
    let (va, vb) = (_mm256_loadu_si256(a.as_ptr().cast()), _mm256_loadu_si256(b.as_ptr().cast()));
    let mut got = [0u64; 4];
    _mm256_storeu_si256(got.as_mut_ptr().cast(), _mm256_clmulepi64_epi128::<IMM>(va, vb));
    check_clmul("clmul256", IMM as usize, a, b, &got);
}

#[target_feature(enable = "avx512f,vpclmulqdq")]
unsafe fn clmul512<const IMM: i32>(a: &[u64; 8], b: &[u64; 8]) {
    let (va, vb) = (_mm512_loadu_si512(a.as_ptr().cast()), _mm512_loadu_si512(b.as_ptr().cast()));
    let mut got = [0u64; 8];
    _mm512_storeu_si512(got.as_mut_ptr().cast(), _mm512_clmulepi64_epi128::<IMM>(va, vb));
    check_clmul("clmul512", IMM as usize, a, b, &got);
}

// Both widths with each pair of halves, on all ones, single bits and pseudo-random values, every lane different.
unsafe fn clmul_lanes(next: &mut dyn FnMut() -> u64) {
    let wide256 = is_x86_feature_detected!("avx2") && is_x86_feature_detected!("vpclmulqdq");
    let wide512 = is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("vpclmulqdq");
    if !wide256 {
        eprintln!("not checked: _mm256_clmulepi64_epi128 (this CPU has no VPCLMULQDQ)");
    }
    if !wide512 {
        eprintln!("not checked: _mm512_clmulepi64_epi128 (this CPU has no AVX-512 with VPCLMULQDQ)");
    }
    for round in 0..40 {
        let mut a: [u64; 8] = std::array::from_fn(|_| next());
        let mut b: [u64; 8] = std::array::from_fn(|_| next());
        if round < 8 {
            // An edge in one place of each operand: the other lanes must not see it.
            a[round] = u64::MAX;
            b[7 - round] = [u64::MAX, 0, 1, 1 << 63][round % 4];
        }
        if wide256 {
            let (a, b) = (a.first_chunk().unwrap(), b.first_chunk().unwrap());
            clmul256::<0x00>(a, b);
            clmul256::<0x01>(a, b);
            clmul256::<0x10>(a, b);
            clmul256::<0x11>(a, b);
        }
        if wide512 {
            clmul512::<0x00>(&a, &b);
            clmul512::<0x01>(&a, &b);
            clmul512::<0x10>(&a, &b);
            clmul512::<0x11>(&a, &b);
        }
    }
}

#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn run() {
    min_max_edges();
    rdtscp_against_insn();
    let mut x: u64 = 0x9E3779B97F4A7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    min_max_against_insn(&mut next);
    minpos_against_insn(&mut next);
    if is_x86_feature_detected!("avx512f") {
        min_max_avx512(&mut next);
    } else {
        eprintln!("not checked: the AVX-512 min and max (this CPU has no AVX-512)");
    }
    if is_x86_feature_detected!("avx512fp16") && is_x86_feature_detected!("avx512vl") {
        min_max_fp16(&mut next);
    } else {
        eprintln!("not checked: the FP16 min and max (this CPU has no AVX512-FP16)");
    }
    clmul_lanes(&mut next);
    let counts: [i64; 9] = [0, 1, 3, 7, 15, 16, 31, 32, 63];
    let big: [i64; 4] = [64, 65, 1 << 40, -1];
    for round in 0..40 {
        let v = [next(), next(), next(), next()];
        let a = _mm256_loadu_si256(v.as_ptr() as *const __m256i);
        let a128 = _mm_loadu_si128(v.as_ptr() as *const __m128i);
        for &c in counts.iter().chain(big.iter()) {
            let cnt = _mm_cvtsi64_si128(c);
            let o: [__m128i; 9] = [
                _mm_srl_epi16(a128, cnt),
                _mm_srl_epi32(a128, cnt),
                _mm_srl_epi64(a128, cnt),
                _mm_sll_epi16(a128, cnt),
                _mm_sll_epi32(a128, cnt),
                _mm_sll_epi64(a128, cnt),
                _mm_sra_epi16(a128, cnt),
                _mm_sra_epi32(a128, cnt),
                _mm_srl_epi32(a128, _mm_set_epi64x(5, c)),
            ];
            let o2: [__m256i; 8] = [
                _mm256_srl_epi16(a, cnt),
                _mm256_srl_epi32(a, cnt),
                _mm256_srl_epi64(a, cnt),
                _mm256_sll_epi16(a, cnt),
                _mm256_sll_epi32(a, cnt),
                _mm256_sll_epi64(a, cnt),
                _mm256_sra_epi16(a, cnt),
                _mm256_sra_epi32(a, cnt),
            ];
            print!("{round} {c}");
            for r in o {
                print!(" {}", bits128(_mm_castsi128_ps(r)));
            }
            for r in o2 {
                print!(" {}", bits256(_mm256_castsi256_ps(r)));
            }
            println!();
        }
        // mulhrs
        let b2 = _mm256_set_epi64x(next() as i64, next() as i64, next() as i64, next() as i64);
        let r = _mm256_mulhrs_epi16(a, b2);
        println!("mulhrs {}", bits256(_mm256_castsi256_ps(r)));
        let r = _mm_mulhrs_epi16(a128, _mm256_castsi256_si128(b2));
        println!("mulhrs128 {}", bits128(_mm_castsi128_ps(r)));
        // min/max on ordinary floats (the edges are in `min_max_edges`)
        let f: [f32; 8] = std::array::from_fn(|i| ((next() % 20001) as f32 - 10000.0) / (1 + i) as f32);
        let g: [f32; 8] = std::array::from_fn(|_| ((next() % 20001) as f32 - 10000.0) / 7.0);
        let (fa, ga) = (_mm256_loadu_ps(f.as_ptr()), _mm256_loadu_ps(g.as_ptr()));
        let (mn, mx) = (_mm256_min_ps(fa, ga), _mm256_max_ps(fa, ga));
        println!("min {}", bits256(mn));
        println!("max {}", bits256(mx));
        let (fa, ga) = (_mm256_castps256_ps128(fa), _mm256_castps256_ps128(ga));
        println!("min128 {}", bits128(_mm_min_ps(fa, ga)));
        println!("max128 {}", bits128(_mm_max_ps(fa, ga)));
        // cvtps_epi32 (ties to even, out of range 0x80000000)
        let h: [f32; 8] = [0.5, 1.5, 2.5, -0.5, -1.5, 3.0e9, -3.0e9, f[0] / 3.0];
        let hv = _mm256_loadu_ps(h.as_ptr());
        let mut oi = [0i32; 8];
        _mm256_storeu_si256(oi.as_mut_ptr() as *mut __m256i, _mm256_cvtps_epi32(hv));
        println!("cvt {:?}", oi);
        // cvtps_ph: round to nearest even and truncate
        let hb = _mm256_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(_mm256_loadu_ps(f.as_ptr()));
        let mut oh = [0u16; 8];
        _mm_storeu_si128(oh.as_mut_ptr() as *mut __m128i, hb);
        println!("ph {:x?}", oh);
        let hb = _mm256_cvtps_ph::<_MM_FROUND_TO_ZERO>(_mm256_loadu_ps(g.as_ptr()));
        _mm_storeu_si128(oh.as_mut_ptr() as *mut __m128i, hb);
        println!("phz {:x?}", oh);
        // rcp/rsqrt: require the relative error against the exact value under 1.5*2^-12, in every lane, on normal
        // inputs (the hardware reads a subnormal as 0).
        let p: [f32; 8] = std::array::from_fn(|_| (next() % 100000 + 1) as f32 / 16.0);
        let bound = |r: f32, exact: f64| (r as f64 / exact - 1.0).abs() <= 1.5 / 4096.0;
        let (mut rc, mut rs) = ([0f32; 8], [0f32; 8]);
        let pv = _mm_loadu_ps(p.as_ptr());
        _mm_storeu_ps(rc.as_mut_ptr(), _mm_rcp_ps(pv));
        _mm_storeu_ps(rs.as_mut_ptr(), _mm_rsqrt_ps(pv));
        for i in 0..4 {
            assert!(bound(rc[i], 1.0 / p[i] as f64), "_mm_rcp_ps({}) lane {i} = {}", p[i], rc[i]);
            assert!(bound(rs[i], 1.0 / (p[i] as f64).sqrt()), "_mm_rsqrt_ps({}) lane {i} = {}", p[i], rs[i]);
        }
        let pv = _mm256_loadu_ps(p.as_ptr());
        _mm256_storeu_ps(rc.as_mut_ptr(), _mm256_rcp_ps(pv));
        _mm256_storeu_ps(rs.as_mut_ptr(), _mm256_rsqrt_ps(pv));
        for i in 0..8 {
            assert!(bound(rc[i], 1.0 / p[i] as f64), "_mm256_rcp_ps({}) lane {i} = {}", p[i], rc[i]);
            assert!(bound(rs[i], 1.0 / (p[i] as f64).sqrt()), "_mm256_rsqrt_ps({}) lane {i} = {}", p[i], rs[i]);
        }
    }
    println!("done");
}
fn main() {
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("f16c") {
        unsafe { run() }
    } else {
        println!("no avx2/f16c");
        std::process::exit(2)
    }
}
