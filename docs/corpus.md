# Every tinkworks repository's tests on Cranelift

The question ([#21](https://github.com/tinkworks/brrrlift/issues/21)): do programs built with brrrlift's backend behave
as they do on LLVM? Each public tinkworks repository with Rust code, and a second corpus of widely used crates, ran its
own tests on both backends, and the results were compared test by test, by name.

**Status: the run is under way; the results, each difference explained and the unsupported names follow here when
it ends.**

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
