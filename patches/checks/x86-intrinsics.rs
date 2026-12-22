// Calls each x86 intrinsic patches/0002 adds or changes, on edge and pseudo-random inputs, and prints every lane of
// every result as bits: built with LLVM and with the Cranelift backend, the two outputs must be identical. `min` and
// `max` also get NaN in either operand and in both, and +0 and -0 in both orders, where x86 returns the second
// operand. `rcp` and `rsqrt` assert their error bound on normal inputs instead: the hardware's approximation is not
// the exact value. Without the patch the Cranelift build aborts, naming the first intrinsic it lacks. Exits 2 on a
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

#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn run() {
    min_max_edges();
    let mut x: u64 = 0x9E3779B97F4A7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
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
