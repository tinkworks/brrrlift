//! Patches brrrlift applies to upstream's source before it builds, each until upstream has it. A patch that is in the
//! source already is skipped, so one stays harmless after upstream merges it.

/// Each patch's name and its `git diff`, relative to rust-lang/rust's root.
pub(crate) const PATCHES: &[(&str, &str)] = &[
    // `_mm256_clmulepi64_epi128` and `_mm512_clmulepi64_epi128` (VPCLMULQDQ), lane by lane through the 128-bit
    // `pclmulqdq`. crc32fast takes them on a host with AVX2 or AVX-512 and VPCLMULQDQ, so png and zip aborted there.
    ("0001-pclmulqdq-256-512", include_str!("../patches/0001-pclmulqdq-256-512.patch")),
    // The x86 intrinsics Cranelift lacks that simee's desktop tests reach, and their siblings (24 names): the shifts by a
    // count in an xmm register (`_mm_srl_epi32` and the rest; tiny-skia calls it, and it aborted the run), `rcp.ps`,
    // `rsqrt.ps`, the 256-bit `min`/`max`/`cvt.ps2dq`/`vcvtps2ph`, and `pmul.hr.sw`. It also gives upstream's 128-bit
    // `min.ps`/`max.ps` x86's answer for NaN and ±0. `patches/checks/x86-intrinsics.rs` compares them with LLVM's.
    ("0002-x86-shifts-rcp-rsqrt-avx", include_str!("../patches/0002-x86-shifts-rcp-rsqrt-avx.patch")),
];

/// The first 12 hex digits of a SHA-256 of every patch's name and text, in order: what `brrrlift build` keys the
/// patched source with, so a source is only ever reused with the patches it was patched with.
pub(crate) fn hash() -> String {
    hash_of(PATCHES)
}

fn hash_of(patches: &[(&str, &str)]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut h = Sha256::new();
    for (name, patch) in patches {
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
        assert_eq!(super::hash(), hash_of(PATCHES));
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
}
