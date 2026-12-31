# brrrlift

Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.

## Which mode is for whom

| | Who it's for | Measured (`docs/ci-jobs.md`) |
| --- | --- | --- |
| `brrrlift cargo ...` (the default) | everyone: never slower than LLVM, the owner's rule (2026-12-22) | every crate stays on LLVM, in cargo's own target directory, and brrrlift says so. Sending only the crates the profile doesn't optimize to Cranelift showed no gain in build and tests in any project (the ranges overlap), and made rok's 14 to 25% slower |
| `brrrlift cargo --all-cranelift ...` (`BRRRLIFT_ALL_CRANELIFT=1`) | a cold build whose tests are short or run elsewhere | the fastest cold build: rok -36 to -17%, mek -32 to -2%, ripgrep -40 to +6% against LLVM in the same round; but the tests were slower in 11 of those 13 runs (one equal, one faster), rok's by 113 to 138%, so build and tests together gained in no project for sure and rok's took 63 to 84% longer |

Measured on a 4 vCPU Xeon VM, x86_64 Linux, 2026-12-22, ripgrep and mek 5 rounds, rok 3, LLVM, mixed and
all-Cranelift alternating, cold build then tests (`scripts/measure-job.sh`, every run in `docs/modes-runs.tsv`). The
rebuild after a one-line edit was faster with `--all-cranelift` in all 10 pairs of ripgrep and mek (-2 to -49%), not in
rok's: a mode for that loop is not built yet. [`docs/corpus.md`](docs/corpus.md) agrees from the other side: over 32
repositories, all-Cranelift build and tests took 9% longer.

Upstream's backend, [`rustc_codegen_cranelift`](https://github.com/rust-lang/rustc_codegen_cranelift), ships
only as a nightly rustup component. brrrlift builds it from the exact rust-lang/rust commit your pinned stable
compiler was built from, links it against that compiler's `rustc-dev`, and loads it into that compiler. No fork: the
source is upstream's, at the commit `rustc -vV` names, plus the few patches in `patches/`.

## What it buys

Measured on simee (`auto-mobile-oss/simee` at `5a0a56b9c992`, 52 crates) on a 4 vCPU Intel Xeon @ 2.10GHz VM, 16 GiB,
x86_64 Linux, 2026-12-25, rustc 1.99.1 and backend `rustc-1.99.1-15`: 6 runs of each, in an order left to chance, a fresh
target directory each. The verdicts are [perf-report](https://github.com/tinkworks/perf-report)'s; in brackets, the
change's 95% interval:

```bash
scripts/measure.sh https://github.com/auto-mobile-oss/simee 5a0a56b9c992
```

| Step | LLVM, median | Cranelift (`--all-cranelift`) | Change | Verdict |
| --- | --- | --- | --- | --- |
| Clean `cargo build --workspace` | 122.9 s | 98.4 s | -19.9% (-28.2 to -14.8) | FASTER |
| First `cargo nextest run --no-run` after it | 208.5 s | 159.0 s | -23.8% (-30.2 to -19.6) | FASTER |
| One-line change in a leaf crate (`sim-mcp`), `cargo build` | 4.07 s | 4.53 s | +12.2% (+2.9 to +26.0) | SLOWER |
| One-line change in `sim-core`, `cargo build` | 18.4 s | 18.5 s | +2.1% (-4.1 to +10.4) | NO REAL DIFFERENCE |
| `cargo check --all-targets` after the build | 79.6 s | 80.3 s | +0.5% (-3.2 to +14.9) | NO REAL DIFFERENCE |

Every run is a report in [`docs/build-steps-runs`](docs/build-steps-runs). With the optimized packages on
LLVM little of this is left: [`docs/ci-jobs.md`](docs/ci-jobs.md). An earlier table here, 3 runs by hand on another
VM on 2026-12-19 ([mek#359](https://github.com/tinkworks/mek/issues/359)), had the first two steps at -26.5% and -26.8%,
and called both rebuilds "within noise".

It pays where much code is generated: cold builds and first test builds, now `--all-cranelift`. In CI it did not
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

On Linux, `brrrlift cargo` and `brrrlift env` fit the build to the memory it runs inside. cargo still starts as many
rustcs as it would by itself (one per CPU, a container's CPU quota included); a rustc that doesn't fit waits:

- **What is free.** The `memory.max` and `memory.high` of the process's own cgroup and of every parent (cgroup v2;
  `memory.limit_in_bytes` on v1), less what is in use (the file cache doesn't count, since it can be reclaimed), and
  the machine's `MemAvailable`: the tightest of them, with a tenth of each limit, or of what the machine has
  available, kept back for cargo, the linker and the shell. `brrrlift limits` prints what it read, from where, and
  exits 3 if something couldn't be read; a build says it too. A limit whose use can't be read leaves no room; one that
  can't be read itself is left out, and the others decide; with no memory read at all one rustc runs at a time.
- **What a rustc needs.** What that crate's rustc, or the link it ran, took at its peak last time, recorded in a ledger
  under the target directory that cargo uses (`BRRRLIFT_LEDGER`, which `env` prints; under `$BRRRLIFT_HOME` in the
  default mode where `cargo metadata` finds no workspace). Without a record 0.5 GiB: in a simulation of the
  recorded cold builds, none of them then waits with 0.8 GiB available per CPU
  ([`docs/memory.md`](docs/memory.md), "What a crate without a record needs").
- **When it starts.** When what it needs fits beside what the running rustcs still grow to, or when no rustc runs.
  While one runs, no rustc starts ahead of one that came first and waits; when the last one ends, whichever looks
  first starts. After an hour's wait it starts anyway. A wait over a second prints one line: `brrrlift: holding
  serde_core: it needs 0.5 GiB, 0.4 GiB free, 2 rustcs running`.
- **A rustc the kernel kills for lack of memory runs once more, alone**, when it died of SIGKILL and its cgroup's
  `oom_kill` count went up. No other failure is run again: not when the kernel kills the linker, a build script or cargo
  instead, and a second kill fails the build (exit 137 from that rustc). In a systemd service or a
  `systemd-run` scope with a limit, set `OOMPolicy=continue`: by default systemd stops all of it at the first kill
  (a scope since systemd 253).
- The wait and retry lines go straight to cargo's own stderr when that is a terminal or a pipe: cargo stores a rustc's
  stderr and replays it whenever the crate is fresh, so they would come back on later builds. Where cargo's stderr is a
  file, and on macOS, they go through cargo, which replays them.

`BRRRLIFT_MEMORY_BUDGET` (such as `6G`) also limits what the running rustcs may take together; on Linux a rustc still
waits when less than it needs is free. **`BRRRLIFT_MEMORY_BUDGET=off` turns all of this off**: no waits, no retry.

On macOS and Windows all of this is off unless `BRRRLIFT_MEMORY_BUDGET` is a size. brrrlift reads no memory there (a
Mac's free pages are low whenever its file cache is full, which held back builds that fit), so the budget alone decides,
each running rustc counts at its whole estimate, and with no `oom_kill` count a kill is never retried. On Windows the
peaks aren't recorded either.

A CI job should still run in a container with a memory limit and no swap (`docker run --memory 6g --memory-swap 6g`):
brrrlift sees that limit, the retry needs a cgroup to count kills in, and a build that still doesn't fit fails alone,
not the machine and the jobs beside it.

Measured on the shape of the build in [#31](https://github.com/tinkworks/brrrlift/issues/31): a cold
`brrrlift cargo test --no-run` (every crate on Cranelift then, `--all-cranelift` today) of a generated workspace (`scripts/gen-link-workspace.py`: dependencies at
`opt-level = 2`, four large crates at `opt-level = 0` with line tables, 14 test binaries that link them all), on a 4
vCPU Xeon @ 2.40GHz VM, x86_64 Linux 6.1, 7.85 GiB, no swap, 2026-12-22, rustc 1.100.1 and backend `rustc-1.100.1-5`.
Commands, every run and the load are in [`docs/memory.md`](docs/memory.md):

| Cranelift, cold | brrrlift without limits (0.1.1) | with the waits |
| --- | --- | --- |
| In a cgroup with `MemoryMax=1600M`, no swap (`systemd-run --scope`), 4 jobs | killed, 1 run: rustc OOM-killed, exit 101 after 83 s | passes, 3 of 3: 289, 418 and 291 s |
| Memory to spare (7.45 GiB cgroup limit), 5 runs each, alternating | 144.2 s (122.4–155.2) | 143.6 s (135.4–157.3), no line from brrrlift |

These runs took 1 GiB for a crate without a record, not today's 0.5 GiB, which no run of this workspace has tried under a
limit: in the simulation it finishes sooner there, and can go over the limit, where the retry has to save the build. It
can only do that when a rustc is what the kernel kills.

CI tests today's version in a real limit (`scripts/check-memory-limit.py`: 800 MiB, no swap, on GitHub's x86_64 Linux
runner, cgroup v2, with LLVM): three crates whose rustcs take 500 MiB each build one after the other and nothing is
killed, and a library's rustc that the kernel kills after its metadata is written runs again and the build passes. With
`BRRRLIFT_MEMORY_BUDGET=off` both builds fail there. These are small generated builds; cgroup v1 and a container's
own view of its cgroup are tested with pretend files only.

Does a build need more memory on Cranelift? Not on the three workspaces measured: the job count moved the peak far
more than the back end did. On the generated one above, at 4 jobs, Cranelift's build peaked at 2318 MiB of anon memory
against LLVM's 2560 (0.91) and took 0.73 of LLVM's time; its test-binary links took 1.32 times LLVM's (366 against 277
MiB), but they are small beside the large crates' rustcs. On rust-analyzer and ripgrep (dependencies at `opt-level =
0`, `cargo build`), 0.89 to 1.00 times; the largest rustc, rust-analyzer's `hir_ty` at one job, 1056 MiB against 1101 MiB; one job
to four raised the build's peak 1.7 to 2.4 times on both back ends. So none of these reproduces a build killed only on
Cranelift, and why the issue's build was killed only on Cranelift is still unexplained.

| Build, 4 jobs | Build peak (anon) | Largest rustc | Largest link |
| --- | --- | --- | --- |
| generated, `cargo test --no-run`, LLVM | 2560 MiB | 812 MiB | 277 MiB |
| generated, `cargo test --no-run`, Cranelift | 2318 MiB | 728 MiB | 366 MiB |
| rust-analyzer, `cargo build`, LLVM | 1687 MiB | 1137 MiB | 1334 MiB |
| rust-analyzer, `cargo build`, Cranelift | 1600 MiB | 1071 MiB | 1503 MiB |

## Use

```bash
cargo binstall brrrlift            # or: cargo install brrrlift (from 0.1.0)
cd your-repo                       # its rust-toolchain.toml picks the compiler
brrrlift install                   # prebuilt backend for a stable toolchain, SHA-256 checked
brrrlift build                     # or build it here from source (needs git; ~2.5 min on 4 vCPU)
brrrlift cargo --all-cranelift build --workspace   # cargo, with every rustc call on Cranelift
brrrlift cargo nextest run         # the default: every crate on LLVM, with the memory waits
```

```console
$ brrrlift build
/home/u/.cache/brrrlift/1.99.1-58cf8f9c3/x86_64-unknown-linux-gnu/librustc_codegen_cranelift.so
$ brrrlift cargo --all-cranelift build --workspace
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 25s
$ readelf -p .comment target/brrrlift/debug/simee | grep cranelift
  [    2e]  rustc version 1.99.1 (58cf8f9c3 2026-10-13) with cranelift 0.134.0
```

| Command | |
| --- | --- |
| `brrrlift build [--toolchain T] [--out DIR]` | fetches only `compiler/rustc_codegen_cranelift` at the compiler's commit (about 10 MB, a second) into a directory of its own for that commit and these patches, and again when a patch changed, applies `patches/`, adds `rustc-dev` and `llvm-tools`, builds it (with `inline_asm_sym`, and `unwinding` on Linux and Apple silicon), compiles and runs a smoke program (which catches a panic where it unwinds), installs it. `--out` also writes the release asset and its `SHA256SUMS` line |
| `brrrlift install [--toolchain T] [--tag TAG]` | downloads the newest build for the toolchain from this repository's releases (or `TAG`, such as `rustc-1.100.1-5`), checks the SHA-256, installs it |
| `brrrlift path [--tag TAG]` | the installed backend for this directory's compiler: the newest build installed, or `TAG` |
| `brrrlift env [--all-cranelift [--tag TAG]]` | the `NAME=value` environment that makes cargo build as `brrrlift cargo` does, for CI and other tools |
| `brrrlift cargo [--all-cranelift [--tag TAG]] ARGS...` | runs cargo with that environment: every crate on LLVM, or on the backend |
| `brrrlift limits` | the memory limits read here, where from, the budget, and whether rustcs wait ("Memory" above) |

How `cargo --all-cranelift` uses it: brrrlift sets itself as `RUSTC_WRAPPER` and adds `-Zcodegen-backend=<backend>`
to each rustc call, with `RUSTC_BOOTSTRAP=1` for rustc only (cargo and build scripts still see a stable compiler); a
crate whose bitcode LTO reads (`-C lto`, `-C linker-plugin-lto`, or no `-C embed-bitcode=no`, also in an `@file`)
stays on LLVM, as Cranelift writes none, so an LTO profile builds. A `RUSTC_WRAPPER` you already had (sccache) still
runs, inside it; rustc may then run outside brrrlift's process tree, so its peak isn't recorded and each crate keeps
the 0.5 GiB estimate. Your `RUSTFLAGS` and `.cargo/config.toml` rustflags are untouched. Output goes to `target/brrrlift`
unless `CARGO_TARGET_DIR` is set, so switching between LLVM and Cranelift never rebuilds the other. A build
directory that cargo's config names (`build.build-dir`) isn't used with
`--all-cranelift`, because the LLVM build's crates are there; `brrrlift env` sees one in a workspace's config only when
run in that workspace, and says so where there is none. A target directory you name (`CARGO_TARGET_DIR`, `--target-dir`) is marked with the mode that first built in it (`brrrlift-mode`), and `brrrlift cargo` refuses it in the
other mode. It can't see a directory set only in `.cargo/config.toml`, one that plain `cargo` built in, a build started
with `brrrlift env`, or one by brrrlift 0.1.0. Without `--all-cranelift`, brrrlift is still
the wrapper, for the memory waits ("Memory" above), but adds nothing to rustc's command line or environment, needs no
backend, and leaves cargo its own target directory: what it builds is what plain cargo builds.

**After a new backend**, from `brrrlift install`, `brrrlift build` or another `--tag`, the next `--all-cranelift` build
compiles every crate again. cargo can't see the backend, so brrrlift adds a line with its SHA-256 to what `rustc -vV`
answers cargo, which is part of every crate's fingerprint; the same bytes installed again change nothing.

- cargo caches that answer, so brrrlift turns the cache off (`CARGO_CACHE_RUSTC_INFO=0`): about 0.12 s for each cargo
  command. A `cargo build` with nothing to do took 143 ms, and 24 ms with the cache (one empty crate, in the environment of
  `brrrlift env --all-cranelift`, a stand-in backend of 13 MB, median of 10, a 16-core Mac in use by other builds, 2026-12-23).
- The old backend's crates stay beside the new ones, so going back to it compiles nothing (not with a beta compiler, nor,
  with cargo 1.99.1, a `cdylib` and what uses it). They pile up: brrrlift removes none, because a test started before may
  still need them. When a new backend builds where others did, `brrrlift cargo` says how many there may be and what
  removes them: `brrrlift cargo --all-cranelift clean`. A target directory takes 5 backends: `brrrlift cargo` refuses to
  build with a sixth there (exit 1) until it is cleaned, or in another target directory. Builds with `brrrlift env` go to
  the same `target/brrrlift` and are neither counted nor refused. A backend is counted before cargo runs, so a build that
  cargo then rejects (an unknown flag) takes one of the 5 places too. Commands that compile nothing (`cargo fmt`,
  `cargo pkgid`) are neither counted nor refused.
- cargo refuses to clean a directory that `--target-dir` names when it has no valid `CACHEDIR.TAG` (a symlink is none), as
  one that was there before the first build. `brrrlift cargo` then names
  `CARGO_TARGET_DIR=DIR brrrlift cargo --all-cranelift clean`, which works there, and removes every other file in the
  directory too. That line is for a POSIX shell, on Windows too (Git Bash). In `cmd.exe`, run `set "CARGO_TARGET_DIR=DIR"`
  first, then the rest of the line, with double quotes for single ones; the variable stays set in that window. The
  command brrrlift names for any other directory is quoted for `cmd.exe` on Windows; Git Bash reads a path like `"C:\out"`
  in it the same, but not one that starts with `\\` (a network share) or has a `$`, a backtick or a `!` in it: put such a
  path in single quotes there.
- With a beta compiler and a backend built here again at the same path, every crate is compiled again, but rustc may take
  parts from the old backend's incremental files: remove `target/brrrlift/debug/incremental`, or set `CARGO_INCREMENTAL=0`.

Backends install under `$BRRRLIFT_HOME`, else `$XDG_CACHE_HOME/brrrlift`, else `~/.cache/brrrlift`, by compiler
(release and commit), host and release tag, so two builds of one backend sit side by side. `path`, `env` and `cargo`
use the newest build installed (one `brrrlift build` made here counts as the oldest) unless given `--tag`. Releases: `$BRRRLIFT_RELEASES` (default this repository's GitHub releases).

## Exit codes

| Code | |
| --- | --- |
| 0 | done |
| 1 | a step failed (rustup, git, the build, the smoke program, a SHA-256 mismatch) |
| 2 | no backend for this compiler: none installed, no release has it, or it is not a stable release (`build` it) |
| 3 | `brrrlift limits`: a limit couldn't be read (it prints what it could, and each problem) |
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
prints the tag and the files, and creates nothing. A dry run never waits for a publishing run or cancels one.

### Pin a file

Name the tag, and the SHA-256 of the file for each host, from that release's `SHA256SUMS`:

```bash
tag=rustc-1.100.1-5
curl -fsSL "https://github.com/tinkworks/brrrlift/releases/download/$tag/SHA256SUMS"
# <sha256>  librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
url=https://github.com/tinkworks/brrrlift/releases/download/$tag/librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
curl -fsSL -o backend.so "$url" && echo "<sha256>  backend.so" | sha256sum -c -
brrrlift install --tag "$tag"    # or let brrrlift fetch and check it, then `brrrlift cargo --all-cranelift --tag "$tag" ...`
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
  backend with patch 0004 (`-7` or later). With an earlier build (`-6` and before) a panic goes past its `catch_unwind` and drops
  nothing on the way, and where no code built by LLVM catches it, the program aborts ("failed to initiate panic, error
  5"). On an Intel Mac, which no release is for, unwinding stays off (upstream writes no unwind tables there), and
  Windows can't unwind under cg_clif at all.
- A **`no_std` program with `panic = "abort"`** builds on Apple silicon with `-9` or later, and with `-6` and before. `-7`
  and `-8` name the function `rust_eh_personality` in every object: a program that has none doesn't link, and one with
  the usual empty stub makes the backend panic with `IncompatibleSignature`
  ([#44](https://github.com/tinkworks/brrrlift/issues/44)). From `-9` on, an object built with `panic = "abort"` names it
  only if it calls something that can still unwind, such as an `extern "C-unwind"` function, as LLVM's do. A crate that
  defines the stub and is built with `panic = "unwind"` still makes the backend panic. On Linux build
  `-12` still fails in both ways: use LLVM for such a program there, or a build with the fix of
  [#52](https://github.com/tinkworks/brrrlift/issues/52), which is in patch 0004 too.
- Deep recursion can overflow a stack that is enough for LLVM's code: one round of a recursion in nagz took 1616 bytes on
  the backend and 1248 on LLVM (debug build, Apple silicon, 2026-12-22, from `otool -tV` on both test binaries), so its
  test in a 1.5 MiB thread overflows. A larger stack (`RUST_MIN_STACK`, or `Builder::stack_size`) is the fix.
- `scripts/check-panics.sh` compares a program that catches panics in some 30 ways with LLVM's, builds a
  `no_std` crate with `panic = "abort"` as a program, a staticlib in a C program and a library in a std program, and runs
  for each backend before it is published. A panic can't start in or cross inline assembly (upstream's limit).
- brrrlift carries eleven patches until upstream has them (`patches/`). One is for Apple silicon: the unwind tables in the
  form Apple's linker takes (0004); it also makes objects built with `panic = "abort"`, there and on Linux, name
  `rust_eh_personality` only where LLVM's do.
  Six, a call's line in a backtrace (0003), debug info on macOS (0005), debug info types (0006), arguments and
  local variables (0008), `asm!`'s `label` blocks (0009) and anonymous data without a symbol name (0010), are under "Inline asm, backtraces and debuggers" below.
  Four are for x86: the 256- and
  512-bit `pclmulqdq` intrinsics,
  without which crc32fast (png, zip) aborted on a host with VPCLMULQDQ, and 24 more x86 intrinsics (the shifts by a
  count in a register, `rcp`, `rsqrt` and the 256-bit `min`, `max`, `cvt.ps2dq` and `vcvtps2ph`), without which
  a desktop app's tests aborted in `_mm_srl_epi32`. The latter (0002) makes upstream's 128-bit `min` and `max` return
  x86's answer for NaN and ±0 (the second operand), not Cranelift's `fmin`/`fmax`. `patches/checks/x86-intrinsics.rs`
  compares every lane of each with LLVM's, bit for bit, `min` and `max` with NaN and ±0 in both orders; `rcp` and
  `rsqrt` return the exact quotient, not the hardware's approximation, and are only held to its error bound on
  normal inputs (on a subnormal input, and for `rcp` a result too small to be normal, they differ from the hardware).
  It also holds every lane of the two `pclmulqdq` forms to a carry-less multiply in software, on a CPU that has them.
  The third (0007) adds the rest of `min` and `max`, the 128- and 256-bit `pd` forms and the scalar `ss` and `sd` forms,
  with the same answer for NaN and ±0, and `__rdtscp`. Without it `_mm_min_pd` and `_mm_max_pd` aborted, and with
  them 19 of wide's tests, which use them with SSE2 alone
  ([#56](https://github.com/tinkworks/brrrlift/issues/56)). The check compares each `min` and `max` form, the `ps`
  ones too, with the instruction itself, run through `asm!` in the same program, on pairs of 16 special values
  (NaNs with payloads, signaling NaNs, ±0, ±1, the infinities, subnormals, the extremes; every pair for the 256-bit and
  scalar forms, half of them for the 128-bit packed ones) and on random bits; and
  `__rdtscp` with the instruction's counter and IA32_TSC_AUX.
  The fourth (0011) adds the AVX-512 `min` and `max` forms, `ps`, `pd` and FP16's `ph`, with their masked and scalar
  forms, and `_mm_minpos_epu16` ([#58](https://github.com/tinkworks/brrrlift/issues/58)). The check compares each with
  the instruction too, on every pair of 16 special values and with random masks; the AVX-512 and FP16 ones only on a CPU
  that has them, and it says on stderr when it didn't.
  Other `std::arch` intrinsics may still be missing: such code aborts naming the intrinsic, and the abort takes the
  whole test binary, with every test after it. [`docs/corpus.md`](docs/corpus.md) compares every tinkworks
  repository's tests, and those of 14 widely used crates, test by test between LLVM and Cranelift: no wrong answer seen
  (11 tests that ran out of time have none), and five causes of difference, among them `_mm_min_pd`/`_mm_max_pd` (missing from build 5, #56), `cfg(target_feature)` (only SSE2 under
  Cranelift) and more stack per call. Build and tests together took 9%
  longer on Cranelift over the 32 repositories (one run each, 4-CPU Xeon VM, x86_64 Linux, 2026-12-22).
- Deep recursion can overflow the stack on Cranelift where it doesn't on LLVM: its frames are larger (rok's
  `an_inferred_type_may_be_no_deeper`, 6 of 6 Cranelift runs). So can a test with a time budget its code only just
  meets on LLVM (mek's 30 s property test, `docs/ci-jobs.md`).
- Tests that time a panic closely can fail: Cranelift's binaries are bigger (2.6 times, for spectra's daemon tests), and the
  first backtrace of a process reads all of it (spectra's 30 ms deadline, `docs/ci-jobs.md`). `RUST_BACKTRACE=0` is the fix.
- **Inline asm, backtraces and debuggers**: `Backends` tests them against LLVM for 1.99.1 and 1.100.1 on each host it
  builds: x86_64 Linux, aarch64 Linux and Apple silicon macOS (first run 2026-12-22). gdb is tested on x86_64 Linux
  only, lldb on macOS only.
  - `asm!` gives LLVM's results with inputs, outputs, `inout` and `lateout`, fixed and scratch registers,
    `clobber_abi("C")`, `options(pure, nomem, nostack, preserves_flags, readonly, att_syntax)` (`att_syntax` on x86_64
    only) and `const` operands, at opt-level 0 and 3, and so do `global_asm!` and naked functions, on all three hosts
    (`patches/checks/asm.sh`).
  - `label` blocks of `asm!` (asm goto) compile with patch 0009
    ([#38](https://github.com/tinkworks/brrrlift/issues/38)), and give LLVM's results on all three hosts; in builds up
    to `-17` of 1.99.1 and 1.100.1 they are a compile error. The backend calls each `asm!` as a function, so a jump to
    a label is a return and a branch in the caller.
  - `sym` operands of `asm!`, naming a function or a static, are upstream's `inline_asm_sym` feature, which brrrlift turns
    on ([#37](https://github.com/tinkworks/brrrlift/issues/37)), and give LLVM's results on all three hosts; in builds up
    to `-16` of 1.99.1 and 1.100.1 they are a compile error. The address a function's `sym` gives is that of a wrapper
    calling it, where LLVM gives the function's own. In `global_asm!` and `naked_asm!` a `sym` naming a function that
    isn't exported from its codegen unit compiles but doesn't link ("undefined symbol", upstream's limit):
    `#[no_mangle]` on the function, or LLVM for that crate, is the way round.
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
    with `"unpacked"` and `"packed"` (`patches/checks/lldb.sh`). Stepping past a function's closing brace can take one
    `next` more than on LLVM.
  - gdb breaks on a line, steps over and into calls, `finish`es with the returned value and walks the stack as on LLVM
    (`patches/checks/debugger.sh`). It calls a type's method `{impl#2}::add` where LLVM's build has `Counter::add`.
  - With patch 0008 both debuggers show a function's arguments and local variables, in their scopes, in a build with full
    debuginfo. A variable has its value or none (gdb: `<optimized out>`, lldb: `<variable not
    available>`): none before it is assigned, after it or a part of it is moved, after it is dropped, and, for a
    number, pointer or pair kept in registers, once the code no longer needs all of it (builds up to `-27` can show
    another value for a few instructions then). LLVM's debug builds keep every
    variable to the end of the function, so they show more, and also what is in memory before a variable is assigned
    and after it is moved.
    In an optimized build more variables have none: a number or pointer that Cranelift computes in another way or doesn't
    keep, an `i128` or `u128` in registers, a variable in memory where Cranelift has moved the code or left out a store, and
    one that is assigned more than once where rustc may have given its place to another one. The variables of a function
    that rustc inlined aren't there. A variable declared without a value (`let x;`) can show the one it gets before it is
    assigned. Builds up to `-27` of 1.99.1 and 1.100.1 have only names and types there
    ([#100](https://github.com/tinkworks/brrrlift/issues/100)).
    A generic function of a dependency is compiled from the dependency's MIR, so in one that was built with optimizations, as
    the standard library is, a variable that is assigned more than once has none in an unoptimized build either. LLVM shows
    the other variable's value there: `mid` in the `merge` of a slice's `sort` is 40 where it is 100. Left, in such a function
    of a few lines only: one that shares its place with a value without a name can show that. Builds up to `-30` show what
    LLVM shows
    ([#112](https://github.com/tinkworks/brrrlift/issues/112)).
    The variables that an `async` function, block or other coroutine keeps while it is suspended show in its body in
    each state, and in the code that drops it suspended, up to its last drop. Builds up to `-26` of 1.99.1 and
    1.100.1 have no value for them ([#99](https://github.com/tinkworks/brrrlift/issues/99)). A function with scopes nested more
    than 2,000 deep (each `let` is one) has no variables. A closure that uses only what is behind a `&str`, slice,
    `&dyn` or `Box` of one captures that: its variable is a `str`, without a length, so gdb prints its address, as on
    LLVM. Builds up to `-25` show no value for it ([#98](https://github.com/tinkworks/brrrlift/issues/98)).
    `patches/checks/locals.sh` stops a program 104 times and steps through all of it, and fails if the backend's
    build shows another value than LLVM's; where LLVM's has none, it prints the backend's. A coroutine shown as a whole may
    differ in lldb, which shows one variant of it whatever state it is in, and so memory that holds nothing: the check only
    counts those. It also builds that program and `patches/checks/optimized.rs` with `-O` on the backend, and goes through
    the second one instruction at a time: each value must be one that LLVM's unoptimized build has at that line.
    And it builds a program without optimizations whose dependency (`patches/checks/dependency.rs`) has them, and again
    without.
    The code is the same as without the patch, except where an `i128` or `u128` is in registers: there Cranelift may
    choose other registers, with a move more or less, and on x86_64 a product with a constant reads it from memory.
    `patches/checks/same-code.sh` compares the other instructions of 616 functions. On aarch64 such a number has no value
    if it is a complement (`!x`) that only an `&`, `|` or `^` needs, or an `^` that only a `!` needs: Cranelift makes one
    instruction of the two ([#105](https://github.com/tinkworks/brrrlift/issues/105)).
    nagz's test build (`cargo test --workspace --no-run`, `debug = "full"`, not incremental, nagz at
    `0141d80`, 1.100.1, 2 cores of a 16-core Mac in use by other builds, 2026-12-22, median of 3) takes 20.9 s, 19.8 s
    without the patch and 27.2 s on LLVM; its objects and rlibs are 436 MB, 373 MB and 521 MB. Builds before the patch have
    no variables at all ([#36](https://github.com/tinkworks/brrrlift/issues/36)), and those up to `-24` of 1.99.1 and
    1.100.1 no value for an `i128` or `u128` in registers ([#97](https://github.com/tinkworks/brrrlift/issues/97)).
  - With patch 0006 both debuggers print a static of these types as on LLVM: structs, tuple structs, generic and
    packed ones, enums (fieldless, with fields, with negative tags, niche-encoded like `Option<&T>` and
    `Option<Option<bool>>`), unions, references, raw pointers, `Box`, `&str`, slices, trait objects, function
    pointers, atomics and recursive types; `Vec`, `String`, `HashMap`, `Rc`, `Arc`, `Cell` and `RefCell` through
    rustc's pretty printers, which gdb now loads from the program (`.debug_gdb_scripts`), as from LLVM's.
    `patches/checks/debug-types.sh` prints 67 statics with `print` and `ptype` in gdb on x86_64 Linux and with `target
    variable` in lldb on macOS, compares each with LLVM's, and runs `llvm-dwarfdump --verify` on the backend's
    objects. Closures show what they captured, and coroutines (`async` functions and blocks) their state, with the
    variables kept in it, as on LLVM; the check prints 12 of them, locals since no static can name their types. Two kinds
    show more than on LLVM. A function item is `fn(i32) -> i32 {path::of::function}`, where LLVM's build shows an address
    read from bytes that aren't the item's. An enum with a 128-bit tag, such as `Option<u128>`, shows its variant, where
    gdb can't read LLVM's and lldb shows a `Some(1 << 100)` as `None`; but it shows as raw bytes where the low 32 bits of
    the tag don't tell its variants apart, `Option<NonZeroU128>` for one. Builds up to `-18` show closures, coroutines,
    function items and all those enums as raw bytes ([#55](https://github.com/tinkworks/brrrlift/issues/55)).
    With `debug = 1` there are no types and no statics, as on LLVM. Builds before `-11` show every struct and enum as
    raw bytes, and a `&str` or a slice as a bare pointer ([#49](https://github.com/tinkworks/brrrlift/issues/49)).
  - On Linux, with patch 0010, gdb prints a pointer to a string literal, vtable or other constant without a name as the
    address alone, as on LLVM. Builds before the patch add a label, `0x5555555bdee8 <.Ldata92>`; the address is right
    ([#54](https://github.com/tinkworks/brrrlift/issues/54)). The object keeps the symbol, without its name.
- `opt-level` overrides do less: Cranelift's optimizer is not LLVM's.
- Windows hosts: the names are there, the build has not been run.
- Keep shipped artifacts on LLVM.
