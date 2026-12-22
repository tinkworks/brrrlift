# Changelog

User-visible changes, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.

## [0.1.0] - 2026-12-21

First release.

### Added

- `brrrlift build`: builds upstream's `rustc_codegen_cranelift` at the commit the pinned stable compiler was built
  from, with `rustc-dev`, and installs it.
- `brrrlift install`: downloads the prebuilt backend for the toolchain from this repository's releases, checking its
  SHA-256.
- `brrrlift path`, `env` and `cargo`: use the installed backend, so every rustc call of a cargo command runs on
  Cranelift. Output goes to `target/brrrlift`.
