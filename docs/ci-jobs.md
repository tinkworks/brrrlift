# Which CI jobs should run on Cranelift

The question ([tinkworks/rust-build#325](https://github.com/tinkworks/rust-build/issues/325), "Backend"): how much does
brrrlift save on the slowest cold Rust test builds in CI, and do the tests still pass? And then
([#15](https://github.com/tinkworks/brrrlift/issues/15)): does it pay to send only some crates to Cranelift?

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

An experiment that looked better (only `opt-level = 0` crates on Cranelift, -10.5% on the desktop job, 3 runs that
didn't alternate) was measured again, alternating, below: it doesn't pay either.

## Only some crates on Cranelift (2026-12-22)

**Answer: no. Leaving the crates the profile optimizes on LLVM ("mixed") showed no gain in build and tests in any
project, and made rok's 14 to 25% slower; so brrrlift's default leaves every crate on LLVM.** That is the owner's rule
(AGENTS.md, 2026-12-22): never slower than LLVM by default. The build gets shorter on Cranelift; the tests get longer,
by more than the build saves in rok and by about as much in the other two. Only the rebuild after a one-line edit
was faster on all-Cranelift in every pair of ripgrep and mek (rok: 1 of 3): a mode for that is not built yet.

Median, then the range of all runs, in seconds. `mixed` is every crate at `opt-level` 1 to 3, `s` or `z`, and every
crate LTO reads, on LLVM, the rest on Cranelift (what this pull request built first and then took out of the default);
`all-cranelift` is `brrrlift cargo --all-cranelift`. 5 rounds of ripgrep and mek, 3 of rok, each round all three in a
rotating order (L M C, M C L, C L M), a fresh target directory each:

| Workspace | Build, LLVM / mixed / all-Cranelift | Tests | Build and tests | Rebuild after a one-line edit |
| --- | --- | --- | --- | --- |
| ripgrep (no crate optimized) | 60.0 (38.9–66.8) / 53.9 (26.5–62.4) / 55.3 (23.3–70.7) | 20.8 (15.7–25.8) / 28.1 (16.8–35.3) / 28.4 (15.7–37.9) | 80.8 (54.6–92.6) / 82.0 (43.3–97.7) / 84.8 (39.0–108.6) | 11.3 (8.8–12.3) / 10.1 (6.0–12.5) / 10.2 (6.7–11.4) |
| mek (4 crates optimized of 422: ring, rustls, argon2, blake2) | 456.3 (222.5–586.3) / 436.6 (249.3–458.1) / 398.2 (210.3–426.8) | 309.3 (151.9–337.1) / 343.0 (182.2–371.2) / 326.2 (164.9–368.3) | 765.6 (374.4–923.4) / 785.8 (431.5–829.3) / 752.3 (375.2–795.1) | 212.0 (86.3–215.6) / 173.5 (83.2–201.9) / 169.9 (79.0–184.8) |
| rok (cranelift-codegen, cranelift-frontend, regalloc2, blake3, sha2 at 3) | 123.7 (123.6–135.4) / 140.9 (130.0–152.9) / 87.1 (84.6–102.0) | 246.9 (227.9–271.3) / 309.8 (309.1–321.3) / 547.7 (543.2–577.2) | 370.6 (351.5–406.7) / 462.0 (439.8–462.2) / 645.2 (632.3–664.3) | 39.2 (36.7–52.1) / 50.2 (40.3–54.4) / 41.8 (37.0–46.1) |

The machine's speed moved by a factor of 2 to 4 during the runs (the hash check below took 2.6 to 10.4 s; ripgrep's
last round and mek's last all ran in its fast state), so the ranges are wide. Each run against LLVM's in the same
round says more:

| Against LLVM in the same round | Build | Tests | Build and tests | Rebuild |
| --- | --- | --- | --- | --- |
| ripgrep, mixed | -32 to -4%, faster 5 of 5 | +7 to +41%, faster 0 of 5 | -21 to +7%, faster 2 of 5 | -32 to +2%, faster 4 of 5 |
| ripgrep, all-Cranelift | -40 to +6%, 4 of 5 | 0 to +47%, 0 of 5 | -29 to +17%, 2 of 5 | -30 to -2%, 5 of 5 |
| mek, mixed | -26 to +12%, 4 of 5 | -9 to +35%, 1 of 5 | -19 to +15%, 2 of 5 | -45 to +2%, 4 of 5 |
| mek, all-Cranelift | -32 to -2%, 5 of 5 | -36 to +35%, 1 of 5 | -30 to +12%, 3 of 5 | -49 to -4%, 5 of 5 |
| rok, mixed | +5 to +14%, 0 of 3 | +14 to +36%, 0 of 3 | **+14 to +25%, 0 of 3** | -4 to +39%, 1 of 3 |
| rok, all-Cranelift | -36 to -17%, 3 of 3 | **+113 to +138%, 0 of 3** | **+63 to +84%, 0 of 3** | -29 to +26%, 1 of 3 |

Whether the ranges overlap, build and tests together: ripgrep, all three overlap; mek, all three overlap; rok, they
don't: mixed (439.8–462.2) is above every LLVM run (351.5–406.7), and all-Cranelift (632.3–664.3) above both. Tests
alone: rok's three ranges are apart, ripgrep's and mek's overlap (only through each one's fast last round; paired,
Cranelift's tests were slower in 17 of their 20 runs, one equal). Build alone: rok's all-Cranelift (84.6–102.0) is below
LLVM's (123.6–135.4); every other build range overlaps LLVM's. The rebuild ranges all overlap.

The same question on an Apple silicon Mac (mek at `dbf4f54`, M3 Max, rustc 1.100.1, backend build 5, 2026-12-22,
load 24 to 48, two rounds; not run here): cold `cargo nextest run --workspace --no-run`, then the tests: LLVM 52.9
and 50.9 s, all-Cranelift 53.0 and 51.8 s, mixed 54.5 and 52.0 s; a rebuild after a one-line edit gained nothing (4.7
to 5.0 s against 4.6 to 4.9 s). Where the build is short against the tests, as there, Cranelift has less to win.

Why mixed doesn't pay: in these workspaces the code the tests run most is the workspace's own, at `opt-level = 0`, and
mixed puts it on Cranelift as before; what it keeps on LLVM is the few optimized crates, whose build it then doesn't
save. In rok that is the reverse of a gain: its optimized dependencies are what Cranelift built fastest (all-Cranelift
build -17 to -36%), and its own crate's code, which the tests run, is slower on Cranelift (mixed tests +14 to +36%).

### simee's build steps, optimized packages on LLVM

The build alone, no tests run: simee at `5a0a56b9c992`, 6 runs of each in an order left to chance, 4 vCPU Intel Xeon @
2.10GHz VM, 16 GiB, x86_64 Linux, 2026-12-25, rustc 1.99.1 and backend `rustc-1.99.1-15`, with
`scripts/measure.sh --variants llvm,mixed https://github.com/auto-mobile-oss/simee 5a0a56b9c992`. The verdicts are
perf-report's, every report is in `docs/build-steps-runs/mixed`, and all-Cranelift's table is in the README:

| Step | LLVM, median | Mixed | Change, 95% interval | Verdict |
| --- | --- | --- | --- | --- |
| Clean `cargo build --workspace` | 117.5 s | 115.5 s | -2.0% (-3.9 to +2.3) | NO REAL DIFFERENCE |
| First `cargo nextest run --no-run` after it | 204.9 s | 194.4 s | -5.1% (-7.4 to -2.1) | FASTER |
| One-line change in a leaf crate (`sim-mcp`), `cargo build` | 4.06 s | 4.48 s | +11.5% (+7.6 to +26.8) | SLOWER |
| One-line change in `sim-core`, `cargo build` | 17.5 s | 18.0 s | +2.6% (-4.9 to +7.1) | NO REAL DIFFERENCE |
| `cargo check --all-targets` after the build | 76.6 s | 78.0 s | +0.5% (-3.9 to +3.7) | NO REAL DIFFERENCE |

So mixed keeps little of what all-Cranelift saves here (clean build -19.9%, first test build -23.8%).

### Tests that fail only on Cranelift

Neither is a miscompile: each test has a limit, of stack or of time, that Cranelift's code crosses and LLVM's doesn't. On LLVM every test passed in every
run.

- **rok, a stack overflow**: `lower::tests::an_inferred_type_may_be_no_deeper` aborts (SIGABRT, "has overflowed its
  stack") in every mixed and all-Cranelift run, 6 of 6. It recurses as deep as a type may be, and Cranelift's frames
  are larger than LLVM's at `opt-level = 0`. A program that recurses close to its stack's limit on LLVM can overflow on
  Cranelift.
- **mek, a time budget**: `mek-fake tests::any_universe_keeps_the_rules`, a property test with 30 s to generate its
  cases, ends `TooSlow` in 4 of 5 mixed and 3 of 5 all-Cranelift runs; on LLVM it took 25.4 s of the 30 in the warm-up
  run and passed in 5 of 5. (On the Mac, two rounds, no test failed.)

### Do the two kinds of crates fit together in one program

Yes, except LTO. `tests/mixed-backends` is a workspace whose crates at `opt-level = 2` and `0` call each other both
ways: generic functions and closures, `#[inline]`, `#[inline(always)]` and `#[inline(never)]` functions and function
pointers, statics (and their address from either side), `thread_local!` (const and lazy, on a second thread too),
`i128` by value in the Rust and C ABI and in a `repr(C)` struct, floats in a struct, `Vec` by value, `dyn Trait`, SIMD
`__m128` (Rust ABI), `__m128i` (C ABI) and `__m256d` (`target_feature`) by value, panics caught across the border with
frames of both crates between (drops counted), a panic with a value downcast on the other side, `resume_unwind`, and a
build script and a proc macro of each kind. Built mixed, all-Cranelift and LLVM, both binaries print the same 64 lines.
`the_two_back_ends_fit_together_in_one_program` (`tests/cli.rs`) runs it in the Backends workflow on every Linux build.

**LTO doesn't fit.** Under `lto = "fat"` or `"thin"` cargo asks the libraries for bitcode (`-C linker-plugin-lto`) and
the final crate for LTO. Cranelift writes no bitcode: a Cranelift crate under LTO fails (`error: LTO is not supported
by rustc_codegen_cranelift`), and an LLVM crate that reads a Cranelift crate's library fails (`failed to get bitcode
from object file for LTO (Can't find section .llvmbc)`). Before this change `brrrlift cargo` failed on every LTO
profile. Now a crate whose bitcode is wanted (`-C lto`, `-C linker-plugin-lto`, or no `-C embed-bitcode=no`, which
cargo passes to every crate outside LTO) stays on LLVM, also with `--all-cranelift`: an LTO profile builds, with only
its build scripts and proc macros on Cranelift.

### Where the time goes

One cold `cargo test --workspace --locked --no-run --timings` of mek, LLVM and mixed, with every link timed by a
linker that wraps `cc` (2026-12-23, the machine in its fast state: 128.4 s and 123.7 s). From cargo's timing report
(libraries report a frontend and a codegen section):

| | LLVM | mixed |
| --- | --- | --- |
| Libraries, frontend (parsing to MIR: no back end does it) | 182.2 s | 187.0 s |
| Libraries, codegen | 125.0 s | 111.6 s (-11%) |
| Binaries, tests, build scripts run (no sections) | 192.7 s | 185.0 s |
| Links, 71 (41 of them test binaries) | 12.1 s | 16.1 s (+33%) |
| brrrlift's wrapper | none | 2.5 ms a rustc call (500 calls to `/bin/true`, 4.88 ms through it against 2.41 ms), 359 calls: 0.9 s of CPU |

So what remains is the frontend, which no back end changes, and codegen, where Cranelift saved 11%; links got
slower, Cranelift's objects being bigger (target directories 2.7 GB against 2.1 GB). The wrapper costs nothing that
shows. **The largest thing brrrlift could improve next is not in the build: it is the tests, slower on Cranelift's
code in 23 of 26 paired runs, by up to 138%, against a build saving of at most 40%.** Within the build, the link
(+4.0 s here) is next. The one place where Cranelift won every pair, the rebuild after an edit (-2 to -49%
all-Cranelift, ripgrep and mek), is where a later mode could start: it is the owner's second goal.

### How they were measured

2026-12-22 19:34 to 2026-12-23 00:55 UTC, one VM: x86_64, 4 vCPU Intel Xeon @ 2.40 GHz, Linux 6.1. RAM was 3.85 GiB
until about 17:20 UTC and 7.85 GiB from then on (the VM was resized while the session ran; every measured run came
after). The 1-minute load before a run: 2.8 to 4.8 (the previous run's build). Every run: `docs/modes-runs.tsv`, with
its exit codes, target size and hash check. A warm-up round of each workspace came first and is not counted (three of
them were lost to a missing `zstd`, nextest's `fail-fast` default and a flag nextest refuses with `--no-run`).

Each run is `scripts/measure-job.sh <llvm|mixed|clif> <run> '<build>' '<tests>' <file>` in the workspace, with this
pull request's brrrlift before the mixed default was taken out (`clif` was `--all-cranelift`, `mixed` the default,
which kept the same crates on LLVM as `scripts/o0-only-wrapper.sh` does for cargo's arguments, and LTO's too), rustc
1.100.1 and backend build `rustc-1.100.1-5`. With today's brrrlift, `measure-job.sh mixed` runs that wrapper inside
`--all-cranelift`. The rebuild appends one line of code to the file and runs the build
command again. Incremental compilation was off: this machine's `~/.cargo/config.toml` sets `incremental = false`, and
rok's `ci` profile too.

| Workspace | At | Build command (tests: the same without `--no-run`) | File edited |
| --- | --- | --- | --- |
| ripgrep | `BurntSushi/ripgrep` `3e85c6c` | `cargo test --workspace --locked --no-run` | `crates/core/main.rs` |
| mek | `tinkworks/mek` `dbf4f54` | `cargo nextest run --locked --workspace --config-file <copy> --no-run`; tests with `--no-fail-fast` | `crates/mek-core/src/lib.rs` |
| rok | `tinkworks/rok` `d39ba6b4865002587339914018c62684e2a0d0e8` | `cargo nextest run --locked --cargo-profile ci --profile ci --config-file <copy> --no-run` | `src/lib.rs` |

The `<copy>` is the repository's own `.config/nextest.toml` with `slow-timeout` raised from 3 periods of 10 s to 20 of
60 s, for every variant: on this VM 22 of rok's tests ran past 30 s on LLVM, and a timeout would have cut exactly the
time being measured. mek's e2e tests need `zstd` on PATH.

## Machine, commands, dates

All runs: 2026-12-20, one VM: x86_64, 4 vCPU Intel Xeon @ 2.20 GHz, Linux 6.1, 20 GB disk. RAM was 3 GB when the
session started and 8 GB when I looked again after the tot runs (the change wasn't recorded when it happened). The 400 MB hash check below stayed between 2.3 s and 3.8 s (one 4.7 s, spectra's first Cranelift run; the first two pgmig runs have none), so the
CPU did not change. Not the CI runner: pgmig's `corpus` test took 470 to 660 s here against about 105 s on CI, so this
VM is up to 4 times slower on that test, and its nextest `slow-timeout` for `corpus` was raised (6 to 20 periods) in a
copy of the config for these runs, for both backends. No other change to any job's commands.

Each run: `scripts/measure-job.sh <llvm|clif> <run> '<build command>' '<test command>'` (this repository), in the
directory the CI step runs in. A fresh target directory, deleted after. The build command is the CI command with
`--no-run`; the test command is the CI command, which then finds everything built. Under `clif` the commands start
with `brrrlift cargo`, which then put every crate on Cranelift (today: `brrrlift cargo --all-cranelift`). brrrlift at `main` as of `60a900f`, with patch 0002 for the two simee jobs; pgmig, spectra and tot ran before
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

None of them should switch. `brrrlift cargo` alone now leaves every crate on LLVM, so a lane that wants Cranelift
asks for it with `--all-cranelift`. If one is made a non-required lane anyway, its steps (the backend is per host, so
these are for x86_64 Linux):

```yaml
- run: cargo install --locked brrrlift --version <version>   # or `cargo binstall`, `RELEASING.md`
- run: brrrlift install --tag <tag>   # for the toolchain in rust-toolchain.toml; 1.99.1 and 1.100.1: `-5` or later (patch 0002)
- run: brrrlift cargo --all-cranelift <the job's cargo command>
```

- **simee, Post-merge desktop Linux**: `cd desktop && brrrlift cargo --all-cranelift test --locked --profile ci`.
  mold's `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER` passes through. `rust-cache` `workspaces: desktop ->
  target/brrrlift` with its own `shared-key`.
- **simee CI, every workspace test**: `brrrlift cargo --all-cranelift nextest run --locked --workspace --features ...
  --cargo-profile ci --hide-progress-bar --test-threads "$TEST_THREADS"`. Its Fly runners use `CARGO_INCREMENTAL=1`:
  Cranelift doesn't change that.
- **pgmig**: `brrrlift cargo --all-cranelift nextest run --locked --workspace --cargo-profile ci --profile ci -E
  "${TEST:-all()}"`.
- **spectra, test-linux**: `RUST_BACKTRACE=0 brrrlift cargo --all-cranelift nextest run --locked --cargo-profile ci
  --profile ci --hide-progress-bar --no-tests=warn` (without it, the test above fails).
- **tot, Properties**: `brrrlift cargo --all-cranelift test --locked --workspace --lib --profile ci -- props model` in
  both steps.

### arm64

Not measured: this VM is x86_64 only. On a hosted arm64 runner (`runs-on: ubuntu-24.04-arm`), in a `workflow_dispatch`
job of the repository to measure, with its toolchain installed as the job does:

```bash
cargo install --locked --git https://github.com/tinkworks/brrrlift --rev <sha>
git clone --depth 1 https://github.com/tinkworks/brrrlift /tmp/b && cp /tmp/b/scripts/measure-job.sh .
brrrlift install --tag <tag>   # the first rustc-1.99.1 release built with patch 0002
cd desktop     # simee's Post-merge desktop Linux step
for i in 1 2 3; do
  for v in llvm clif; do   # `clif` runs `brrrlift cargo --all-cranelift`
    ../measure-job.sh "$v" "$i" 'cargo test --locked --profile ci --no-run' 'cargo test --locked --profile ci --no-fail-fast'
  done
done
```

Each line it prints is one run: build seconds, test seconds, both exit codes, the target directory's size. Compare
tests by name with the logs it keeps in `measure-out/`. Run it three times at least, as above: the hosted runners'
speed varies from hour to hour, and a pair says little.

For the build steps alone, `scripts/measure.sh --variants llvm,clif,mixed <repository> <commit>` runs on arm64 as it
does on x86_64 and has perf-report say which differences are real (`mixed` keeps optimized packages on LLVM). It
clones the repository and builds its root workspace, so not simee's `desktop/`. Not run on arm64 yet.
