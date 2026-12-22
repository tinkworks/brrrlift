# Peak memory: Cranelift against LLVM

The question ([#32](https://github.com/tinkworks/brrrlift/issues/32)): a large build was killed for lack of memory on
every Cranelift run and passed on every LLVM run. Is that Cranelift itself, or how many rustcs run at once?

**Answer: neither back end needs clearly more on the two workspaces measured, and the job count moves the peak far more
than the back end does. Why the issue's build was killed only on Cranelift is still open: both of its legs ran at the
same job count.** At the same settings, a Cranelift build peaked at 0.89 to 1.00 times the anon memory of an LLVM one,
and its largest rustc at 0.90 to 0.98 times. On the largest crate measured,
rust-analyzer's `hir_ty`, Cranelift's rustc peaked at 1056 MiB against LLVM's 1101 MiB (**0.96**, one job,
codegen-units 256); the whole build at 900 against 934 MiB (0.96). The largest link takes more on
Cranelift, 1.11 to 1.14 times, and so do some crates: `intern` 453 against 385 MiB (1.17 to 1.19 times over the four
cells). Going from one job to cargo's default (4 here) raised the build's peak 1.7 to 2.4 times on both back ends,
while the largest single rustc grew by 0 to 10%: the rise is rustcs running side by side, not any one of them growing.

| Workspace, codegen-units 256 | Build peak (anon), 1 job | 4 jobs | Largest rustc, 1 job | 4 jobs | Largest link |
| --- | --- | --- | --- | --- | --- |
| rust-analyzer, LLVM | 934 MiB | 1687 MiB (×1.81) | 1101 MiB (`hir_ty`) | 1137 MiB (+3%) | 1333 MiB |
| rust-analyzer, Cranelift | 900 MiB | 1600 MiB (×1.78) | 1056 MiB (`hir_ty`) | 1071 MiB (+1%) | 1504 MiB |
| ripgrep, LLVM | 215 MiB | 510 MiB (×2.37) | 326 MiB (`regex_automata`) | 326 MiB (+0%) | 174 MiB |
| ripgrep, Cranelift | 216 MiB | 452 MiB (×2.09) | 317 MiB (`regex_automata`) | 318 MiB (+0%) | 194 MiB |

Medians of 3 runs, LLVM and Cranelift alternating, every one of the 48 builds passed and none was OOM-killed. This
does not reproduce the failure in the issue, and does not explain it: what differs from it is listed under "Not
measured". It says that on these two workspaces most rustcs, the largest among them, took no more memory on Cranelift
than on LLVM (the middle crate of rust-analyzer 0.98 times; 34 to 43 of 206 took more, most by under 5%), and that the
number of rustcs cargo runs at once moves the peak by far more than the back end does.

The issue's other observation, Cranelift slower in the same phase, is not seen here either: Cranelift built
rust-analyzer in 0.81 to 0.92 of LLVM's time.

## The machine and the builds

- 2026-12-22, a 4 vCPU Intel Xeon @ 2.20GHz VM, x86_64 Linux 6.1, 3.85 GiB of memory, no swap. Every build ran in a
  cgroup whose ancestor had `memory.max` 3.47 GiB; no build reached it (the largest `memory.peak` was 2470 MiB).
- rustc 1.100.1 (`20ddd0171`, 2026-11-25), and the published backend build `rustc-1.100.1-5`.
- ripgrep at [`3e85c6c`](https://github.com/BurntSushi/ripgrep/commit/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f),
  `cargo build --locked` (51 rustcs, 15 links). rust-analyzer at
  [`f7b00e7`](https://github.com/rust-lang/rust-analyzer/commit/f7b00e7289dc3bf8fb2674932b902f5429c2246d),
  `cargo build --locked -p rust-analyzer` (239 rustcs on LLVM and 240 on Cranelift, 39 links). Each checkout's
  `rust-toolchain.toml` was set to 1.100.1.
- Every build: a fresh target directory on disk (ext4), removed after it, `CARGO_INCREMENTAL=0`, the dependencies
  fetched first. The workspace's own crates at `opt-level = 0`, line-tables-only debuginfo and the cell's
  codegen-units; the dependencies at codegen-units 256 and the profile's opt-level: 0, but for the eight that
  rust-analyzer's own `[profile.dev.package]` builds at 3 (rowan, salsa, serde and others), on both back ends.
- Load: the 1-minute load average at each build's start was 0.1 to 1.4 before one-job builds (3.7 before the first
  rust-analyzer one, right after ripgrep's last 4-job build) and 0.9 to 4.1 before 4-job ones: mostly the build
  before it. Besides git and file reads, one short test build of this repository ran beside ripgrep's one-job,
  codegen-units 256 runs, around 12:47 UTC; it ran outside the build's cgroup, so it is in no build peak, but it may
  be in those runs' wall times.

Reproduce, in the checkout, with the backend installed (`brrrlift install`):

```bash
MEASURE_JOBS="1 default" MEASURE_CGUS="256 16" python3 scripts/measure-memory.py matrix 'cargo build --locked -p rust-analyzer'
```

The raw records are in [`memory-runs/`](memory-runs/): `runs.tsv` (one line per build), `machine.txt`, and one
`.procs.tsv` per build with every rustc and link, its crate, its settings, its wall time and its `ru_maxrss`. The
tables below are `scripts/measure-memory.py table` and `top` over them, as printed:

```bash
MEASURE_OUT=docs/memory-runs/rust-analyzer python3 scripts/measure-memory.py table
MEASURE_OUT=docs/memory-runs/rust-analyzer python3 scripts/measure-memory.py top default 256
```

## Which peak is which

- **Build peak MiB** is the largest `anon` of the build's cgroup, sampled every 0.1 s: the memory the build can't give
  back. It is what an OOM kill is about.
- **Build peak, cgroup memory.peak** is the kernel's peak of everything charged to the cgroup, page cache included: the
  objects and rlibs the build wrote stay cached until reclaimed. It is higher, and much of it can be reclaimed under a
  limit.
- **Largest rustc and largest link** are `ru_maxrss` from `wait4` for one process: its resident pages, with the
  compiler's (and the backend's) shared library pages in them. That is why ripgrep's one-job build peak (215 MiB anon)
  is below its largest rustc (326 MiB). A link is measured apart from the rustc that started it.

## rust-analyzer

`cargo build --locked -p rust-analyzer`, memory.max -, rustc 1.100.1-20ddd0171:

| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Runs: passed, failed | Wall s | Build peak MiB | Build peak, cgroup memory.peak MiB | Largest rustc, ru_maxrss MiB | Largest link, ru_maxrss MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 256 | profile | llvm | cgroup anon | 3, 0 | 486.0 (456.8–487.6) | 934 (929–937) | 2169 (1897–2187) | 1101 (1099–1103) (hir_ty) | 1333 (1330–1340) (rust_analyzer) |
| 1 | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 391.8 (389.0–412.3) | 900 (896–900) | 2212 (2122–2215) | 1056 (1053–1056) (hir_ty) | 1504 (1499–1519) (rust_analyzer) |
| 1 | 16 | profile | llvm | cgroup anon | 3, 0 | 430.9 (418.5–434.1) | 1012 (1001–1013) | 2121 (2118–2123) | 1177 (1176–1177) (hir_ty) | 1289 (1288–1290) (rust_analyzer) |
| 1 | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 355.0 (341.3–356.8) | 944 (938–945) | 2257 (2248–2263) | 1103 (1102–1104) (hir_ty) | 1465 (1455–1468) (rust_analyzer) |
| default | 256 | profile | llvm | cgroup anon | 3, 0 | 103.6 (102.4–105.1) | 1687 (1640–1704) | 2434 (2339–2444) | 1137 (1136–1143) (hir_ty) | 1334 (1334–1334) (rust_analyzer) |
| default | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 95.5 (92.3–99.8) | 1600 (1588–1653) | 2411 (2376–2450) | 1071 (1070–1074) (hir_ty) | 1503 (1499–1503) (rust_analyzer) |
| default | 16 | profile | llvm | cgroup anon | 3, 0 | 101.3 (100.4–103.2) | 1740 (1676–1756) | 2462 (2461–2467) | 1293 (1286–1300) (hir_ty) | 1287 (1285–1293) (rust_analyzer) |
| default | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 92.7 (92.4–94.1) | 1583 (1567–1595) | 2464 (2448–2470) | 1167 (1163–1169) (hir_ty) | 1470 (1465–1470) (rust_analyzer) |

Cranelift's median over LLVM's, runs that passed:

| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Wall | Build peak | Build peak, memory.peak | Largest rustc | Largest link |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.81 | 0.96 | 1.02 | 0.96 | 1.13 |
| 1 | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.82 | 0.93 | 1.06 | 0.94 | 1.14 |
| default | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.92 | 0.95 | 0.99 | 0.94 | 1.13 |
| default | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.92 | 0.91 | 1.00 | 0.90 | 1.14 |

The largest processes, 4 jobs, codegen-units 256 (`top default 256`; each run's largest of a name, then the median):

| Process | Crate | LLVM MiB | Cranelift MiB |
| --- | --- | --- | --- |
| link | rust_analyzer | 1334 | 1503 |
| rustc | hir_ty (lib) | 1137 | 1071 |
| rustc | rust_analyzer (lib) | 1053 | 975 |
| rustc | hir_def (lib) | 822 | 777 |
| rustc | ide_assists (lib) | 685 | 630 |
| rustc | gen_lsp_types (lib) | 661 | 663 |

## ripgrep

`cargo build --locked`, memory.max -, rustc 1.100.1-20ddd0171:

| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Runs: passed, failed | Wall s | Build peak MiB | Build peak, cgroup memory.peak MiB | Largest rustc, ru_maxrss MiB | Largest link, ru_maxrss MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 256 | profile | llvm | cgroup anon | 3, 0 | 60.8 (60.4–64.0) | 215 (213–216) | 418 (418–423) | 326 (324–326) (regex_automata) | 174 (174–174) (rg) |
| 1 | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 49.6 (49.6–51.5) | 216 (216–217) | 442 (442–443) | 317 (316–318) (regex_automata) | 194 (194–195) (rg) |
| 1 | 16 | profile | llvm | cgroup anon | 3, 0 | 55.3 (54.2–56.4) | 215 (215–216) | 415 (412–417) | 326 (326–327) (regex_automata) | 168 (167–168) (rg) |
| 1 | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 47.2 (46.4–47.7) | 215 (211–215) | 436 (431–436) | 317 (317–317) (regex_automata) | 189 (188–189) (rg) |
| default | 256 | profile | llvm | cgroup anon | 3, 0 | 11.8 (11.7–12.2) | 510 (484–521) | 628 (614–637) | 326 (326–327) (regex_automata) | 175 (173–175) (rg) |
| default | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 11.4 (11.3–11.6) | 452 (426–483) | 570 (538–596) | 318 (317–318) (regex_automata) | 194 (194–194) (rg) |
| default | 16 | profile | llvm | cgroup anon | 3, 0 | 12.2 (12.0–12.3) | 508 (499–509) | 619 (615–627) | 327 (327–327) (regex_automata) | 167 (167–169) (rg) |
| default | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 3, 0 | 11.0 (10.9–11.2) | 460 (448–464) | 561 (556–578) | 318 (318–318) (regex_automata) | 188 (188–189) (rg) |

Cranelift's median over LLVM's, runs that passed:

| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Wall | Build peak | Build peak, memory.peak | Largest rustc | Largest link |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.82 | 1.00 | 1.06 | 0.97 | 1.11 |
| 1 | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.85 | 1.00 | 1.05 | 0.97 | 1.12 |
| default | 256 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.97 | 0.89 | 0.91 | 0.98 | 1.11 |
| default | 16 | profile | clif rustc-1.100.1-5 | cgroup anon | 0.90 | 0.91 | 0.91 | 0.97 | 1.13 |

## Jobs, or one rustc's threads?

With `CARGO_BUILD_JOBS=1`, cargo's jobserver has one token, and a rustc gets no token beyond its own: its codegen runs
on one thread beside the main one. At the default, a rustc can take more tokens and have more codegen units in memory
at once. So a one-job build is also a build of narrower rustcs, and the job count could raise the peak through either.
Comparing the largest single rustc separates the two: from one job to four it grew 0% on ripgrep and 1 to 10% on
rust-analyzer (the most at codegen-units 16, whose units are larger), while the build's peak grew 68 to 137%. Each job
beyond the first added about 210 to 250 MiB to rust-analyzer's anon peak and 80 to 100 MiB to ripgrep's.

## Cranelift's source

Both back ends run under the same scheduler, rustc_codegen_ssa's coordinator; nothing found in
`rustc_codegen_cranelift` holds more in memory than LLVM's side does. At rustc 1.100.1's commit
[`20ddd0171`](https://github.com/rust-lang/rust/tree/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf):

- `rustc_codegen_cranelift` implements the coordinator's `ExtraBackendMethods` and `WriteBackendMethods`
  ([aot.rs#L268-L385](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/compiler/rustc_codegen_cranelift/src/driver/aot.rs#L268-L385)),
  so how many codegen units are in memory at once is decided by the same code as for LLVM: the main thread codegens
  the next unit only when the queue is not "full enough" for the workers running
  ([write.rs#L1804-L1857](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/compiler/rustc_codegen_ssa/src/back/write.rs#L1804-L1857),
  [base.rs#L848-L870](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/compiler/rustc_codegen_ssa/src/base.rs#L848-L870)),
  and workers run on jobserver tokens.
- A queued Cranelift unit is the unit's functions lowered to Cranelift IR
  ([aot.rs#L146-L203](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/compiler/rustc_codegen_cranelift/src/driver/aot.rs#L146-L203)),
  where LLVM's is an LLVM module.
- A finished unit's object is written to its file at once and dropped
  ([aot.rs#L83-L144](https://github.com/rust-lang/rust/blob/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/compiler/rustc_codegen_cranelift/src/driver/aot.rs#L83-L144)):
  objects do not stay in memory until the link.

The larger link fits the larger objects Cranelift writes ([a Cranelift target directory is 1.2 to 2.4 times an LLVM
one](ci-jobs.md)). No patch: the largest rustcs and the whole build take no more than on LLVM. Why `intern` does was not looked into.

## Uncertainty

- One machine, three runs a cell. The ranges are in the tables; within a cell they are mostly under 5%, up to 13%, smaller than
  the one-job against four-job difference and about the size of the Cranelift against LLVM one. So: Cranelift is not
  higher, and may be a few percent lower; the job count is the large effect.
- The per-process peaks are `ru_maxrss`, which counts shared library pages and other file pages, such as what a linker
  maps. So the link's 11 to 14% is not shown to be memory that a build can't give back. The build peak is sampled every 0.1 s, so
  a shorter spike can be missed.
- A Python process stays beside each rustc and each link, on both back ends, and counts in the build's peak.
- Two workspaces. A workspace whose largest rustcs are larger, or that links many large test binaries at once, scales
  the same way only if its crates behave like these.

## Not measured

Nothing that was tried failed to fit. Not tried, so not estimated:

- Dependencies at `opt-level = 2` (the issue's setting) and codegen-units 1: left out to finish in an afternoon.
- `cargo test --no-run`, which links a test binary per test target: the links, where Cranelift takes 11 to 14% more,
  would run side by side there.
- The issue's workspace, and the backend build the issue used (`rustc-1.99.1-2`). The script measures any
  checkout with one command (its usage text), on a larger machine.
- The records of the earlier, longer run of this measurement were lost with the VM that held them; every number here
  is from the run above, with the script in this pull request. Each of its 48 rows has `build_peak_from` `cgroup anon`
  and exit 0, each workspace has one command and one memory limit (none of its own), and every target directory was
  on disk (ext4), not tmpfs.
