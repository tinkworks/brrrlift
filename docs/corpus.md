# Every tinkworks repository's tests on Cranelift

The question ([#21](https://github.com/tinkworks/brrrlift/issues/21)): do programs built with brrrlift's backend behave
as they do on LLVM? Each public tinkworks repository with Rust code, and a second corpus of widely used crates, ran its
own tests on both backends, and the results were compared test by test, by name.

<!-- results -->
**Status: finished, 2026-12-22,** all 32 tinkworks repositories and all 14 crates, on the host in each row's
results (Linux x86_64, 4 CPUs). Per-repository results (summary, each test by name on both sides, the reruns) are
in [`docs/corpus-results/`](corpus-results/).

### tinkworks repositories: 32 of 32 finished

| Repository | Commit | Toolchain, backend | Date, host | LLVM | Cranelift | Differing, after 5 reruns each | Unsupported names in test binaries |
| --- | --- | --- | --- | --- | --- | --- | --- |
| brrrlift | `493833527967` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 47 tests: 47 passed | 47 tests: 47 passed | 0 | 0 |
| ci-setup | `56ec38ffd04b` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 237 tests: 235 passed, 2 failed | 237 tests: 235 passed, 2 failed | 0 | 0 |
| ci-verdict | `61561f374973` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 250 tests: 250 passed | 250 tests: 250 passed | 0 | 0 |
| erk | `3c229206c37c` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 611 tests: 611 passed | 611 tests: 611 passed | 0 | 0 |
| kae-spectra-host | `b1e26cc5d322` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 40 tests: 40 passed | 40 tests: 40 passed | 0 | 0 |
| kae-spectra-proc | `10c75995abcb` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 38 tests: 38 passed | 38 tests: 37 passed, 1 failed | 1: 1 the same in the reruns | 0 |
| kae-spectra-sys | `add07df424c9` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 21 tests: 20 passed, 1 skipped | 21 tests: 20 passed, 1 skipped | 0 | 0 |
| lock-rules | `3ed609325626` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 167 tests: 165 passed, 2 skipped | 167 tests: 165 passed, 2 skipped | 0 | 0 |
| lorz | `1b54428d37ae` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |
| mek | `dbf4f542ac6d` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1673 tests: 1669 passed, 2 failed, 2 skipped | 1673 tests: 1669 passed, 2 failed, 2 skipped | 0 | 0 |
| nagz | `a67b69cff719` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 726 tests: 726 passed | 726 tests: 724 passed, 1 timed out, 1 killed by a signal | 2: 1 differs every time, 1 flaky on LLVM too | 0 |
| one-unit | `6852bc8f4ae9` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 262 tests: 262 passed | 262 tests: 262 passed | 0 | 0 |
| perf-report | `d521ff5c7c2c` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 102 tests: 100 passed, 2 failed | 102 tests: 100 passed, 2 failed | 0 | 0 |
| pgmem | `862b4a035af4` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1566 tests: 1558 passed, 3 skipped, 5 timed out | 1566 tests: 1558 passed, 3 skipped, 5 timed out | 0 | 0 |
| pgmig | `35bf900e1eae` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1043 tests: 1042 passed, 1 skipped | 1043 tests: 1042 passed, 1 skipped | 0 | 0 |
| release-plan | `f4ea0c3e0ff7` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 220 tests: 220 passed | 220 tests: 220 passed | 0 | 0 |
| repo-rules | `074bcd7a12ab` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 103 tests: 98 passed, 5 failed | 103 tests: 98 passed, 5 failed | 0 | 0 |
| repo-upkeep | `5789ae7ec6d7` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 68 tests: 68 passed | 68 tests: 68 passed | 0 | 0 |
| reseetz | `f1cb39965680` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 466 tests: 465 passed, 1 skipped | 466 tests: 465 passed, 1 skipped | 0 | 0 |
| rok | `ceb1c3242414` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 941 tests: 893 passed, 45 skipped, 3 timed out | 941 tests: 882 passed, 45 skipped, 13 timed out, 1 killed by a signal | 15: 12 differs every time, 3 the same in the reruns | 0 |
| rune-a11y-lint | `4d7101d82f27` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 40 tests: 40 passed | 40 tests: 40 passed | 0 | 0 |
| rune-goldens | `ea5c7f076b25` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 43 tests: 43 passed | 43 tests: 43 passed | 0 | 0 |
| rune-i18n-lint | `a42cf1f24ebe` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 2 tests: 2 passed | 2 tests: 2 passed | 0 | 0 |
| rune-render-lint | `a5b5cbcf3bf4` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 2 tests: 2 passed | 2 tests: 2 passed | 0 | 0 |
| rune-web-build | `1241e5861305` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 58 tests: 55 passed, 3 failed | 58 tests: 55 passed, 3 failed | 0 | 0 |
| runz | `3c7e94f9ac61` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |
| rust-build | `6a72b5cc6664` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 240 tests: 240 passed | 240 tests: 240 passed | 0 | 0 |
| spectra | `26da687c955c` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 4956 tests: 4950 passed, 1 failed, 4 skipped, 1 other | 4956 tests: 4949 passed, 2 failed, 4 skipped, 1 other | 1: 1 the same in the reruns | 0 |
| tenz | `d714159c953c` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |
| tlala | `a7be076fedb2` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 30 tests: 30 passed | 30 tests: 30 passed | 0 | 0 |
| tot | `24f65a0bbbae` | 1.99.1, `rustc-1.99.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 393 tests: 389 passed, 4 skipped | 393 tests: 389 passed, 4 skipped | 0 | 0 |
| waaagh | `57227a18edb1` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 284 tests: 284 passed | 284 tests: 284 passed | 0 | 0 |

### Widely used crates: 14 of 14 finished

| Repository | Commit | Toolchain, backend | Date, host | LLVM | Cranelift | Differing, after 5 reruns each | Unsupported names in test binaries |
| --- | --- | --- | --- | --- | --- | --- | --- |
| blake3 | `3d2992d47ca4` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 49 tests: 49 passed | 49 tests: 49 passed | 0 | 0 |
| chacha20 | `6b236b758a02` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 4 tests: 4 passed | 4 tests: 4 passed | 0 | 0 |
| crc32fast | `1cc840080a9f` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 16 tests: 16 passed | 16 tests: 16 passed | 0 | 0 |
| crossbeam | `2920c9842902` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 102 tests: 102 passed | 102 tests: 102 passed | 0 | 0 |
| glam | `d902673a966c` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 3589 tests: 3588 passed, 1 skipped | 3589 tests: 3588 passed, 1 skipped | 0 | 0 |
| half | `8cc891f3e4aa` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 45 tests: 45 passed | 45 tests: 45 passed | 0 | 0 |
| hashbrown | `838464314d0f` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 115 tests: 115 passed | 115 tests: 115 passed | 0 | 0 |
| memchr | `9a179612d1a5` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 142 tests: 142 passed | 142 tests: 142 passed | 0 | 0 |
| num-bigint | `65330056d6c0` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 168 tests: 168 passed | 168 tests: 168 passed | 0 | 0 |
| regex-automata | `e6ad938198e6` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 264 tests: 264 passed | 264 tests: 264 passed | 0 | 0 |
| ryu | `f0b52bb194be` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 47 tests: 46 passed, 1 skipped | 47 tests: 46 passed, 1 skipped | 0 | 0 |
| safe_arch | `d45ee8c53c38` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 262 tests: 262 passed | 7 tests: 7 passed | 255: 255 not rerun on both sides (5 and 0 of 5) | 0 |
| sha2 | `9efc7ca3478f` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 14 tests: 14 passed | 14 tests: 14 passed | 0 | 0 |
| wide | `af1f0e869cbd` | 1.100.1, `rustc-1.100.1-5` | 2026-12-22, Linux x86_64, 4 CPUs | 211 tests: 211 passed | 211 tests: 192 passed, 19 killed by a signal | 19: 19 differs every time | 2 |

<!-- /results -->

## Each difference, explained

Each is a test whose result differed in 5 reruns on each side, unless it says otherwise. **No wrong answer seen:** a test that differs
aborted, wasn't built, or ran out of time. One of rok's 11 timeouts was run without its limit and passes; the other 10
were not, so their answers are not known. 21 tests fail or time out on both back ends (`results.tsv`); only the status is
compared, so they show nothing about Cranelift. There are five causes.

- **A missing instruction aborts the program** ([#56](https://github.com/tinkworks/brrrlift/issues/56)). Build 5
  lacked `_mm_min_pd` and `_mm_max_pd` (`llvm.x86.sse2.min.pd`, `max.pd`), which `wide`'s `f64x2` uses with SSE2 alone,
  so on every x86_64 host: 19 of its 211 tests aborted, every time. Patch 0007 adds both; with it all 211 pass.
- **`cfg(target_feature)` is only the SSE2 baseline** ([#57](https://github.com/tinkworks/brrrlift/issues/57)). Given
  rustc directly, the backend reports `fxsr`, `sse`, `sse2` and `x87`, whatever `-Ctarget-cpu` or `-Ctarget-feature`
  says (LLVM: 32 with `-Ctarget-cpu=native`). safe_arch builds with `-Ctarget-cpu=native` and puts its tests behind
  `#[cfg(target_feature = …)]`: LLVM built and passed 262, Cranelift built 7. The 255 count as differences ("missing"
  on Cranelift, so not rerun there); none failed, which is what makes it easy to miss.

- **Packages that a profile optimizes are much slower** ([#15](https://github.com/tinkworks/brrrlift/issues/15), item
  1). brrrlift compiles them with Cranelift too, whose `opt-level = 3` doesn't vectorize. rok asks for `opt-level = 3`
  for blake3 (`pure`), sha2 and Cranelift's own crates, and its tests hash their own executables. On 64 MB at
  `opt-level = 3`, BLAKE3 takes 0.034 s on LLVM and 4.131 s on Cranelift; SHA-256 takes 0.387 s and 1.966 s. 11 rok
  tests run 2–9 s on LLVM and more than nextest's 30 s on Cranelift; one, run without a limit, passes in 33.9 s against
  2.0 s.
- **Cranelift's debug code takes more stack** ([#53](https://github.com/tinkworks/brrrlift/issues/53)): 10–13% more a
  level in ra_ap_syntax's parser (blocks: 4481 bytes against 4064). nagz sizes its threads against stack costs measured
  on LLVM, and its nesting test overflows under Cranelift on `#[cfg(all(all(…)))]` 961 levels deep, where LLVM walks
  all 995 that nagz lets through. rok's `an_inferred_type_may_be_no_deeper` overflows the 2 MiB test thread and passes
  with 2.5 MiB.
- **Timing near a limit, depending on the host** ([#47](https://github.com/tinkworks/brrrlift/issues/47)). Outside
  the optimized packages, Cranelift's code is 1.2–1.6 times slower on these tests, and a test whose LLVM time is close to
  its limit fails. The first pass, on a slower VM, had four (rune-goldens, tlala, ci-verdict twice); on this one, all
  four pass on both sides with room to spare.

Not counted as differing every time: nagz's `a_flat_file_is_checked_however_long_it_is`, which is at nextest's 30 s
limit on LLVM (29.6–30 s, 2 of 5 reruns timed out) and timed out in all 5 on Cranelift; and five that passed 5 of 5 on
both sides in the reruns. Three are rok's, each timed out on one side in the first run (two on LLVM, one on Cranelift).
Two watch a tree of
processes failed once under Cranelift and passed 5 of 5 on both sides in the reruns: spectra's
`measure::tests::a_signal_is_passed_to_the_whole_tree_and_the_record_is_written` (a `sleep` under `sh` was not yet seen
when the signal went out) and kae-spectra-proc's `live::a_child_and_its_child_are_descendants_and_one_group`. Both look
like races that Cranelift's slower code makes likelier; neither repeated.

All of the differences above are from the second pass. A first pass, on a slower VM, was lost with its logs when the VM
restarted, except for the four timing differences in [#47](https://github.com/tinkworks/brrrlift/issues/47).

## Time, build and tests together

The runs were made to compare answers, not speed: one run a side, LLVM always first, on a shared VM, so a small
difference means nothing. Added up, the 32 tinkworks repositories took 2700 s on LLVM and 2934 s on Cranelift (+9%):
builds 1127 and 990 s, tests 1573 and 1944 s. 13 were slower, 11 faster, 8 the same. The 14 crates took 327 and 643 s,
almost all of the difference from two that set `opt-level = 3` for their tests: regex-automata (70 and 324 s) and memchr
(17 and 80 s). So with build 5 and every package on Cranelift, brrrlift is often slower than LLVM for build and tests
together. Each repository's seconds are in its `summary.txt`.

## What the tests don't reach

The backend compiles a trap, and the text `llvm.<name> is not yet supported.`, in place of each intrinsic it lacks, and
the program aborts only if it gets there. In every test binary and every crate's `.rlib` of the Cranelift builds
(`scripts/corpus.sh intrinsics`), there were three such names in build 5, all added since by patch 0007:

| Name | Where | Reached by a test |
| --- | --- | --- |
| `llvm.x86.sse2.min.pd`, `llvm.x86.sse2.max.pd` | wide's test binary (`f64x2` `min`, `max` and what uses them) | yes, 19 tests abort ([#56](https://github.com/tinkworks/brrrlift/issues/56)) |
| `llvm.x86.rdtscp` | safe_arch's library (`read_timestamp_counter_p`) | no |

None in the test binaries and `.rlib` files of the 32 tinkworks repositories and their dependencies; program binaries
that tests start and proc-macro libraries are not searched. The scan was checked on a fixture: a dependency
with `_mm_round_ps` that nothing calls is named (`llvm.x86.sse41.round.ps`). It sees only what Cranelift compiles, and
code behind `cfg(target_feature = "avx2")` and the like is never compiled under it
([#57](https://github.com/tinkworks/brrrlift/issues/57)).

## How

`scripts/corpus.sh run [NAME...]`, with the repositories in `scripts/corpus.txt` (each at a pinned commit) and the
crates in `scripts/corpus-crates.txt` (each at a release tag, `CORPUS_LIST=scripts/corpus-crates.txt`). For each:

1. A shallow fetch of the commit and its submodules, and the toolchain the repository pins (`rust-toolchain.toml`), or
   1.100.1 for a crate.
2. `cargo nextest run --workspace --no-fail-fast --retries 0` on LLVM, then the same under `brrrlift cargo --tag
   rustc-<version>-5` (today: `brrrlift cargo --all-cranelift`, as `scripts/corpus.sh` runs it) (build 5, the first with patch 0002; `brrrlift build` where a toolchain has no release), each in
   its own target directory. Each test's result is read from nextest's status lines (`PASS`, `FAIL`, `SIGABRT`,
   `TIMEOUT`, ...) and checked against nextest's own count of the tests it started, so a line it did not read can't
   pass for a result.
3. Every test whose result differs, or that one side lacks, runs 5 more times on each side. A verdict: "differs every
   time" (5 of 5 against 0 of 5), "intermittent on Cranelift", "flaky on LLVM too", or "the same in the reruns".
4. Every test binary and every crate's `.rlib` of the Cranelift build is searched for `llvm.<name> is not yet
   supported.`, the text the backend compiles in place of an intrinsic it lacks: [what the tests don't
   reach](#what-the-tests-dont-reach).
5. Both target directories are deleted. The results go to `corpus-out/<name>/` only once the repository is finished,
   so a stop half way leaves only `corpus-out/.work`, which the next run deletes; a second `run` skips what is
   finished, unless its commit, toolchain or backend build changed. One that can't be fetched or built goes to
   `corpus-out/.failed/<name>` with its logs and is never read as a result.

`scripts/corpus.sh report` prints the tables above from the results, `scripts/corpus.sh intrinsics` the unsupported
names by repository and crate. A new toolchain in `toolchains.txt`: move the commits in the list and run it again;
`CORPUS_BACKEND_BUILD` names another backend build.

The script needs bash 3.2 or later, git, rustup, cargo-nextest and brrrlift; it uses only POSIX `sed`, `awk` and
`grep` options, so it should run on macOS, which has not been tried (no Mac here).

What it does not cover: doc tests (nextest doesn't run them, and rustdoc doesn't build with brrrlift's backend),
features beyond the defaults (and those a list line names), workspaces nested below the root (spikes, fixtures,
benchmarks), and any host but this one.
