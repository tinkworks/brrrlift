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
- **2026-12-22 — brrrlift is never slower than LLVM by default.** The default sends a crate to Cranelift only where
  that pays; the fastest cold build (every crate on Cranelift, `--all-cranelift`) is a mode you ask for, and the
  fastest rebuild after an edit is later work.
- Unit tests live in the module. `tests/cli.rs` runs the built binary. Tests write only under
  `CARGO_TARGET_TMPDIR`.
- A number in the README names the machine, the date and the command that reproduces it.

## Map

- `src/plan.rs`: the decisions, no I/O: reading `rustc -vV`, where a backend lives and what a release calls it,
  the wrapper's rustc arguments (which crates stay on LLVM), `SHA256SUMS`. Must not break: a backend is keyed by the
  compiler's full commit, and is only ever loaded into that compiler; which back end builds a crate is a function of
  its rustc command line and the mode alone, and each mode has its own target directory (cargo can't tell them apart).
- `src/main.rs`: the commands, and the `RUSTC_WRAPPER` mode (cargo runs `brrrlift <rustc> <args>`).
  Must not break: `RUSTC_BOOTSTRAP` goes to rustc only, never to cargo or build scripts.
- `src/patches.rs`, `patches/`: what brrrlift changes in upstream's source, each until upstream has it. A patch
  that is in the source already is skipped; one that neither applies nor is there fails the build. The patched source
  is keyed by the commit and the patches' hash, and only ever appears whole.
- `patches/checks/x86-intrinsics.rs`: runs each intrinsic a patch adds or changes, built with LLVM and with the backend; `Backends` compares
  the two outputs.
- `docs/ci-jobs.md`, `scripts/measure-job.sh`: which CI jobs and modes gain from Cranelift, measured, and the script
  that measures a job (`scripts/o0-only-wrapper.sh` is the mixed experiment's wrapper).
- `tests/cli.rs`: the binary against a fake rustc and cargo, releases from `file://`; real cargo for switching modes.
- `tests/mixed-backends/`: a workspace whose LLVM and Cranelift crates call each other; Backends runs it against the
  real backend (`the_two_back_ends_fit_together_in_one_program`).
- `toolchains.txt`: the stable toolchains with a published backend.
- `.github/workflows/backends.yml`: builds and publishes them per host.

## Next

1. First `Backends` run on main, then `brrrlift install` on a Mac (aarch64-apple-darwin never built here yet).
2. Consumers: mek machines (backend file per toolchain in the image), ci-setup (fetch it keyed with the
   toolchain), a non-required simee lane (`brrrlift cargo nextest run`).
3. CLI releases through rust-build's `releases.py add`, so `cargo binstall brrrlift` works.
4. Send `patches/` upstream to rust-lang/rustc_codegen_cranelift, and drop each once a pinned toolchain has it.

## Validate

```bash
cargo fmt --check && cargo lint && cargo t
```

CI also runs `cargo deny`, repo-rules (`repo-rules.toml`), lock-rules, `cargo shear`, actionlint, zizmor,
shellcheck and typos. `ci` is the one check to require. `ci/tools.txt` and `ci/tools.sha256` pin repo-rules and
lock-rules, released binaries that `scripts/pinned-binary.sh` downloads and checks; they are copied from the
template, so a bump is made there and copied out, never here.

## Releasing

The CLI releases like every tinkworks tool: [RELEASING.md](RELEASING.md). The backends release separately, per
toolchain, from `.github/workflows/backends.yml`.

## Main is red

The run summary lists the merges it covers. Run the failed test alone at a commit in that range
until you find the one that broke it, then fix forward:

```bash
gh workflow run ci.yml -f job=rust -f ref=<full sha> -f test='test(=name)'
```
