//! Patches brrrlift applies to upstream's source before it builds, each until upstream has it. A patch that is in the
//! source already is skipped, so one stays harmless after upstream merges it.

/// Each patch's name and its `git diff`, relative to rust-lang/rust's root.
pub(crate) const PATCHES: &[(&str, &str)] = &[
    // `_mm256_clmulepi64_epi128` and `_mm512_clmulepi64_epi128` (VPCLMULQDQ), lane by lane through the 128-bit
    // `pclmulqdq`. crc32fast takes them on a host with AVX2 or AVX-512 and VPCLMULQDQ, so png and zip aborted there.
    // `patches/checks/x86-intrinsics.rs` holds every lane of both to a carry-less multiply in software.
    ("0001-pclmulqdq-256-512", include_str!("../patches/0001-pclmulqdq-256-512.patch")),
    // The x86 intrinsics Cranelift lacks that simee's desktop tests reach, and their siblings (24 names): the shifts by a
    // count in an xmm register (`_mm_srl_epi32` and the rest; tiny-skia calls it, and it aborted the run), `rcp.ps`,
    // `rsqrt.ps`, the 256-bit `min`/`max`/`cvt.ps2dq`/`vcvtps2ph`, and `pmul.hr.sw`. It also gives upstream's 128-bit
    // `min.ps`/`max.ps` x86's answer for NaN and ±0. `patches/checks/x86-intrinsics.rs` compares them with LLVM's.
    ("0002-x86-shifts-rcp-rsqrt-avx", include_str!("../patches/0002-x86-shifts-rcp-rsqrt-avx.patch")),
    // A call's debug location is its `fn_span`, as cg_llvm's is: without it a backtrace names the line a call
    // expression starts on, so `.collect()` at the end of a chain over several lines got the chain's first line, and a
    // method call the receiver's column (#35). `patches/checks/backtrace.sh` compares every frame's with LLVM's.
    ("0003-call-debug-loc", include_str!("../patches/0003-call-debug-loc.patch")),
    // Panics on Apple silicon: the unwind tables in the form Apple's linker takes. Its hunks have two lines of context
    // (`git diff -U2`), not three: the third differs between 1.99.1's source and 1.100.1's.
    // With `panic = "abort"`, on Linux too, only what can still unwind names the personality function, which a `no_std`
    // program needn't have (#44, #52); ELF objects built to unwind are upstream's. `scripts/check-panics.sh`
    // compares programs of both kinds with LLVM's.
    ("0004-macos-arm64-unwinding", include_str!("../patches/0004-macos-arm64-unwinding.patch")),
    // Debug info in Mach-O objects as LLVM writes it: offsets between debug sections as plain numbers, addresses with
    // their section's own address, and each function also with line tables only. Without it backtraces and lldb found
    // wrong functions and lines, or none (#39). ELF's objects are unchanged. Also `git diff -U2`, without `index` lines.
    // `patches/checks/backtrace.sh` and `lldb.sh` compare with LLVM's.
    ("0005-macos-debug-lines", include_str!("../patches/0005-macos-debug-lines.patch")),
    // Debug info types as LLVM writes them: structs, enums (C-like, tagged, niche-encoded), unions, references and raw
    // pointers, `&str`, slices, trait objects, `Box`, function pointers, closures and coroutines, and the generic
    // parameters of each. Unlike LLVM's: a function item is an empty struct named after its function, and an enum with a
    // 128-bit tag has the tag's low 32 bits as its tag, or shows as bytes where they don't tell the variants apart (#55).
    // Before it the backend described only numbers, `bool`, `char`, arrays and tuples, and showed the rest as bytes (#49). It
    // also writes `.debug_gdb_scripts`, which loads rustc's gdb pretty printers. Also `git diff -U2`, without `index`
    // lines. `patches/checks/debug-types.sh` compares gdb's and lldb's view of every kind of type with LLVM's. No line
    // that patch 0005 adds may change here: a source that has both would then fail the next build.
    ("0006-debug-types", include_str!("../patches/0006-debug-types.patch")),
    // The rest of `min` and `max`: the 128- and 256-bit `pd` forms (`_mm_min_pd`; wide's `f64x2` calls it with SSE2
    // alone, and 19 of its tests aborted, #56) and the scalar `ss` and `sd` forms, with x86's answer for NaN and ±0 as
    // 0002 gives the `ps` forms; and `rdtscp`, which safe_arch compiles in. `patches/checks/x86-intrinsics.rs` compares
    // every `min` and `max` with the instruction itself.
    ("0007-x86-min-max-pd-rdtscp", include_str!("../patches/0007-x86-min-max-pd-rdtscp.patch")),
    // Arguments and local variables in debug info, in their scopes, each with a place only in the code where it surely
    // has its value: before it is assigned, after a move or drop, and once nothing needs a value kept in a register, the
    // debugger says there is none (#36). The backend wrote none at all. The code stays the same, except as follows.
    // Cranelift labels no 128-bit integer in registers, so each half of one is labeled on its own (#97). The
    // instructions stay the same (#105), but the register allocator may choose other registers and moves, and on x86_64
    // a product with a constant reads it from memory. `patches/checks/same-code.sh` compares the instructions.
    // With optimizations Cranelift moves code and leaves out stores, and rustc makes one local of two: there a variable has
    // a place only where none of that can have changed what it shows (#100). A dependency's generic function can have such
    // joined locals in an unoptimized build too: `std`'s MIR is optimized (#112).
    // `git diff -U2`, without `index` lines. `patches/checks/locals.sh` compares gdb's and lldb's view with LLVM's.
    ("0008-debug-locals", include_str!("../patches/0008-debug-locals.patch")),
    // `label` blocks in `asm!` (asm goto, #38). The backend compiles each `asm!` as a function of its own, which now
    // returns the number of the target it jumped to, and the caller switches on it. Outputs are stored, and callee-saved
    // registers restored, on every way out. Also `git diff -U2`, without `index` lines. `patches/checks/asm.sh` compares
    // each case with LLVM's.
    ("0009-asm-labels", include_str!("../patches/0009-asm-labels.patch")),
    // Anonymous data (string literals, vtables, promoted constants) without a symbol name in ELF objects: gdb printed
    // `0x5555555bb128 <.Ldata8f>` for a pointer to it, where LLVM's build, whose private globals have no symbol, prints
    // the address alone (#54). The symbols stay, for the relocations. Also `git diff -U2`, without `index` lines.
    // `patches/checks/debug-types.sh` compares gdb's output with LLVM's, names included.
    ("0010-anonymous-data-names", include_str!("../patches/0010-anonymous-data-names.patch")),
    // The last of `min` and `max` (#58): the AVX-512 `ps`, `pd` and FP16 `ph` forms and the masked scalar ones, with x86's
    // answer for NaN and ±0 as in 0002 and 0007; and `_mm_minpos_epu16`. A program that reached one aborted. Without
    // `index` lines. `patches/checks/x86-intrinsics.rs` compares each with the instruction itself, on a CPU that has it.
    ("0011-x86-min-max-avx512-minpos", include_str!("../patches/0011-x86-min-max-avx512-minpos.patch")),
];

/// The first 12 hex digits of a SHA-256 of every patch's name and text, in order: what `brrrlift build` keys the
/// patched source with, so a source is only ever reused with the patches it was patched with.
pub(crate) fn hash_of<N: AsRef<str>, P: AsRef<str>>(patches: &[(N, P)]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut h = Sha256::new();
    for (name, patch) in patches {
        let (name, patch) = (name.as_ref(), patch.as_ref());
        // Lengths first, so no two lists hash the same text split differently.
        h.update(name.len().to_le_bytes());
        h.update(name);
        h.update(patch.len().to_le_bytes());
        h.update(patch);
    }
    h.finalize().iter().take(6).fold(String::with_capacity(12), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::{PATCHES, hash_of};

    #[test]
    fn the_hash_changes_with_any_patch_and_only_then() {
        let base = [("0001-a", "-x\n+y\n"), ("0002-b", "-p\n+q\n")];
        let h = hash_of(&base);
        assert_eq!(h.len(), 12);
        assert_eq!(h, hash_of(&base), "the same patches, the same source");
        let owned: Vec<(String, String)> = base.iter().map(|(n, p)| ((*n).to_owned(), (*p).to_owned())).collect();
        assert_eq!(hash_of(&owned), h, "read from files or compiled in");
        for changed in [
            [("0001-a", "-x\n+z\n"), base[1]],
            [("0001-c", "-x\n+y\n"), base[1]],
            [base[1], base[0]],
            [("0001-a", "-x\n+y\n-p"), ("0002-b", "\n+q\n")],
        ] {
            assert_ne!(hash_of(&changed), h, "{changed:?}");
        }
        assert_ne!(hash_of(&base[..1]), h);
    }
    use std::fs;
    use std::path::Path;

    #[test]
    fn every_patch_file_is_applied_in_order_and_touches_only_cg_clif() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("patches");
        let mut files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".patch").map(str::to_owned))
            .collect();
        files.sort();
        let listed: Vec<&str> = PATCHES.iter().map(|(name, _)| *name).collect();
        assert_eq!(files, listed, "patches/ and PATCHES disagree, or are not in numbered order");
        for (name, patch) in PATCHES {
            let files: Vec<&str> = patch.lines().filter_map(|l| l.strip_prefix("diff --git a/")).collect();
            assert!(!files.is_empty(), "{name} has no diff");
            assert!(files.iter().all(|f| f.starts_with("compiler/rustc_codegen_cranelift/")), "{name} touches {files:?}");
        }
    }

    /// 1.99.1's source and 1.100.1's name the LSDA's section with different calls. A patch with that line in its context
    /// applies to one of them only, and the other's build fails.
    #[test]
    fn the_unwinding_patch_has_no_context_that_differs_between_the_toolchains() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0004")).unwrap().1;
        assert!(!patch.contains(".gcc_except_table\""), "regenerate the patch with `git diff -U2`");
    }

    /// 1.100.1's `debuginfo/types.rs` imports `ConstExt` and 1.99.1's doesn't, so a patch with that line in its
    /// context applies to one of them only.
    #[test]
    fn the_debug_types_patch_has_no_context_that_differs_between_the_toolchains() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0006")).unwrap().1;
        assert!(!patch.contains("ConstExt"), "regenerate the patch with `git diff -U2`, the new imports after `use crate::`");
    }

    #[test]
    fn the_x86_intrinsics_check_calls_both_intrinsics_the_first_patch_adds() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0001")).unwrap().1;
        let check = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("patches/checks/x86-intrinsics.rs")).unwrap();
        assert_eq!(llvm_names(patch, '+'), ["llvm.x86.pclmulqdq.256", "llvm.x86.pclmulqdq.512"]);
        for rust in ["_mm256_clmulepi64_epi128::<", "_mm512_clmulepi64_epi128::<"] {
            assert!(check.contains(rust), "the check never calls {rust}");
        }
    }

    /// Every LLVM intrinsic name on a line the second patch adds, and the `std::arch` function that lowers to it.
    const PATCH_0002_INTRINSICS: &[(&str, &str)] = &[
        ("llvm.x86.sse.max.ps", "_mm_max_ps"),
        ("llvm.x86.avx.max.ps.256", "_mm256_max_ps"),
        ("llvm.x86.sse.min.ps", "_mm_min_ps"),
        ("llvm.x86.avx.min.ps.256", "_mm256_min_ps"),
        ("llvm.x86.sse2.psra.w", "_mm_sra_epi16"),
        ("llvm.x86.sse2.psra.d", "_mm_sra_epi32"),
        ("llvm.x86.avx2.psra.w", "_mm256_sra_epi16"),
        ("llvm.x86.avx2.psra.d", "_mm256_sra_epi32"),
        ("llvm.x86.ssse3.pmul.hr.sw.128", "_mm_mulhrs_epi16"),
        ("llvm.x86.avx2.pmul.hr.sw", "_mm256_mulhrs_epi16"),
        ("llvm.x86.sse2.psrl.w", "_mm_srl_epi16"),
        ("llvm.x86.sse2.psrl.d", "_mm_srl_epi32"),
        ("llvm.x86.sse2.psrl.q", "_mm_srl_epi64"),
        ("llvm.x86.avx2.psrl.w", "_mm256_srl_epi16"),
        ("llvm.x86.avx2.psrl.d", "_mm256_srl_epi32"),
        ("llvm.x86.avx2.psrl.q", "_mm256_srl_epi64"),
        ("llvm.x86.sse2.psll.w", "_mm_sll_epi16"),
        ("llvm.x86.sse2.psll.d", "_mm_sll_epi32"),
        ("llvm.x86.sse2.psll.q", "_mm_sll_epi64"),
        ("llvm.x86.avx2.psll.w", "_mm256_sll_epi16"),
        ("llvm.x86.avx2.psll.d", "_mm256_sll_epi32"),
        ("llvm.x86.avx2.psll.q", "_mm256_sll_epi64"),
        ("llvm.x86.sse.rcp.ps", "_mm_rcp_ps"),
        ("llvm.x86.avx.rcp.ps.256", "_mm256_rcp_ps"),
        ("llvm.x86.sse.rsqrt.ps", "_mm_rsqrt_ps"),
        ("llvm.x86.avx.rsqrt.ps.256", "_mm256_rsqrt_ps"),
        ("llvm.x86.avx.cvt.ps2dq.256", "_mm256_cvtps_epi32"),
        ("llvm.x86.vcvtps2ph.256", "_mm256_cvtps_ph"),
    ];

    /// The quoted `llvm.x86.` names on the patch's lines that start with `sign`.
    fn llvm_names(patch: &str, sign: char) -> Vec<&str> {
        let mut names: Vec<&str> = patch
            .lines()
            .filter(|l| l.starts_with(sign))
            .flat_map(|l| l.split('"').skip(1).step_by(2))
            .filter(|s| s.starts_with("llvm.x86."))
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    #[test]
    fn the_x86_intrinsics_check_calls_every_intrinsic_the_second_patch_adds_or_changes() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0002")).unwrap().1;
        let check = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("patches/checks/x86-intrinsics.rs")).unwrap();
        let mut listed: Vec<&str> = PATCH_0002_INTRINSICS.iter().map(|(llvm, _)| *llvm).collect();
        listed.sort_unstable();
        assert_eq!(llvm_names(patch, '+'), listed, "the patch's added lines and PATCH_0002_INTRINSICS name different intrinsics");
        let removed = llvm_names(patch, '-');
        let new = listed.iter().filter(|n| !removed.contains(n)).count();
        assert_eq!(new, 24, "the patch adds a different number of intrinsics than src/patches.rs and the README say");
        for (llvm, rust) in PATCH_0002_INTRINSICS {
            assert!(check.contains(rust), "the check never calls {rust}, which lowers to {llvm}");
        }
    }

    /// Every LLVM intrinsic name on a line the seventh patch adds, and the `std::arch` function that lowers to it.
    const PATCH_0007_INTRINSICS: &[(&str, &str)] = &[
        ("llvm.x86.sse2.min.pd", "_mm_min_pd"),
        ("llvm.x86.sse2.max.pd", "_mm_max_pd"),
        ("llvm.x86.avx.min.pd.256", "_mm256_min_pd"),
        ("llvm.x86.avx.max.pd.256", "_mm256_max_pd"),
        ("llvm.x86.sse.min.ss", "_mm_min_ss"),
        ("llvm.x86.sse.max.ss", "_mm_max_ss"),
        ("llvm.x86.sse2.min.sd", "_mm_min_sd"),
        ("llvm.x86.sse2.max.sd", "_mm_max_sd"),
        ("llvm.x86.rdtscp", "__rdtscp"),
    ];

    #[test]
    fn the_x86_intrinsics_check_calls_every_intrinsic_the_seventh_patch_adds() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0007")).unwrap().1;
        let check = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("patches/checks/x86-intrinsics.rs")).unwrap();
        let mut listed: Vec<&str> = PATCH_0007_INTRINSICS.iter().map(|(llvm, _)| *llvm).collect();
        listed.sort_unstable();
        assert_eq!(llvm_names(patch, '+'), listed, "the patch's added lines and PATCH_0007_INTRINSICS name different intrinsics");
        assert!(llvm_names(patch, '-').is_empty(), "0007 only adds: it changes no line an earlier patch or upstream has");
        for (llvm, rust) in PATCH_0007_INTRINSICS {
            assert!(check.contains(rust), "the check never calls {rust}, which lowers to {llvm}");
        }
    }

    /// Every LLVM intrinsic name on a line the eleventh patch adds, and the `std::arch` function that lowers to it.
    const PATCH_0011_INTRINSICS: &[(&str, &str)] = &[
        ("llvm.x86.avx512.min.ps.512", "_mm512_min_ps"),
        ("llvm.x86.avx512.max.ps.512", "_mm512_max_ps"),
        ("llvm.x86.avx512.min.pd.512", "_mm512_min_pd"),
        ("llvm.x86.avx512.max.pd.512", "_mm512_max_pd"),
        ("llvm.x86.avx512.mask.min.ss.round", "_mm_mask_min_ss"),
        ("llvm.x86.avx512.mask.max.ss.round", "_mm_mask_max_ss"),
        ("llvm.x86.avx512.mask.min.sd.round", "_mm_mask_min_sd"),
        ("llvm.x86.avx512.mask.max.sd.round", "_mm_mask_max_sd"),
        ("llvm.x86.avx512fp16.min.ph.128", "_mm_min_ph"),
        ("llvm.x86.avx512fp16.max.ph.128", "_mm_max_ph"),
        ("llvm.x86.avx512fp16.min.ph.256", "_mm256_min_ph"),
        ("llvm.x86.avx512fp16.max.ph.256", "_mm256_max_ph"),
        ("llvm.x86.avx512fp16.min.ph.512", "_mm512_min_ph"),
        ("llvm.x86.avx512fp16.max.ph.512", "_mm512_max_ph"),
        ("llvm.x86.avx512fp16.mask.min.sh.round", "_mm_mask_min_sh"),
        ("llvm.x86.avx512fp16.mask.max.sh.round", "_mm_mask_max_sh"),
        ("llvm.x86.sse41.phminposuw", "_mm_minpos_epu16"),
    ];

    #[test]
    fn the_x86_intrinsics_check_calls_every_intrinsic_the_eleventh_patch_adds() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0011")).unwrap().1;
        let check = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("patches/checks/x86-intrinsics.rs")).unwrap();
        let mut listed: Vec<&str> = PATCH_0011_INTRINSICS.iter().map(|(llvm, _)| *llvm).collect();
        listed.sort_unstable();
        assert_eq!(llvm_names(patch, '+'), listed, "the patch's added lines and PATCH_0011_INTRINSICS name different intrinsics");
        assert!(llvm_names(patch, '-').is_empty(), "0011 only adds: it changes no line an earlier patch or upstream has");
        for (llvm, rust) in PATCH_0011_INTRINSICS {
            assert!(check.contains(rust), "the check never calls {rust}, which lowers to {llvm}");
        }
    }

    /// A build reuses its patched source, and skips a patch only if it reverse-applies. A later patch that removes or
    /// changes a line an earlier one adds to the same file leaves the earlier one neither applicable nor reversible, and
    /// the next build of that source fails. Lines of a few characters (`} else {`) are too common to tell.
    #[test]
    fn no_patch_changes_a_line_an_earlier_patch_adds() {
        let lines = |patch: &str, sign: char| -> Vec<(String, String)> {
            let mut file = String::new();
            let mut out = Vec::new();
            for l in patch.lines() {
                if let Some(f) = l.strip_prefix("diff --git a/") {
                    file = f.split(' ').next().unwrap_or_default().to_owned();
                } else if l.starts_with(sign) && !l.starts_with("+++") && !l.starts_with("---") && l[1..].trim().len() > 10 {
                    out.push((file.clone(), l[1..].trim().to_owned()));
                }
            }
            out
        };
        for (i, (earlier, earlier_patch)) in PATCHES.iter().enumerate() {
            let added = lines(earlier_patch, '+');
            for (later, later_patch) in &PATCHES[i + 1..] {
                for (file, removed) in lines(later_patch, '-') {
                    assert!(
                        !added.contains(&(file.clone(), removed.clone())),
                        "{later} removes `{removed}` in {file}, which {earlier} adds: add new lines instead"
                    );
                }
            }
        }
    }
}
