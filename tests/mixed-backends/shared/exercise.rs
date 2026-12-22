// `exercise!(krate)`: calls everything in `shared/api.rs` of `krate` from the crate it is expanded in, and returns one
// line per check, which every build must print the same. A wrong value shows in a line; a crash ends the program.

#[allow(unused_macros, reason = "each crate expands it for the crates it depends on")]
macro_rules! exercise {
    ($k:ident) => {{
        use std::panic::AssertUnwindSafe;
        let from = env!("CARGO_PKG_NAME");
        let to = $k::NAME;
        let mut out: Vec<String> = Vec::new();
        let mut line = |what: &str, value: String| out.push(format!("{from} -> {to}: {what}: {value}"));

        line("calls", format!("{} {}", $k::bump(), $k::bump()));
        let addr_here = $k::TABLE.as_ptr() as usize;
        line("static", format!("{:?} same address {}", $k::TABLE, addr_here == $k::table_addr()));
        $k::TL_CONST.with(|c| c.set(c.get() + 100));
        line("thread-local", format!("{:?}", $k::tl_step(5)));
        $k::TL_LAZY.with(|v| v.borrow_mut().push(42));
        let other = std::thread::spawn(|| $k::tl_step(1)).join().unwrap();
        line("thread-local, other thread", format!("{other:?} here {:?}", $k::TL_LAZY.with(|v| v.borrow().clone())));

        line("generic", format!("{} {}", $k::sum(&[1u8, 2, 250]), $k::sum(&[-5i64, i64::MAX])));
        let pairs = [(1u16, 2u16), (300, 7)];
        line("generic with closure", format!("{}", $k::fold_pairs(&pairs, 0u64, |acc, a, b| acc * 31 + u64::from(a) * u64::from(b))));
        let (a, b) = (0x0123_4567_89ab_cdefu64, 0xfeed_beefu64);
        line("inline", format!("{:x} {:x} {:x} {:x}", $k::mix(a, b), $k::mix_always(a, b), $k::mix_never(a, b), ($k::mix_ptr())(a, b)));

        line("i128", format!("{:?}", $k::wide(-170_141_183_460_469_231_731_687_303_715_884_105_727, u128::MAX - 12345)));
        let w = $k::Wide { tag: 255, v: i128::MIN + 7, w: 1 << 100 };
        line("i128 in a repr(C) struct, extern C", format!("{:?}", $k::wide_c(w, -3)));
        line("floats, extern C", format!("{:?}", $k::floats_c(1.5, -2.25, $k::Floats { x: 0.5, y: 1e30, z: -1e-300 })));
        line("Vec by value", format!("{:?}", $k::vec_in_out(vec![3, 4, 5], vec!["a".into(), "b".into()])));
        let shapes: Vec<Box<dyn $k::Shape>> = vec![Box::new($k::Square(1.5)), Box::new($k::Square(2.0))];
        line("dyn Trait", format!("{:?}", $k::total(&shapes)));

        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::*;
            let f = |v: __m128| -> [f32; 4] { unsafe { std::mem::transmute(v) } };
            let i = |v: __m128i| -> [i32; 4] { unsafe { std::mem::transmute(v) } };
            let s = $k::simd::add(unsafe { _mm_setr_ps(1.0, 2.0, 3.0, 4.0) }, unsafe { _mm_setr_ps(0.5, -1.0, f32::MAX, -0.0) });
            line("SIMD __m128 by value", format!("{:?}", f(s)));
            let c = $k::simd::add_c(unsafe { _mm_setr_epi32(1, i32::MAX, -3, 4) }, unsafe { _mm_setr_epi32(10, 1, -30, 40) });
            line("SIMD __m128i by value, extern C", format!("{:?}", i(c)));
            if std::is_x86_feature_detected!("avx") {
                let d = unsafe { $k::simd::add256(_mm256_setr_pd(1.0, 2.0, 3.0, 4.0), _mm256_setr_pd(0.5, 0.25, -3.0, 1e300)) };
                let d: [f64; 4] = unsafe { std::mem::transmute(d) };
                line("SIMD __m256d by value, target_feature", format!("{d:?}"));
            }
        }

        // Panics: raised in `$k`, caught here, with frames of both crates in between.
        let drops = || $k::DROPS.load(std::sync::atomic::Ordering::SeqCst);
        std::panic::set_hook(Box::new(|_| {}));
        let before = drops();
        let r = std::panic::catch_unwind(|| $k::panic_here("one"));
        line("panic caught across", format!("{:?} drops {}", r.map_err($k::message), drops() - before));
        let before = drops();
        let r = $k::catch(AssertUnwindSafe(|| $k::call(|| std::hint::black_box(7) + $k::call(|| -> i32 { $k::panic_here("deep") }))));
        line("panic through frames of both", format!("{r:?} drops {}", drops() - before));
        let r = std::panic::catch_unwind(|| $k::panic_with_value(-77));
        let v = r.err().and_then(|e| e.downcast::<$k::Wide>().ok()).map(|w| *w);
        line("panic with a value, downcast", format!("{v:?}"));
        let r = $k::catch(|| {
            let e = std::panic::catch_unwind(|| panic!("from {}", env!("CARGO_PKG_NAME"))).unwrap_err();
            $k::resume(e)
        });
        line("resume_unwind across", format!("{r:?}"));
        let before = drops();
        let mut n = 0u64;
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
            $k::call_dyn(&mut || {
                n += 1;
                if n > 0 {
                    panic!("in a dyn FnMut");
                }
                n
            })
        }));
        line("panic through a dyn FnMut", format!("{:?} n {n} drops {}", r.map_err($k::message), drops() - before));
        let _ = std::panic::take_hook();
        out
    }};
}
