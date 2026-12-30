# Changelog

User-visible changes, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format.

## [Unreleased]

### Changed

- `brrrlift cargo` and `env` leave every crate on LLVM by default, in cargo's own target directory, need no backend,
  and say so on stderr (brrrlift stays the wrapper, for the memory waits, and adds nothing to rustc's command line).
  No project measured built and tested faster on Cranelift for sure, and rok took up to 84% longer
  (`docs/ci-jobs.md`). `--tag`, which picks a backend, is an error without `--all-cranelift`.
- `brrrlift build` keys the source it fetches by the compiler's commit and the patches' hash, and fetches and patches
  it in a scratch directory renamed into place when complete: a changed patch no longer fails on a source an older
  one patched, and a stop halfway leaves nothing that looks like a source.

### Added

- Linux: `brrrlift cargo` and `brrrlift env` fit a build to its container's memory: a rustc waits until what that crate
  took last time fits, and one that the kernel kills for lack of memory runs once more, alone
  ([#31](https://github.com/tinkworks/brrrlift/issues/31)). `BRRRLIFT_MEMORY_BUDGET=off` turns it off.
- `brrrlift limits`: prints the memory limits it read and whether rustcs wait.
- `--all-cranelift` (`BRRRLIFT_ALL_CRANELIFT=1`): every crate on Cranelift, in `target/brrrlift`, as `brrrlift cargo`
  did before; except a crate whose bitcode LTO reads, which stays on LLVM, so an LTO profile builds instead of
  failing. A target directory of your own is marked with the mode that built it, and `brrrlift cargo` refuses to use
  it in the other. A build directory in cargo's config (`build.build-dir`) isn't used in this mode: the LLVM build's
  crates are there.

### Fixed

- After another backend is installed or built, `--all-cranelift` compiles every crate again, where cargo kept the code of
  the old one and nothing said so ([#43](https://github.com/tinkworks/brrrlift/issues/43)). The same backend's bytes stay
  fresh. The old crates stay beside the new ones; `brrrlift cargo` says when there are some, and how to remove them.
  A target directory takes 5 backends: `brrrlift cargo` refuses a sixth until it is cleaned. The command it names for
  that can be pasted into a shell, also for a path with a space
  ([#102](https://github.com/tinkworks/brrrlift/issues/102)), and on Windows into `cmd.exe`, except the one that
  sets `CARGO_TARGET_DIR` ([#116](https://github.com/tinkworks/brrrlift/issues/116)).
  The first `--all-cranelift` build with this version compiles everything once.
- `brrrlift cargo` or `env` inside a `brrrlift env` environment, or in a test that `brrrlift cargo` runs, no longer makes
  brrrlift its own inner wrapper, which started itself without end.
- Apple silicon: a program built with the backend catches panics and drops values as they pass, as on Linux
  ([#19](https://github.com/tinkworks/brrrlift/issues/19)). It needs build `-7` or later of the 1.99.1
  or 1.100.1 backend (`brrrlift install`), or one built with this version.
- macOS: backtraces of code the backend built name the right functions, files and lines, and lldb stops at a line and
  prints statics of simple types ([#39](https://github.com/tinkworks/brrrlift/issues/39)). It needs build `-8` or later, or one built
  with this version.
- Apple silicon: `no_std` programs with `panic = "abort"` build again, without a `rust_eh_personality` or with an empty one
  ([#44](https://github.com/tinkworks/brrrlift/issues/44)). Builds `-7` and `-8` broke them; it needs `-9` or later, or one
  built with this version.
- Linux: `no_std` programs with `panic = "abort"` build, without a `rust_eh_personality` or with an empty one, as on Apple
  silicon ([#52](https://github.com/tinkworks/brrrlift/issues/52)). It needs a build later than `-12` that has this fix, or
  one built with this version.
- gdb and lldb show structs, enums (`Option` too), unions, references, raw pointers, `Box`, `&str`, slices, trait
  objects, function pointers and atomics in a program built with the backend as in one built with LLVM, where they
  showed raw bytes or a bare pointer, and gdb loads rustc's pretty printers for `Vec`, `String`, `HashMap` and the rest
  ([#49](https://github.com/tinkworks/brrrlift/issues/49)). With `debug = 1` a program now has no types and no
  statics in its debug info, as on LLVM. It needs build `-11` or later, or one built with this version.
- gdb and lldb show arguments and local variables in an unoptimized program with full debuginfo built with the backend
  ([#36](https://github.com/tinkworks/brrrlift/issues/36)): the value, or that there is none. It needs a build that has
  patch 0008, or one built with this version.
- gdb and lldb show the variables that an `async` function, block or other coroutine keeps while it is suspended, also
  seen from inside its body ([#99](https://github.com/tinkworks/brrrlift/issues/99)). It needs build `-27` or later, or
  one built with this version.
- gdb and lldb show the values of arguments and local variables in an optimized program with full debuginfo built with the
  backend, where it can tell them, or that there is none
  ([#100](https://github.com/tinkworks/brrrlift/issues/100)). It needs a build later than `-27`, or one built with this
  version.
- gdb and lldb no longer show wrong values for what a coroutine captured at the first instructions of its body when it is
  resumed.
- gdb and lldb no longer show another value for a variable in a register at an instruction right before a call, a jump or
  the next statement, where the code has already put something else there
  ([#100](https://github.com/tinkworks/brrrlift/issues/100)). Builds up to `-27` can, also without optimizations. It needs a
  later build, or one built with this version.
- gdb and lldb no longer show another variable's value in generic functions of the standard library, or of another
  dependency built with optimizations, in an unoptimized program built with the backend: such a variable has none now
  ([#112](https://github.com/tinkworks/brrrlift/issues/112)). It needs a build later than `-30`, or one built with this
  version.
- `asm!` with a `sym` operand compiles on the backend ([#37](https://github.com/tinkworks/brrrlift/issues/37)). It needs a
  build made with this version. In `global_asm!` and naked functions, a `sym` naming a function that isn't exported from
  its codegen unit now fails at link time, where it was a compile error.
- `asm!` with a `label` block (asm goto) compiles on the backend
  ([#38](https://github.com/tinkworks/brrrlift/issues/38)). It needs build `-18` or later, or one built with this
  version.
- Linux: gdb no longer labels addresses in the backend's constants without a name `<.Ldata92>`
  ([#54](https://github.com/tinkworks/brrrlift/issues/54)). It needs a build that has patch 0010, or one built with this
  version.
- gdb and lldb show a closure's captured variables, a coroutine's state (`async` functions and blocks), which function a
  function item is, and the variant of an enum with a 128-bit tag such as `Option<u128>`, where they showed raw bytes
  ([#55](https://github.com/tinkworks/brrrlift/issues/55)). An enum whose variants differ only above the tag's low 32
  bits, or that has a niche in 128 bits (`Option<NonZeroU128>`), is still bytes. It needs a build later than `-18`, or
  one built with this version.
- gdb and lldb show an `i128` or `u128` argument or variable that is in registers, where they said it has no value
  ([#97](https://github.com/tinkworks/brrrlift/issues/97)). It needs a build later than `-24`, or one built with this
  version.
- aarch64: full debuginfo no longer makes an `&`, `|` or `^` of an `i128` or `u128` with a complement two instructions longer
  in an unoptimized program built with the backend ([#105](https://github.com/tinkworks/brrrlift/issues/105)). It needs
  a build with this version's patches.
- x86_64: a program that calls an AVX-512 or AVX512-FP16 `min` or `max` (`_mm512_min_ps`, `_mm_mask_min_ss`, `_mm_min_ph`
  and their siblings) or `_mm_minpos_epu16` no longer aborts on the backend
  ([#58](https://github.com/tinkworks/brrrlift/issues/58)). It needs a build that has patch 0011, or one built with this
  version.
- gdb and lldb show a `str`, slice or `dyn` that a closure captured, as on LLVM, where they said that it has no value
  ([#98](https://github.com/tinkworks/brrrlift/issues/98)). It needs a build later than `-25`, or one built with this
  version.

## [0.1.0] - 2026-12-21

First release.

### Added

- `brrrlift build`: builds upstream's `rustc_codegen_cranelift` at the commit the pinned stable compiler was built
  from, with `rustc-dev`, and installs it.
- `brrrlift install`: downloads the prebuilt backend for the toolchain from this repository's releases, checking its
  SHA-256.
- `brrrlift path`, `env` and `cargo`: use the installed backend, so every rustc call of a cargo command runs on
  Cranelift. Output goes to `target/brrrlift`.
