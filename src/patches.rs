//! Patches brrrlift applies to upstream's source before it builds, each until upstream has it. A patch that is in the
//! source already is skipped, so one stays harmless after upstream merges it.

/// Each patch's name and its `git diff`, relative to rust-lang/rust's root.
pub(crate) const PATCHES: &[(&str, &str)] = &[
    // `_mm256_clmulepi64_epi128` and `_mm512_clmulepi64_epi128` (VPCLMULQDQ), lane by lane through the 128-bit
    // `pclmulqdq`. crc32fast takes them on a host with AVX2 or AVX-512 and VPCLMULQDQ, so png and zip aborted there.
    ("0001-pclmulqdq-256-512", include_str!("../patches/0001-pclmulqdq-256-512.patch")),
];
