# brrrlift

Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.

## Rules

- Work on a branch and open a pull request. Never push to `main`.
- A check answers in under a second. Work grows with the change or the named target, never with the
  size of the repository.
- Never report success for work that didn't happen: no match, no input or an unreadable file is an
  error with its own exit code.
- A new dependency needs a reason: `default-features = false`, only the features used, one version
  of every crate (`deny.toml`).
- No `unsafe`.
- **2026-12-22, the owner: pursue all three goals; the first is the default.** (1) Never slower than LLVM, build and
  tests together. (2) The fastest rebuild after an edit: not built yet. (3) The fastest cold build, every crate on
  Cranelift, as a setting: `--all-cranelift`. Our reading of (1), from `docs/ci-jobs.md`: no crate goes to Cranelift
  by default.
- Unit tests live in the module. `tests/cli.rs` runs the built binary. Tests write only under
  `CARGO_TARGET_TMPDIR`.
- A number in the README names the machine, the date and the command that reproduces it.

## Map

- `src/plan.rs`: the decisions, no I/O: reading `rustc -vV`, where a backend lives and what a release calls it,
  the wrapper's rustc arguments (which crates stay on LLVM), `SHA256SUMS`. Must not break: a backend is keyed by the
  compiler's full commit, and is only ever loaded into that compiler; which back end builds a crate is a function of
  its rustc command line and the mode alone, and each mode has its own target and build directory.
- `src/main.rs`: the commands, and the `RUSTC_WRAPPER` mode (cargo runs `brrrlift <rustc> <args>`).
  Must not break: `RUSTC_BOOTSTRAP` goes to rustc only, never to cargo or build scripts; and another backend compiles
  every crate again: cargo knows the backend only by the line the wrapper adds to `rustc -vV` (`version`). Old
  backends' crates are never removed, only said, and a sixth backend in one target directory is refused: cargo holds no
  lock while tests run.
- `src/limits.rs`: what memory a build may use: the limits of the process's cgroup (v2 and v1, every parent) and the
  machine, and the budget. Must not break: a limit that can't be read is said, and one whose use can't be read
  leaves no room.
- `src/ledger.rs`: admission in the wrapper: a rustc waits until what it needed last time fits. Must not break: a
  rustc always starts when none runs, a wrapper that is gone (killed) never holds a place, and a build with memory to
  spare doesn't wait.
- `scripts/check-memory-limit.py`: both on real Linux, in CI's `rust` job: a cgroup limit, real cargo and rustc, real
  out-of-memory kills, each also with brrrlift's memory handling off, where the build must fail.
- `src/patches.rs`, `patches/`: what brrrlift changes in upstream's source, each until upstream has it. A patch
  that is in the source already is skipped; one that neither applies nor is there fails the build. The patched source
  is keyed by the commit and the patches' hash, and only ever appears whole.
- `patches/checks/x86-intrinsics.rs`: runs each intrinsic a patch adds or changes, built with LLVM and with the backend; `Backends` compares
  the two outputs.
- `docs/memory.md`, `scripts/measure-memory.py`, `scripts/gen-link-workspace.py`: peak memory, Cranelift against
  LLVM, measured, and a generated workspace shaped like issue 31's build. `scripts/simulate-waits.py` replays the
  records through the waits.
- `scripts/check-panics.sh`, `patches/checks/panics/`: a program of two crates that catches panics, built with LLVM, the
  backend and both; and a `no_std` crate with `panic = "abort"`; `Backends` compares what they print, on every host.
- `patches/checks/backtrace.sh`, `debugger.sh`, `lldb.sh`: backtraces, gdb (Linux) and lldb (macOS) on programs built with
  LLVM and with the backend; `Backends` runs each where it applies.
- `patches/checks/debug-types.sh`, `debug-types.rs`: 67 statics and 12 locals (closures, coroutines), covering every kind of
  type patch 0006 describes, printed in gdb and lldb on LLVM's build and the backend's; 15 function items and enums with a
  128-bit tag, which must show what the source says; and `llvm-dwarfdump --verify` on the backend's objects. Must not break:
  a type the backend can't describe shows as its bytes, never as a wrong value.
- `patches/checks/locals.sh`, `locals.rs`, `locals.py`: arguments and local variables, a coroutine's too, stopped at calls and stepped
  through, in gdb and lldb on LLVM's build and the backend's, and the addresses of captured `str`s, slices and `dyn`s.
  `optimized.rs` is built with `-O` and gone through by instruction: each function is a way an optimized build could show a wrong value.
  `dependency.rs`, `dependent.rs`: generic functions of a dependency built with `-O` and without, in an unoptimized program.
  Must not break: a variable shows its value or that it has
  none, never bytes that aren't its value; and debug info doesn't grow with the square of a function's `let`s.
- `patches/checks/same-code.sh`, `same-code.rs`: 616 functions with an `i128` or `u128` variable, built on the backend with full
  debug info and with `debug = 1`. Must not break: patch 0008 makes Cranelift choose no other instructions.
- `docs/ci-jobs.md`, `scripts/measure-job.sh`: which CI jobs and modes gain from Cranelift, measured, and the script
  that measures a job (`scripts/o0-only-wrapper.sh` is the mixed experiment's wrapper).
- `scripts/measure.sh`: the README's build-time table: a repository's build steps on LLVM, Cranelift or mixed, one
  perf-report report per run, and perf-report's verdicts. Must not break: a step that fails leaves no report.
- `tests/cli.rs`: the binary against a fake rustc and cargo, releases from `file://`; real cargo for switching modes.
- `tests/mixed-backends/`: a workspace whose LLVM and Cranelift crates call each other; Backends runs it against the
  real backend (`the_two_back_ends_fit_together_in_one_program`).
- `toolchains.txt`: the stable toolchains with a published backend.
- `.github/workflows/backends.yml`: builds and publishes them per host.
- `.github/workflows/app-broker.yml`, `.github/workflows/ci-tick.yml`, `.github/workflows/travel-sweep.yml`,
  `.claude/briefs/`: for cloud sessions, generated by
  tinkworks/waaagh: the first acts as the App for them, the second labels a pull request when its CI ends,
  the third adds a label again that no session took, the briefs are their instructions. No workflow of these is a check to require.

## Next

1. First `Backends` run on main, then `brrrlift install` on a Mac (aarch64-apple-darwin never built here yet).
2. Consumers: mek machines (backend file per toolchain in the image), ci-setup (fetch it keyed with the
   toolchain), a non-required simee lane (`brrrlift cargo --all-cranelift nextest run`).
3. CLI releases through rust-build's `releases.py add`, so `cargo binstall brrrlift` works.
4. Send `patches/` upstream to rust-lang/rustc_codegen_cranelift, and drop each once a pinned toolchain has it.

## Validate

```bash
cargo fmt --check && cargo lint && cargo t
```

CI also runs `cargo deny`, repo-rules (`repo-rules.toml`), lock-rules, `cargo shear`, actionlint, zizmor,
shellcheck and typos. On a pull request it also runs nagz on what the change adds. nagz is advisory: it only warns and
never fails the job, and a warning on a file in `patches/checks` can be one to ignore. `ci` is the one check to require.
`ci/tools.txt` and `ci/tools.sha256` pin lock-rules, nagz, release-plan and repo-rules, released binaries that
`scripts/pinned-binary.sh` downloads and checks; they are copied from the template, so a bump is made there and copied
out, never here.

## Releasing

The CLI releases like every tinkworks tool: [RELEASING.md](RELEASING.md). The backends release separately, per
toolchain, from `.github/workflows/backends.yml`.

## Main is red

The run summary lists the merges it covers. Run the failed test alone at a commit in that range
until you find the one that broke it, then fix forward:

```bash
gh workflow run ci.yml -f job=rust -f ref=<full sha> -f test='test(=name)'
```
