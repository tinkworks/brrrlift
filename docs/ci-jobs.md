# Which CI jobs should run on Cranelift

The question ([tinkworks/rust-build#325](https://github.com/tinkworks/rust-build/issues/325), "Backend"): how much does
brrrlift save on the slowest cold Rust test builds in CI, and do the tests still pass?

**Answer: no job gains, so none should use it today.** Cranelift cut the build of every job that optimizes its
dependencies, and slowed every job's tests by more than that saved, except where nothing was saved to begin with.
After patch 0002, no test that passes on LLVM fails on Cranelift, except one timing test in spectra.

| Job (repository, toolchain) | Build, LLVM to Cranelift | Tests, LLVM to Cranelift | Build and tests | Tests that fail only on Cranelift | Use brrrlift? |
| --- | --- | --- | --- | --- | --- |
| simee, Post-merge desktop Linux, x86_64 (1.99.1) | 874.8 s to 419.8 s (-52.0%) | 860.6 s to 1897.9 s (+120.5%) | 1735.4 s to 2317.7 s (**+33.6%**) | none (1790 of 1790 pass; 940 more were lost to one abort before patch 0002) | No |
| simee, Post-merge desktop Linux, arm64 | not measured | not measured | not measured | not measured | Unknown: commands below |
| simee CI, every workspace test (1.99.1) | 355.9 s to 307.2 s (-13.7%) | 130.6 s to 206.0 s (+57.7%) | 486.5 s to 513.6 s (**+5.6%**) | none (13234 of 13234 pass) | No |
| pgmig, nextest (1.100.1) | 93.3 s to 104.2 s (+11.7%) | 652.1 s to 695.9 s (+6.7%) | 745.4 s to 800.1 s (**no gain shown**: the runs overlap) | none (898 of 898 pass) | No |
| spectra, Linux nextest (1.99.1) | 325.1 s to 317.7 s (-2.3%) | 90.6 s to 102.6 s (+13.2%) | 414.4 s to 420.3 s (**no gain shown**: the runs overlap) | 1: `daemonjvm::tests::a_hung_or_panicking_list_collection_is_an_error_and_the_next_call_collects_again` | No |
| tot, Properties (1.99.1) | 24.9 s to 23.1 s (-7.2%) | 578.2 s to 696.2 s (+20.4%) | 605.5 s to 719.2 s (**+18.8%**) | none (53 of 53 pass) | No: the property tests are the loser, as expected |

Median of 3 runs each, alternating, a fresh target directory each, 2026-12-20, on one machine (below). The medians of
the per-run sums are the "Build and tests" column. Every run is in the next section. For pgmig and spectra the runs
with and without Cranelift overlap (pgmig 549.6 to 759.0 s against 692.8 to 981.5 s, spectra 387.7 to 499.7 s against
368.7 to 457.5 s), so the difference of the medians is not a cost: those two show no gain, and no measurable loss.

## Why

- **Cranelift saves build time only where LLVM was asked to optimize.** simee's desktop `ci` profile builds every
  dependency at `opt-level = 2` (`[profile.dev.package."*"]`), which is most of its 875 s; Cranelift has no such
  passes, so those crates cost half. spectra, pgmig and tot build everything at `opt-level = 0`, where LLVM is already
  fast and Cranelift is a wash (-2%, +12%, -7%, all inside the run-to-run spread).
- **Cranelift's code is slower, and the tests pay for it.** Where the dependencies were optimized, the gap is wide: the
  desktop binary's 1772 unit tests took 241 s and 199 s on LLVM and 1119 s and 1138 s on Cranelift (runs 1 and 2, from
  `cargo test`'s own "finished in"); its other test binaries moved from -18% to +115%. At `opt-level = 0` on both sides
  it is +7% to +58%. tot's property tests, which are all test time (578 s of 606 s), +20%.
- **The build saving is smaller in CI than here.** These are cold builds. CI restores a dependency cache, so the build
  it repeats is shorter, and the test time that Cranelift adds is the same.

An experiment, not a feature: the same desktop job where only `opt-level = 0` crates go to Cranelift (a wrapper inside
brrrlift's that drops `-Zcodegen-backend` from a rustc call whose arguments say `opt-level=1`, `2`, `3`, `s` or `z`,
`scripts/o0-only-wrapper.sh`, used as `RUSTC_WRAPPER=scripts/o0-only-wrapper.sh brrrlift cargo ...`: brrrlift keeps a
wrapper you had as the inner one). Build 762.9 s (-12.8%), tests 789.8 s (-8.2%), together 1552.7 s (-10.5%), 3 runs,
every one of them below every LLVM run's sum (1664.7 s at least). That is probably noise: the 3 runs came after all
the others, one after another, not alternating with LLVM runs, on a machine that drifts (below), and the test part
can't be a gain, since Cranelift's code is not faster. It is the only configuration measured here that seemed to save
anything; it is not worth a job's extra moving parts, and it is not built into brrrlift (follow-up issue).

## Machine, commands, dates

All runs: 2026-12-20, one VM: x86_64, 4 vCPU Intel Xeon @ 2.20 GHz, Linux 6.1, 20 GB disk. RAM was 3 GB when the
session started and 8 GB when I looked again after the tot runs (the change wasn't recorded when it happened). The 400 MB hash check below stayed between 2.3 s and 3.8 s (one 4.7 s, spectra's first Cranelift run; the first two pgmig runs have none), so the
CPU did not change. Not the CI runner: pgmig's `corpus` test took 470 to 660 s here against about 105 s on CI, so this
VM is up to 4 times slower on that test, and its nextest `slow-timeout` for `corpus` was raised (6 to 20 periods) in a
copy of the config for these runs, for both backends. No other change to any job's commands.

Each run: `scripts/measure-job.sh <llvm|clif> <run> '<build command>' '<test command>'` (this repository), in the
directory the CI step runs in. A fresh target directory, deleted after. The build command is the CI command with
`--no-run`; the test command is the CI command, which then finds everything built. Under `clif` the commands start
with `brrrlift cargo`. brrrlift at `main` as of `60a900f`, with patch 0002 for the two simee jobs; pgmig, spectra and tot ran before
patch 0002 existed and were not rerun (it only adds intrinsics; those three did not abort on one). The toolchains installed with `rustup
toolchain install <version> --profile minimal` and nothing else (`rustc-dev` is needed to build the backend, not to
use it). simee's jobs link with mold, as CI does (`CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=scripts/ci/mold-cc.sh`),
and `cargo fetch --locked` ran first.

| Job | Repository at | Build command | Test command | Toolchain |
| --- | --- | --- | --- | --- |
| simee desktop | `auto-mobile-oss/simee` `c9192f6`, in `desktop/` | `cargo test --locked --profile ci --no-run` | `cargo test --locked --profile ci --no-fail-fast` | 1.99.1 |
| simee workspace | the same, at the root | `cargo nextest run --locked --workspace --features simee/openh264,simee/hevc,simee/vp9,simee/av1 --cargo-profile ci --hide-progress-bar --test-threads 8 --no-run` | the same without `--no-run`, with `--no-fail-fast` | 1.99.1 |
| pgmig | `tinkworks/pgmig` `6783ad5` | `cargo nextest run --locked --workspace --cargo-profile ci --profile ci --config-file <copy> -E "all()" --no-run` | the same without `--no-run` | 1.100.1 |
| spectra | `tinkworks/spectra` `3d1fbca7`, the Linux job `test-linux` | `cargo nextest run --locked --cargo-profile ci --profile ci --hide-progress-bar --no-tests=warn --no-run` | the same without `--no-run` | 1.99.1 |
| tot | `tinkworks/tot` `65b1dc8` | `cargo test --locked --workspace --lib --profile ci --no-run` | `cargo test --locked --workspace --lib --profile ci --no-fail-fast -- props model`, with `PBT_SEED=12345 PBT_MAX_RUNS=50000 PBT_FAILURE_DIR=none` (the workflow's own `PBT_MAX_RUNS`; its seed is random) | 1.99.1 |

`--no-fail-fast` is added where the CI command lacks it, so that a failing test doesn't hide the ones after it. The
spectra step is one of two with "nextest" in the issue's table: the macOS one (`test`) wasn't measured, there is no
Mac here. The workflow's `cargo-cold-retry.sh` wrapper (a retry for a corrupt cache) was left out.

### Every run, in seconds

(`ci-jobs-runs.tsv` has the same runs with exit codes, target sizes, the hash check and when they finished; `clif` there is Cranelift, `mixed` the experiment. An empty hash check is a run before it was added.)

| Job | Backend | Build | Tests |
| --- | --- | --- | --- |
| simee desktop | LLVM | 1025.8, 827.5, 874.8 | 1030.3, 837.2, 860.6 |
| simee desktop | Cranelift | 419.8, 409.3, 422.8 | 1897.9, 1956.8, 1837.0 |
| simee desktop | Cranelift for `opt-level = 0` crates only | 793.4, 755.1, 762.9 | 795.3, 767.5, 789.8 |
| simee workspace | LLVM | 349.7, 375.4, 355.9 | 131.3, 130.6, 130.6 |
| simee workspace | Cranelift | 307.9, 307.2, 305.8 | 205.7, 212.1, 206.0 |
| pgmig | LLVM | 82.3, 94.6, 93.3 | 467.3, 664.4, 652.1 |
| pgmig | Cranelift | 68.9, 121.0, 104.2 | 623.9, 860.5, 695.9 |
| spectra | LLVM | 325.1, 331.3, 297.1 | 174.6, 83.1, 90.6 |
| spectra | Cranelift | 336.9, 317.7, 268.8 | 120.6, 102.6, 99.9 |
| tot | LLVM | 27.3, 24.7, 24.9 | 578.2, 576.3, 599.4 |
| tot | Cranelift | 23.0, 28.2, 23.1 | 696.2, 767.7, 650.6 |

The runs alternated LLVM, Cranelift, in that order, except: simee workspace (Cranelift first), simee desktop's first
LLVM run came before patch 0002 existed (an earlier Cranelift run of that job, without the patch, aborted: below), and
pgmig's third LLVM run was repeated after the third Cranelift run (the first try was lost to an edit of the script
while it ran). The mixed runs followed the others, not alternating. The machine drifts: pgmig's LLVM tests ran 467 s once
and 652 to 664 s twice, so a single pair means little and these are medians. spectra's first LLVM test run (174.6 s) was
the cold file cache.

## Tests, compared by name

Every test's result was taken from the logs of every run (`PASS`, `FAIL`, ...) and compared by name between LLVM and
Cranelift, over all three runs of each.

| Job | Tests | Differing |
| --- | --- | --- |
| simee desktop | 1790 passed, 5 ignored, on both | none (with patch 0002) |
| simee workspace | 13234 passed on both | none |
| pgmig | 898 passed on both | none |
| spectra | 4825: 4825 pass on LLVM, 4824 on Cranelift | 1, every run |
| tot | 53 passed on both | none |

### simee desktop: an abort that hid 940 tests (fixed: patch 0002)

The first Cranelift run of that job, before the patch (449.2 s build, 1065.9 s of tests, `cargo test` exit 101), lost every test after one:

```
thread 'popout::tests::a_pop_outs_sheet_covers_and_dims_its_sidebar' panicked at library/core/src/panicking.rs:225:5:
llvm.x86.sse2.psrl.d is not yet supported.
thread caused non-unwinding panic. aborting.
  process didn't exit successfully: `simee_desktop-6f47aef9953f6bd6` (signal: 6, SIGABRT: process abort signal)
```

`cargo test` runs a test binary in one process, so the abort ended `simee-desktop`'s 1795 unit tests at 855 (940 names
missing from the Cranelift side). Cranelift doesn't stop at a missing x86 intrinsic when it compiles: it emits a trap
that prints this at run time. So the complete list came from the build: every "is not yet supported" string in the
built desktop binaries, nine intrinsics: `sse2.psrl.d`, `sse2.psll.d`, `sse.rsqrt.ps`, `sse.rcp.ps`, `vcvtps2ph.256`,
`avx2.pmul.hr.sw`, `avx.min.ps.256`, `avx.max.ps.256` and `avx.cvt.ps2dq.256`.

Reduced to four lines. `_mm_srl_epi32` is what tiny-skia's `u32x4` right shift calls (tiny-skia 0.12.0 is in simee's
`Cargo.lock`; I did not trace which crate the abort came from):

```rust
use std::arch::x86_64::*;
fn main() {
    let r = unsafe { _mm_srl_epi32(_mm_set1_epi32(256), _mm_cvtsi32_si128(4)) };
    println!("{}", unsafe { _mm_cvtsi128_si32(r) });
}
```

LLVM prints `16`. The backend without the patch aborts (exit 134) with the message above. With it, `16`.

`patches/0002-x86-shifts-rcp-rsqrt-avx.patch` adds the nine and their siblings (24 names: the shifts by a count for
every lane width at 128 and 256 bits, `rcp`/`rsqrt` at both widths). It also fixes upstream's 128-bit `min.ps` and
`max.ps`, which the 256-bit ones share: they used Cranelift's `fmin`/`fmax`, which return NaN for a NaN operand and order
-0 below +0, where x86's `minps`/`maxps` return the second operand if either is NaN or both are zero (`max(NaN, 0.0)`
is `0.0`, `max(0.0, -0.0)` is `-0.0`). The patch compares and selects instead, lane by lane. Upstream has no arm for the
`pd` or scalar (`ss`, `sd`) forms, so those abort as unsupported rather than give a wrong answer (patch 0007 adds
them, [#56](https://github.com/tinkworks/brrrlift/issues/56)). The patch applies to
the 1.99.1 and 1.100.1 sources.

`patches/checks/x86-intrinsics.rs` calls each intrinsic the patch adds or changes and prints every lane of every result
as bits: the Cranelift build's 947 lines (as of patch 0002; patch 0007's checks added more) must be byte-identical to
LLVM's. The inputs are pseudo-random and edges:
shift counts of 0, the lane width and more, and for `min` and `max` at 128 and 256 bits every pair of NaN (two
payloads, and a signaling one), +0, -0, 1, -1 and the infinities, so NaN in either operand and in both, and both
orders of +0 and -0. `rcp` and `rsqrt` are not compared bit for bit: the patch returns the exact quotient, not the
hardware's approximation, so the check requires the instruction's documented relative error (1.5 * 2^-12) in every
lane, on positive normal inputs only. On subnormal inputs (the hardware reads them as 0) and on `rcp` results too small
to be normal (the hardware returns 0), the patch differs from the hardware by more than that, and nothing checks them.
With the backend's old `fmin`/`fmax` arms the check fails, 47 `min`/`max` lines differing from LLVM's; on the
unpatched backend it aborts at `llvm.x86.sse2.psrl.w` and the compiler warns of 24 unsupported intrinsics. Backends
runs it on every x86_64 build.

### spectra: a 30 ms deadline and a backtrace

`daemonjvm::tests::a_hung_or_panicking_list_collection_is_an_error_and_the_next_call_collects_again` fails on
Cranelift in 3 of 3 runs, twice per run (nextest retries it once), and passes on LLVM in 3 of 3:

```
 left: "jvm list: collection timed out after 30ms: context deadline exceeded"
right: "jvm list: collector panicked: boom"
```

The test gives a list collection a 30 ms deadline (`o.list_timeout`) and expects the second call's panic to be
reported as a panic. The panic prints a backtrace first, because spectra's `.cargo/config.toml` sets
`RUST_BACKTRACE=short`, and on a Cranelift build that takes longer than the deadline. Measured on the daemon's test
binary alone (`cargo nextest run -p kae-spectra-daemon --cargo-profile ci -E 'test(a_hung_or_panicking)'`, 3 runs each):

| | LLVM | Cranelift |
| --- | --- | --- |
| Test binary | 36 MB | 96 MB |
| `.text`, `.eh_frame` | 14 MB, 1.8 MB | 29 MB, 4.1 MB |
| The test, `RUST_BACKTRACE=short` | 0.05 to 0.06 s, passes | 0.10 to 0.11 s, fails |
| The test, `RUST_BACKTRACE=0` | not run | 0.06 s, passes (1 run) |

The first backtrace of a process reads the binary's symbols and unwind tables, and the Cranelift binary has about 2.6
times as much of both. It is a limit of the test, not a miscompile. A 9-line program that panics and times the
first backtrace shows 8.9 ms on LLVM and 11.0 ms on Cranelift, under the deadline, so it could not be reduced
further than "the daemon's test binary". Not fixable in brrrlift's reach (a patch would not make a larger binary
smaller). In spectra's Cranelift lane: `RUST_BACKTRACE=0` in the step's `env` (the test passes), or a `list_timeout`
of 250 ms in that test (not tried).

### What brrrlift does not cover

Only x86_64 Linux ran. `unwinding` ran: simee-core's panic-catching tests (13234 passing in the workspace job) pass.
macOS, Windows and arm64 were not run. Doc tests are compiled by rustdoc and not by brrrlift's backend.

## What brrrlift costs inside a job

| | Measured | Where |
| --- | --- | --- |
| Building the CLI | 14.3 s (`cargo build --release --locked`, warm registry) | this VM, measured before the CLI's first release (v0.1.0, 2026-12-21); a job can now install the release instead (`RELEASING.md`) |
| `brrrlift install` | 0.9 to 2.1 s, 15.9 MB (6 runs, 2 toolchains: 1.94, 0.92, 0.97, 2.06, 1.09, 0.95 s) | this VM, from this repository's GitHub releases. Builds `-5` of 1.99.1 and 1.100.1 (2026-12-22) are the first with patch 0002 |
| Building the backend instead | 159 s (1.99.1), 161 s (1.100.1), of which `cargo build` 2 min 18 s and 2 min 20 s | this VM, `brrrlift build`, which also adds `rustc-dev` |
| The second target directory | simee desktop 2464 to 3548 MB (+44%), simee workspace 2907 to 6416 MB (+121%), pgmig 946 to 1433 MB (+51%), spectra 3910 to 9289 MB (+138%), tot 169 to 209 MB (+24%) | Cranelift's against LLVM's, after the same build. It is a separate directory (`target/brrrlift`), so a job that caches both keeps both: 2.2 to 3.4 times the LLVM entry alone |
| Cache key | the backend file (`~/.cache/brrrlift`, 16 MB) and `target/brrrlift` need their own entries, keyed with the toolchain and the backend's release tag | |

## What each job would need

None of them should switch. If one is made a non-required lane anyway, its steps (the backend is per host, so these
are for x86_64 Linux):

```yaml
- run: cargo install --locked brrrlift --version <version>   # or `cargo binstall`, `RELEASING.md`
- run: brrrlift install --tag <tag>   # for the toolchain in rust-toolchain.toml; 1.99.1 and 1.100.1: `-5` or later (patch 0002)
- run: brrrlift cargo <the job's cargo command>
```

- **simee, Post-merge desktop Linux**: `cd desktop && brrrlift cargo test --locked --profile ci`. mold's
  `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER` passes through. `rust-cache` `workspaces: desktop -> target/brrrlift`
  with its own `shared-key`.
- **simee CI, every workspace test**: `brrrlift cargo nextest run --locked --workspace --features ... --cargo-profile ci
  --hide-progress-bar --test-threads "$TEST_THREADS"`. Its Fly runners use `CARGO_INCREMENTAL=1`: Cranelift doesn't
  change that.
- **pgmig**: `brrrlift cargo nextest run --locked --workspace --cargo-profile ci --profile ci -E "${TEST:-all()}"`.
- **spectra, test-linux**: `RUST_BACKTRACE=0 brrrlift cargo nextest run --locked --cargo-profile ci --profile ci
  --hide-progress-bar --no-tests=warn` (without it, the test above fails).
- **tot, Properties**: `brrrlift cargo test --locked --workspace --lib --profile ci -- props model` in both steps.

### arm64

Not measured: this VM is x86_64 only. On a hosted arm64 runner (`runs-on: ubuntu-24.04-arm`), in a `workflow_dispatch`
job of the repository to measure, with its toolchain installed as the job does:

```bash
cargo install --locked --git https://github.com/tinkworks/brrrlift --rev <sha>
git clone --depth 1 https://github.com/tinkworks/brrrlift /tmp/b && cp /tmp/b/scripts/measure-job.sh .
brrrlift install --tag <tag>   # the first rustc-1.99.1 release built with patch 0002
cd desktop     # simee's Post-merge desktop Linux step
for i in 1 2 3; do
  for v in llvm clif; do
    ../measure-job.sh "$v" "$i" 'cargo test --locked --profile ci --no-run' 'cargo test --locked --profile ci --no-fail-fast'
  done
done
```

Each line it prints is one run: build seconds, test seconds, both exit codes, the target directory's size. Compare
tests by name with the logs it keeps in `measure-out/`. Run it three times at least, as above: the hosted runners'
speed varies from hour to hour, and a pair says little.
