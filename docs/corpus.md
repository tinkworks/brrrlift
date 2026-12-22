# Every tinkworks repository's tests on Cranelift

The question ([#21](https://github.com/tinkworks/brrrlift/issues/21)): do programs built with brrrlift's backend behave
as they do on LLVM? Each public tinkworks repository with Rust code, and a second corpus of widely used crates, ran its
own tests on both backends, and the results were compared test by test, by name.

<!-- results -->
**Status: the run is under way.** Each repository is added here as it finishes; those not run yet are listed
as such, and none of them counts as a result. The explanation of each difference and the unsupported names
follow when it ends. Per-repository results (summary, each test by name on both sides, the reruns) are in
[`docs/corpus-results/`](corpus-results/).

### tinkworks repositories: 3 of 32 finished

| Repository | Commit | Toolchain, backend | LLVM | Cranelift | Differing, after 5 reruns each | Unsupported names in test binaries |
| --- | --- | --- | --- | --- | --- | --- |
| lorz | `1b54428d37ae` | 1.99.1, `rustc-1.99.1-5` | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |
| runz | `3c7e94f9ac61` | 1.99.1, `rustc-1.99.1-5` | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |
| tenz | `d714159c953c` | 1.99.1, `rustc-1.99.1-5` | 1 tests: 1 passed | 1 tests: 1 passed | 0 | 0 |

Not finished, not run yet: rune-i18n-lint, rune-render-lint, rune-goldens, kae-spectra-proc, rune-a11y-lint, kae-spectra-sys, rune-web-build, repo-upkeep, kae-spectra-host, perf-report, tlala, brrrlift, lock-rules, repo-rules, ci-verdict, ci-setup, release-plan, one-unit, reseetz, tot, pgmig, erk, rust-build, nagz, rok, pgmem, mek, waaagh, spectra.

### Widely used crates: 0 of 14 finished

| Repository | Commit | Toolchain, backend | LLVM | Cranelift | Differing, after 5 reruns each | Unsupported names in test binaries |
| --- | --- | --- | --- | --- | --- | --- |
None finished yet.

Not finished, not run yet: ryu, half, num-bigint, memchr, hashbrown, crc32fast, chacha20, sha2, blake3, crossbeam, regex-automata, wide, safe_arch, glam.

<!-- /results -->

## How

`scripts/corpus.sh run [NAME...]`, with the repositories in `scripts/corpus.txt` (each at a pinned commit) and the
crates in `scripts/corpus-crates.txt` (each at a release tag, `CORPUS_LIST=scripts/corpus-crates.txt`). For each:

1. A shallow fetch of the commit, and the toolchain the repository pins (`rust-toolchain.toml`), or 1.100.1 for a crate.
2. `cargo nextest run --workspace --no-fail-fast --retries 0` on LLVM, then the same under `brrrlift cargo --tag
   rustc-<version>-5` (build 5, the first with patch 0002; `brrrlift build` where a toolchain has no release), each in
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

`scripts/corpus.sh report` prints the table below from the results, `scripts/corpus.sh intrinsics` the unsupported
names by repository and crate. A new toolchain in `toolchains.txt`: move the commits in the list and run it again;
`CORPUS_BACKEND_BUILD` names another backend build.

The script needs bash 3.2 or later, git, rustup, cargo-nextest and brrrlift; it uses only POSIX `sed`, `awk` and
`grep` options, so it should run on macOS, which has not been tried (no Mac here).

What it does not cover: doc tests (nextest doesn't run them, and rustdoc doesn't build with brrrlift's backend),
features beyond the defaults (and those a list line names), workspaces nested below the root (spikes, fixtures,
benchmarks), and any host but this one.
