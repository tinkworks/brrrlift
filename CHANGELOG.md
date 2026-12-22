# Changelog

User-visible changes, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.

## [Unreleased]

### Fixed

- Apple silicon: a program built with the backend catches panics and drops values as they pass, as on Linux
  ([#19](https://github.com/tinkworks/brrrlift/issues/19)). It needs a backend built with this version.
- macOS: backtraces of code the backend built name the right functions, files and lines, and lldb stops at a line and
  prints statics ([#39](https://github.com/tinkworks/brrrlift/issues/39)). It needs a backend built with this version.

## [0.1.0] - 2026-12-21

First release.

### Added

- `brrrlift build`: builds upstream's `rustc_codegen_cranelift` at the commit the pinned stable compiler was built
  from, with `rustc-dev`, and installs it.
- `brrrlift install`: downloads the prebuilt backend for the toolchain from this repository's releases, checking its
  SHA-256.
- `brrrlift path`, `env` and `cargo`: use the installed backend, so every rustc call of a cargo command runs on
  Cranelift. Output goes to `target/brrrlift`.
