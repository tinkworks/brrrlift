# brrrlift

Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.

Upstream's backend, [`rustc_codegen_cranelift`](https://github.com/rust-lang/rustc_codegen_cranelift), ships
only as a nightly rustup component. brrrlift builds it from the exact rust-lang/rust commit your pinned stable
compiler was built from, links it against that compiler's `rustc-dev`, and loads it into that compiler. No fork,
no patches: the source is upstream's, at the commit `rustc -vV` names.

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

It pays where much code is generated: cold builds and first test builds. Not the incremental loop.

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
| `brrrlift build [--toolchain T] [--out DIR]` | fetches only `compiler/rustc_codegen_cranelift` at the compiler's commit (about 10 MB, a second), applies `patches/`, adds `rustc-dev` and `llvm-tools`, builds it (with `unwinding` on Linux), compiles and runs a smoke program (which catches a panic where it unwinds), installs it. `--out` also writes the release asset and its `SHA256SUMS` line |
| `brrrlift install [--toolchain T] [--tag TAG]` | downloads the newest build for the toolchain from this repository's releases (or `TAG`, such as `rustc-1.100.1-2`), checks the SHA-256, installs it |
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
tag=rustc-1.100.1-2
curl -fsSL "https://github.com/tinkworks/brrrlift/releases/download/$tag/SHA256SUMS"
# <sha256>  librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
url=https://github.com/tinkworks/brrrlift/releases/download/$tag/librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so
curl -fsSL -o backend.so "$url" && echo "<sha256>  backend.so" | sha256sum -c -
brrrlift install --tag "$tag"    # or let brrrlift fetch and check it, then `brrrlift cargo --tag "$tag" ...`
```

Pin a tag `-2` or later, never "the newest": a pin that follows `rustc-<version>` alone gets build 1, which can still be replaced as above.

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
  2026-12-20). With it, simee-core's four panic-catching tests pass. Linux only: on macOS this cg_clif writes a
  `.gcc_except_table` section, a name too long for Mach-O, so the Mac backend still aborts on a caught panic; Windows
  can't unwind under cg_clif at all.
- brrrlift carries one patch until upstream has it (`patches/`): the 256- and 512-bit `pclmulqdq` intrinsics, without
  which crc32fast (png, zip) aborted on a host with VPCLMULQDQ. Other `std::arch` intrinsics may still be missing:
  such code aborts naming the intrinsic.
- Inline asm and debuginfo are not tested here. `opt-level` overrides do less: Cranelift's optimizer is not LLVM's.
- Windows hosts: the names are there, the build has not been run.
- Keep shipped artifacts on LLVM.
