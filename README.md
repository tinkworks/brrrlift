# brrrlift

Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.

Upstream's backend, [`rustc_codegen_cranelift`](https://github.com/rust-lang/rustc_codegen_cranelift), ships
only as a nightly rustup component. brrrlift builds it from the exact rust-lang/rust commit your pinned stable
compiler was built from, links it against that compiler's `rustc-dev`, and loads it into that compiler. No fork: the
source is upstream's, at the commit `rustc -vV` names, plus the few patches in `patches/`.

## What it buys

Measured on simee (`auto-mobile-oss/simee` at `5a0a56b9c992`, 52 crates, 4 vCPU Xeon VM, median of 3, fresh
target dir each, 2026-12-19; method and every run in tinkworks/mek's `docs/brrrlift.md`,
[mek#359](https://github.com/tinkworks/mek/issues/359)):

| Step | LLVM | Cranelift |
| --- | --- | --- |
| Clean `cargo build --workspace` | 195.9 s | 144.0 s (-26.5%) |
| First `cargo nextest run --no-run` | 344.2 s | 251.9 s (-26.8%) |
| One-line change, rebuild | 6.9 to 25.4 s | within noise |
| `cargo check`, clippy | unchanged: no code is generated | |

It pays where much code is generated: cold builds and first test builds. Not the incremental loop. In CI it did not
pay: the tests run slower than the build got faster.

## In CI

Which of the slowest CI jobs should run on Cranelift? None. Median of 3 alternating runs of each, a fresh target
directory each, on a 4 vCPU Xeon VM, x86_64 Linux, 2026-12-20; the commands, every run, the machine and the tests
compared by name are in [`docs/ci-jobs.md`](docs/ci-jobs.md), and `scripts/measure-job.sh` reproduces a run:

| Job | Build and tests, LLVM | Cranelift | Tests that fail only on Cranelift |
| --- | --- | --- | --- |
| simee, Post-merge desktop Linux (x86_64) | 1735 s | 2318 s (+34%): build -52%, tests +121% | none |
| simee CI, every workspace test | 487 s | 514 s (+6%): build -14%, tests +58% | none |
| pgmig, nextest | 745 s | 800 s: no gain shown, the runs overlap | none |
| spectra, Linux nextest | 414 s | 420 s: no gain shown, the runs overlap | 1, a 30 ms deadline that a backtrace overruns |
| tot, Properties | 606 s | 719 s (+19%): tests +20% | none |

arm64 was not measured (the VM is x86_64): the commands for a hosted arm64 runner are in `docs/ci-jobs.md`. Cranelift
saves build time only where the profile makes LLVM optimize (simee's desktop dependencies at `opt-level = 2`); with
`opt-level = 0` throughout, the build is a wash. Its code is slower in every test run. A Cranelift target directory is
1.2 to 2.4 times an LLVM one.

## Memory

Does a build need more memory on Cranelift? Not on the two workspaces measured: the job count moved the peak far more
than the back end did. At the same settings, Cranelift's build peaked at 0.89 to 1.00 times LLVM's anon memory; on the
crate with the largest rustc, rust-analyzer's `hir_ty`, that rustc took 1056 MiB against 1101 MiB (**0.96**). The
largest link took more, 1.11 to 1.14 times, and so did some crates: `intern` 1.17 to 1.19 times. Going from one job to four raised the build's peak 1.7 to 2.4 times on both back ends, while the largest single
rustc grew 0 to 10%. Median of 3 alternating cold builds, on a 4 vCPU Xeon VM, x86_64 Linux, 3.85 GiB, 2026-12-22,
rustc 1.100.1 and backend build `rustc-1.100.1-5`; every run, the commands and the uncertainty are in
[`docs/memory.md`](docs/memory.md). In rust-analyzer's checkout at `f7b00e7`, with the backend installed:
`MEASURE_JOBS="1 default" MEASURE_CGUS="256 16" python3 scripts/measure-memory.py matrix 'cargo build --locked -p
rust-analyzer'`.


| Build, codegen-units 256 | Build peak (anon), 1 job | 4 jobs | Largest rustc | Largest link |
| --- | --- | --- | --- | --- |
| rust-analyzer, LLVM | 934 MiB | 1687 MiB | 1101 MiB | 1333 MiB |
| rust-analyzer, Cranelift | 900 MiB | 1600 MiB | 1056 MiB | 1504 MiB |

That is two workspaces with their dependencies at `opt-level = 0`, built with `cargo build`, and none of them failed:
it does not reproduce a build killed only on Cranelift, and says nothing yet of `opt-level = 2` dependencies or of many
test binaries linked at once.

Until brrrlift fits a build to its limits ([#31](https://github.com/tinkworks/brrrlift/issues/31)), a CI job should
give the build a memory limit and a job count that fits it:

1. Run the job in a container with a memory limit and no swap (`docker run --memory 6g --memory-swap 6g`), so a build
   that doesn't fit fails alone, not the machine.
2. Measure the job's own build once, at one job and at the default, under that limit, on the runner type:
   `MEASURE_MEMORY_MAX=6G MEASURE_JOBS="1 default" MEASURE_CGUS=256 python3 scripts/measure-memory.py matrix '<the
   job's cargo command>'`.
3. Keep a quarter of the limit free and take the largest `CARGO_BUILD_JOBS` that fits: at one job the build needs its
   one-job peak, and each job beyond the first adds about (default peak − one-job peak) / (CPUs − 1): 210 to 250 MiB
   on rust-analyzer. That is a straight line from one job to four; two and three jobs were not measured, so check the
   number you pick with one more run. If even one job doesn't fit, the limit is too small for the build, on either
   back end.

## Use

```bash
cargo binstall brrrlift            # or: cargo install brrrlift (from 0.1.0)
cd your-repo                       # its rust-toolchain.toml picks the compiler
brrrlift install                   # prebuilt backend for a stable toolchain, SHA-256 checked
brrrlift build                     # or build it here from source (needs git; ~2.5 min on 4 vCPU)
brrrlift cargo build --workspace   # cargo, with every rustc call on Cranelift
brrrlift cargo nextest run
```

```console
$ brrrlift build
/home/u/.cache/brrrlift/1.99.1-58cf8f9c3/x86_64-unknown-linux-gnu/librustc_codegen_cranelift.so
$ brrrlift cargo build --workspace
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 25s
$ readelf -p .comment target/brrrlift/debug/simee | grep cranelift
  [    2e]  rustc version 1.99.1 (58cf8f9c3 2026-10-13) with cranelift 0.134.0
```

| Command | |
| --- | --- |
| `brrrlift build [--toolchain T] [--out DIR]` | fetches only `compiler/rustc_codegen_cranelift` at the compiler's commit (about 10 MB, a second), applies `patches/`, adds `rustc-dev` and `llvm-tools`, builds it (with `unwinding` on Linux and Apple silicon), compiles and runs a smoke program (which catches a panic where it unwinds), installs it. `--out` also writes the release asset and its `SHA256SUMS` line |
| `brrrlift install [--toolchain T] [--tag TAG]` | downloads the newest build for the toolchain from this repository's releases (or `TAG`, such as `rustc-1.100.1-5`), checks the SHA-256, installs it |
| `brrrlift path [--tag TAG]` | the installed backend for this directory's compiler: the newest build installed, or `TAG` |
| `brrrlift env [--tag TAG]` | the `NAME=value` environment that makes cargo use it, for CI and other tools |
| `brrrlift cargo [--tag TAG] ARGS...` | runs cargo with that environment |

How `cargo` uses it: brrrlift sets itself as `RUSTC_WRAPPER` and adds `-Zcodegen-backend=<backend>` to each rustc
call, with `RUSTC_BOOTSTRAP=1` for rustc only (cargo and build scripts still see a stable compiler). A
`RUSTC_WRAPPER` you already had (sccache) still runs, inside it. Your `RUSTFLAGS` and `.cargo/config.toml`
rustflags are untouched. Output goes to `target/brrrlift` unless `CARGO_TARGET_DIR` is set, so switching between
LLVM and Cranelift never rebuilds the other.

Backends install under `$BRRRLIFT_HOME`, else `$XDG_CACHE_HOME/brrrlift`, else `~/.cache/brrrlift`, by compiler
(release and commit), host and release tag, so two builds of one backend sit side by side. `path`, `env` and `cargo`
use the newest build installed (one `brrrlift build` made here counts as the oldest) unless given `--tag`. Releases: `$BRRRLIFT_RELEASES` (default this repository's GitHub releases).

## Exit codes

| Code | |
| --- | --- |
| 0 | done |
| 1 | a step failed (rustup, git, the build, the smoke program, a SHA-256 mismatch) |
| 2 | no backend for this compiler: none installed, no release has it, or it is not a stable release (`build` it) |
| other | `brrrlift cargo` returns cargo's own code |

## Releases

[`toolchains.txt`](toolchains.txt) lists the stable toolchains with a published backend.
`.github/workflows/backends.yml` builds each on x86_64 Linux, aarch64 Linux and Apple silicon macOS, compiles and
tests a crate with it, and publishes it as a new release. Add a line when a repository moves its pin.

**A published file never changes.** Others pin these files by SHA-256, so a rebuild is a new release under a new tag,
and no run uploads over an existing one:

| Tag | |
| --- | --- |
| `rustc-1.100.1` | the first build of 1.100.1's backend |
| `rustc-1.100.1-2`, `-3`, ... | each rebuild, in order |

`rustc-1.99.1` and `rustc-1.100.1` were replaced in place on 2026-12-20, and they can be again: re-running an old
`Backends` run, or dispatching from an old branch, uses that run's own workflow file, which uploads over the files. Only
builds `-2` and up are made by the workflow that never replaces a file, so **pin those**. The first release of this
change publishes `rustc-<version>-2`. Every brrrlift already out reads `rustc-<version>` and keeps working. A new one
takes the newest build, so a rebuild reaches `brrrlift install` and nothing that pinned a tag.

Build numbers are the newest published release or git tag plus one: there is no input to name one. Published releases
and their tags are never deleted: `brrrlift install` finds the newest build by walking up from build 1, so a deleted
one in the middle would hide every later build. The workflow refuses to publish while any number up to the newest
(releases and tags together) has no published release, and names it.

A release is a draft until all its files and its `SHA256SUMS` are uploaded, and only then published, so a run that
stops half way leaves a draft: downloads can't see it, `brrrlift install` doesn't offer it, and the next run replaces
that draft. To see what a run would publish, run the workflow with `dry_run`: it builds and tests everything and
prints the tag and the files, and creates nothing.

### Pin a file

Name the tag, and the SHA-256 of the file for each host, from that release's `SHA256SUMS`:

```bash
tag=rustc-1.100.1-5
curl -fsSL "https://github.com/tinkworks/brrrlift/releases/download/$tag/SHA256SUMS"
# <sha256>  librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
url=https://github.com/tinkworks/brrrlift/releases/download/$tag/librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
curl -fsSL -o backend.so "$url" && echo "<sha256>  backend.so" | sha256sum -c -
brrrlift install --tag "$tag"    # or let brrrlift fetch and check it, then `brrrlift cargo --tag "$tag" ...`
```

Pin a tag `-2` or later, for 1.99.1 and 1.100.1 `-5` or later (on Apple silicon `-8`: `-7` is the first that catches panics, `-8` the first with right backtraces, `-9` the first that builds `no_std` programs with `panic = "abort"`), never "the newest". Their builds `-2` to `-4` can't be replaced either, but lack the x86 patch (0002), so a program that uses
one of its instructions stops, or gets a wrong `min` or `max` for NaN and zeros; a pin that follows `rustc-<version>` alone gets build 1, which can still be replaced as above.

### Immutable releases (the owner's step)

Not turned on yet. In the repository: Settings, General, Releases, "Enable release immutability" (an organization
can set it for all its repositories); this was read from GitHub's documentation, not checked on this repository.
It applies to releases published after it is on, and adds what the workflow can only promise: a published release's
assets can't be changed or deleted, its tag can't be moved or deleted and can't be reused, even by someone with write
access or after the repository is recreated, and each release gets an attestation of its tag, commit and files
(`gh release verify`). The workflow already creates a draft, uploads, then publishes, which is the order immutable
releases need. Releases that exist now were published before the setting, so they stay as they are.

## Limits

- **Unwinding** is upstream's experimental `unwinding` feature, which brrrlift turns on (upstream leaves it off for
  its compile time; simee's clean build took 85.7 s with it and 85.9 s without, one run each on a 4 vCPU Linux VM,
  2026-12-20). With it, tests that catch a panic pass, on Linux and on Apple silicon. Apple silicon needs a
  backend with patch 0004 (`-7` or later) and a clean target folder: delete `target/brrrlift` after installing it,
  because cargo doesn't rebuild when only the backend changes. With an earlier build (`-6` and before) a panic goes past its `catch_unwind` and drops
  nothing on the way, and where no code built by LLVM catches it, the program aborts ("failed to initiate panic, error
  5"). On an Intel Mac, which no release is for, unwinding stays off (upstream writes no unwind tables there), and
  Windows can't unwind under cg_clif at all.
- A **`no_std` program with `panic = "abort"`** builds on Apple silicon with `-9` or later, and with `-6` and before. `-7`
  and `-8` name the function `rust_eh_personality` in every object: a program that has none doesn't link, and one with
  the usual empty stub makes the backend panic with `IncompatibleSignature`
  ([#44](https://github.com/tinkworks/brrrlift/issues/44)). From `-9` on, an object built with `panic = "abort"` names it
  only if it calls something that can still unwind, such as an `extern "C-unwind"` function, as LLVM's do. A crate that
  defines the stub and is built with `panic = "unwind"` still makes the backend panic. On Linux the backend still fails
  in both ways: use LLVM for such a program there.
- Deep recursion can overflow a stack that is enough for LLVM's code: one round of a recursion in nagz took 1616 bytes on
  the backend and 1248 on LLVM (debug build, Apple silicon, 2026-12-22, from `otool -tV` on both test binaries), so its
  test in a 1.5 MiB thread overflows. A larger stack (`RUST_MIN_STACK`, or `Builder::stack_size`) is the fix.
- On Apple silicon `scripts/check-panics.sh` compares a program that catches panics in some 30 ways with LLVM's, builds a
  `no_std` crate with `panic = "abort"` as a program, a staticlib in a C program and a library in a std program, and runs
  for each Mac backend before it is published. A panic can't start in or cross inline assembly (upstream's limit).
- brrrlift carries five patches until upstream has them (`patches/`). One is for Apple silicon: the unwind tables in the
  form Apple's linker takes, which with `panic = "abort"` name `rust_eh_personality` only where LLVM's objects do (0004).
  Two, a call's line in a backtrace (0003) and debug info on macOS (0005), are under "Inline asm, backtraces and debuggers" below. Two are for x86: the 256- and 512-bit `pclmulqdq` intrinsics,
  without which crc32fast (png, zip) aborted on a host with VPCLMULQDQ, and 24 more x86 intrinsics (the shifts by a
  count in a register, `rcp`, `rsqrt` and the 256-bit `min`, `max`, `cvt.ps2dq` and `vcvtps2ph`), without which
  a desktop app's tests aborted in `_mm_srl_epi32`. The latter (0002) makes upstream's 128-bit `min` and `max` return
  x86's answer for NaN and ±0 (the second operand), not Cranelift's `fmin`/`fmax`. `patches/checks/x86-intrinsics.rs`
  compares every lane of each with LLVM's, bit for bit, `min` and `max` with NaN and ±0 in both orders; `rcp` and
  `rsqrt` return the exact quotient, not the hardware's approximation, and are only held to its error bound on
  normal inputs (on a subnormal input, and for `rcp` a result too small to be normal, they differ from the hardware).
  Other `std::arch` intrinsics may still be missing: such code aborts naming the intrinsic, and the abort takes the
  whole test binary, with every test after it.
- Tests that time a panic closely can fail: Cranelift's binaries are bigger (2.6 times, for spectra's daemon tests), and the
  first backtrace of a process reads all of it (spectra's 30 ms deadline, `docs/ci-jobs.md`). `RUST_BACKTRACE=0` is the fix.
- **Inline asm, backtraces and debuggers**: `Backends` tests them against LLVM for 1.99.1 and 1.100.1 on each host it
  builds: x86_64 Linux, aarch64 Linux and Apple silicon macOS (first run 2026-12-22). gdb is tested on x86_64 Linux
  only, lldb on macOS only.
  - `asm!` gives LLVM's results with inputs, outputs, `inout` and `lateout`, fixed and scratch registers,
    `clobber_abi("C")`, `options(pure, nomem, nostack, preserves_flags, readonly, att_syntax)` (`att_syntax` on x86_64
    only) and `const` operands, at opt-level 0 and 3, and so do `global_asm!` and naked functions, on all three hosts
    (`patches/checks/asm.sh`). Two forms don't compile: `sym` operands, which upstream has behind a feature brrrlift
    doesn't turn on yet ([#37](https://github.com/tinkworks/brrrlift/issues/37)), and `label` blocks (asm goto,
    [#38](https://github.com/tinkworks/brrrlift/issues/38)).
  - On Linux, a panic's backtrace, and a captured one, name LLVM's functions, files, lines and columns, through
    generic functions, closures, a trait object, a `Drop`, a dependency and a chain of calls over several lines, with
    full debuginfo (all four compared) and with line tables only (files, lines and columns)
    (`patches/checks/backtrace.sh`). A call's line is patch 0003's: without it the backend named the line a call
    expression starts on, so `.collect()` at the end of a chain got the chain's first line, and a method call its
    receiver's column ([#35](https://github.com/tinkworks/brrrlift/issues/35)). Builds up to `-5` of 1.99.1 and
    1.100.1 lack it.
  - On macOS the same holds with patch 0005, in one and in 16 codegen units, with cargo's debuginfo setting there
    (`split-debuginfo = "unpacked"`) and with a dSYM (`"packed"`). With `"off"`, as on LLVM, functions
    compiled with the program's own crate have names and no lines; those in a dependency's `.rlib` keep their lines.
    Builds up to `-7` of 1.99.1 and 1.100.1 lack the patch: their backtraces name wrong functions and
    lines, or none ([#39](https://github.com/tinkworks/brrrlift/issues/39)). Where rustc itself has inlined a call
    (some of std's in dev builds, more in optimized ones), the backend's debug info doesn't say so: LLVM shows a frame
    for each function, the backend one, with the outer function's name and the inlined function's line.
  - lldb breaks on a line, steps over and into calls, `finish`es with the returned value and walks the stack as on LLVM,
    with `"unpacked"` and `"packed"` (`patches/checks/lldb.sh`). It prints statics that are numbers, `bool`s, `char`s, or
    arrays or tuples of those; a struct or an enum (so an atomic or an `Option` too) shows as raw bytes, and a `&str` or
    a slice as a bare pointer, where LLVM's show their fields. Stepping past a function's closing
    brace can take one `next` more than on LLVM.
  - gdb breaks on a line, steps over and into calls, `finish`es with the returned value and walks the stack as on LLVM
    (`patches/checks/debugger.sh`). Neither debugger shows arguments or local variables: the backend writes no
    debuginfo for them ([#36](https://github.com/tinkworks/brrrlift/issues/36)).
- `opt-level` overrides do less: Cranelift's optimizer is not LLVM's.
- Windows hosts: the names are there, the build has not been run.
- Keep shipped artifacts on LLVM.
