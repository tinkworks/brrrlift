//! Patches brrrlift applies to upstream's source before it builds, each until upstream has it. A patch that is in the
//! source already is skipped, so one stays harmless after upstream merges it.

/// Each patch's name and its `git diff`, relative to rust-lang/rust's root.
pub(crate) const PATCHES: &[(&str, &str)] = &[
    // `_mm256_clmulepi64_epi128` and `_mm512_clmulepi64_epi128` (VPCLMULQDQ), lane by lane through the 128-bit
    // `pclmulqdq`. crc32fast takes them on a host with AVX2 or AVX-512 and VPCLMULQDQ, so png and zip aborted there.
    ("0001-pclmulqdq-256-512", include_str!("../patches/0001-pclmulqdq-256-512.patch")),
    // The x86 intrinsics Cranelift lacks that simee's desktop tests reach, and their siblings (24 names): the shifts by a
    // count in an xmm register (`_mm_srl_epi32` and the rest; tiny-skia calls it, and it aborted the run), `rcp.ps`,
    // `rsqrt.ps`, the 256-bit `min`/`max`/`cvt.ps2dq`/`vcvtps2ph`, and `pmul.hr.sw`. `patches/checks/x86-intrinsics.rs`
    // compares them with LLVM's.
    ("0002-x86-shifts-rcp-rsqrt-avx", include_str!("../patches/0002-x86-shifts-rcp-rsqrt-avx.patch")),
];

#[cfg(test)]
mod tests {
    use super::PATCHES;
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

    #[test]
    fn the_x86_intrinsics_check_names_every_intrinsic_the_second_patch_adds() {
        let patch = PATCHES.iter().find(|(name, _)| name.starts_with("0002")).unwrap().1;
        let check = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("patches/checks/x86-intrinsics.rs")).unwrap();
        for (llvm, rust) in [
            ("llvm.x86.sse2.psrl.d", "_mm_srl_epi32"),
            ("llvm.x86.sse2.psll.d", "_mm_sll_epi32"),
            ("llvm.x86.avx2.psra.d", "_mm256_sra_epi32"),
            ("llvm.x86.sse.rcp.ps", "_mm_rcp_ps"),
            ("llvm.x86.sse.rsqrt.ps", "_mm_rsqrt_ps"),
            ("llvm.x86.avx.min.ps.256", "_mm256_min_ps"),
            ("llvm.x86.avx.max.ps.256", "_mm256_max_ps"),
            ("llvm.x86.avx.cvt.ps2dq.256", "_mm256_cvtps_epi32"),
            ("llvm.x86.vcvtps2ph.256", "_mm256_cvtps_ph"),
            ("llvm.x86.avx2.pmul.hr.sw", "_mm256_mulhrs_epi16"),
        ] {
            assert!(patch.contains(llvm), "the patch does not handle {llvm}");
            assert!(check.contains(rust), "the check never calls {rust}, which lowers to {llvm}");
        }
    }
}
