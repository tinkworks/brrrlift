// Calls each x86 intrinsic patches/0002 adds, on edge and pseudo-random inputs, and prints every result: built with
// LLVM and with the Cranelift backend, the two outputs must be identical (`rcp` and `rsqrt` assert their error bound
// instead: the hardware's approximation is not the exact value). Without the patch the Cranelift build aborts, naming
// the first intrinsic it lacks. Exits 2 on a host without AVX2 and F16C, where nothing is checked.
// Backends runs it: `rustc --edition 2021 -O x86-intrinsics.rs`, then the same with `-Zcodegen-backend=<backend>`.
#![allow(clippy::all)]
use std::arch::x86_64::*;

#[target_feature(enable = "avx2,f16c,avx")]
unsafe fn run() {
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
            let o: [__m128i; 12] = [
                _mm_srl_epi16(a128, cnt),
                _mm_srl_epi32(a128, cnt),
                _mm_srl_epi64(a128, cnt),
                _mm_sll_epi16(a128, cnt),
                _mm_sll_epi32(a128, cnt),
                _mm_sll_epi64(a128, cnt),
                _mm_sra_epi16(a128, cnt),
                _mm_sra_epi32(a128, cnt),
                _mm_srl_epi32(a128, _mm_set_epi64x(5, c)),
                _mm256_castsi256_si128(_mm256_srl_epi16(a, cnt)),
                _mm256_castsi256_si128(_mm256_sll_epi32(a, cnt)),
                _mm256_castsi256_si128(_mm256_sra_epi32(a, cnt)),
            ];
            let o2: [__m256i; 6] = [
                _mm256_srl_epi16(a, cnt),
                _mm256_srl_epi32(a, cnt),
                _mm256_srl_epi64(a, cnt),
                _mm256_sll_epi16(a, cnt),
                _mm256_sll_epi64(a, cnt),
                _mm256_sra_epi16(a, cnt),
            ];
            let o3 = _mm256_sra_epi32(a, cnt);
            print!("{round} {c}");
            for r in o {
                let mut b = [0u64; 2];
                _mm_storeu_si128(b.as_mut_ptr() as *mut __m128i, r);
                print!(" {:x}{:x}", b[0], b[1]);
            }
            for r in o2 {
                let mut b = [0u64; 4];
                _mm256_storeu_si256(b.as_mut_ptr() as *mut __m256i, r);
                print!(" {:x}{:x}{:x}{:x}", b[0], b[1], b[2], b[3]);
            }
            let mut b = [0u64; 4];
            _mm256_storeu_si256(b.as_mut_ptr() as *mut __m256i, o3);
            println!(" {:x}{:x}{:x}{:x}", b[0], b[1], b[2], b[3]);
        }
        // mulhrs
        let b2 = _mm256_set_epi64x(next() as i64, next() as i64, next() as i64, next() as i64);
        let r = _mm256_mulhrs_epi16(a, b2);
        let mut o = [0u64; 4];
        _mm256_storeu_si256(o.as_mut_ptr() as *mut __m256i, r);
        println!("mulhrs {:x?}", o);
        // min/max ps 256 on non-NaN floats (NaN/-0 semantics differ in existing 128-bit arms too)
        let f: [f32; 8] = std::array::from_fn(|i| ((next() % 20001) as f32 - 10000.0) / (1 + i) as f32);
        let g: [f32; 8] = std::array::from_fn(|_| ((next() % 20001) as f32 - 10000.0) / 7.0);
        let (fa, ga) = (_mm256_loadu_ps(f.as_ptr()), _mm256_loadu_ps(g.as_ptr()));
        let (mn, mx) = (_mm256_min_ps(fa, ga), _mm256_max_ps(fa, ga));
        let mut o = [0f32; 8];
        _mm256_storeu_ps(o.as_mut_ptr(), mn);
        println!("min {:?}", o);
        _mm256_storeu_ps(o.as_mut_ptr(), mx);
        println!("max {:?}", o);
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
        // rcp/rsqrt: print the relative error against the exact value, and require it under 1.5*2^-12
        let p: [f32; 4] = std::array::from_fn(|_| (next() % 100000 + 1) as f32 / 16.0);
        let pv = _mm_loadu_ps(p.as_ptr());
        let (rc, rs) = (_mm_rcp_ps(pv), _mm_rsqrt_ps(pv));
        let (mut orc, mut ors) = ([0f32; 4], [0f32; 4]);
        _mm_storeu_ps(orc.as_mut_ptr(), rc);
        _mm_storeu_ps(ors.as_mut_ptr(), rs);
        for i in 0..4 {
            let e1 = ((orc[i] as f64) * (p[i] as f64) - 1.0).abs();
            let e2 = ((ors[i] as f64) * (p[i] as f64).sqrt() - 1.0).abs();
            assert!(e1 <= 1.5 / 4096.0 && e2 <= 1.5 / 4096.0, "rcp/rsqrt out of bound: {e1} {e2}");
        }
        let pv2 = _mm256_loadu_ps([p[0], p[1], p[2], p[3], p[0], p[1], p[2], p[3]].as_ptr());
        let mut o8 = [0f32; 8];
        _mm256_storeu_ps(o8.as_mut_ptr(), _mm256_rcp_ps(pv2));
        assert!((o8[0] as f64 * p[0] as f64 - 1.0).abs() <= 1.5 / 4096.0);
        _mm256_storeu_ps(o8.as_mut_ptr(), _mm256_rsqrt_ps(pv2));
        assert!((o8[5] as f64 * (p[1] as f64).sqrt() - 1.0).abs() <= 1.5 / 4096.0);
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
