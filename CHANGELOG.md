# Changelog

User-visible changes, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.

## [Unreleased]

### Changed

- `brrrlift cargo` and `env` leave every crate on LLVM by default: `brrrlift cargo` runs cargo as it is, needs no
  backend, and says so on stderr. No project measured built and tested faster on Cranelift for sure, and rok took up
  to 84% longer (`docs/ci-jobs.md`); the default is never slower than LLVM.
- `brrrlift build` keys the source it fetches by the compiler's commit and the patches' hash, and fetches and patches
  it in a scratch directory renamed into place when complete: a changed patch no longer fails on a source an older
  one patched, and a stop halfway leaves nothing that looks like a source.

### Added

- `--all-cranelift` (`BRRRLIFT_ALL_CRANELIFT=1`): every crate on Cranelift, in `target/brrrlift`, as `brrrlift cargo`
  did before; except a crate whose bitcode LTO reads, which stays on LLVM, so an LTO profile builds instead of
  failing. A target directory of your own is marked with the mode that built it, and `brrrlift cargo` refuses to use
  it in the other.

## [0.1.0] - 2026-12-21

First release.

### Added

- `brrrlift build`: builds upstream's `rustc_codegen_cranelift` at the commit the pinned stable compiler was built
  from, with `rustc-dev`, and installs it.
- `brrrlift install`: downloads the prebuilt backend for the toolchain from this repository's releases, checking its
  SHA-256.
- `brrrlift path`, `env` and `cargo`: use the installed backend, so every rustc call of a cargo command runs on
  Cranelift. Output goes to `target/brrrlift`.
