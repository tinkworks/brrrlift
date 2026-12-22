#!/usr/bin/env python3
"""Peak memory and wall time of cold cargo builds, on LLVM or on Cranelift (brrrlift), and the table that compares them.

  measure-memory.py matrix '<cargo command>'
  measure-memory.py run <llvm|clif> <run> <jobs|default> <codegen-units> '<cargo command>'
  measure-memory.py table
  measure-memory.py top <jobs|default> <codegen-units>

Run it in the checkout, with the compiler its rust-toolchain.toml picks and that compiler's backend installed
(`brrrlift install`). The command starts with `cargo`; under `clif` it runs as `brrrlift cargo` (BRRRLIFT, default
`brrrlift`). `matrix` measures every cell, MEASURE_RUNS times each (default 3), LLVM and Cranelift in turn, skips the
builds runs.tsv already has, then prints the table. `run` measures one build. `table` prints the median and range of
each cell, and Cranelift's medians over LLVM's. `top` prints the 10 largest rustcs and links of a cell by peak.

Every build: a fresh target directory, removed after it; no RUSTC_WRAPPER of yours; CARGO_INCREMENTAL=0; the
workspace's own crates at opt-level 0, line-tables-only debuginfo and the cell's codegen-units; the dependencies at
codegen-units 256 and opt-level MEASURE_DEPS_OPT (default: the profile's own).
  - The build's peak: memory.peak of a new cgroup v2 the build runs in (it counts page cache), and the largest anon
    memory sampled every 0.1 s. Without a writable cgroup, the largest sum of RSS over the build's processes, sampled
    from /proc (none on macOS).
  - Each rustc's peak and each link's: wait4's ru_maxrss. A link is run apart from rustc, or rustc's would be the
    linker's: Linux counts a reaped child in its parent's ru_maxrss.

Environment: MEASURE_OUT (default ./measure-out) holds runs.tsv, one line per build, and a .procs.tsv per build, one
line per rustc and link start and end. MEASURE_JOBS (default "1 default"), MEASURE_CGUS ("256 16 1"),
MEASURE_RUNS (3), MEASURE_DEPS_OPT, MEASURE_MEMORY_MAX (the cgroup's memory.max, such as 3500M: a container's limit).
Needs python3 3.8 or later, on Linux or macOS.

On a larger machine, in the checkout:

  brrrlift install && MEASURE_DEPS_OPT=2 python3 measure-memory.py matrix 'cargo test --workspace --no-run --locked'
"""

import os
import re
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

USAGE = 64  # EX_USAGE
NO_INPUT = 66  # EX_NOINPUT
RUNS_HEADER = [
    "backend", "run", "jobs", "cgu", "deps_opt", "wall_s", "exit", "oom_kills", "cgroup_peak_mib", "build_peak_mib",
    "build_peak_from", "rustc_peak_mib", "rustc_peak_crate", "link_peak_mib", "link_peak_crate", "rustcs", "links",
    "unfinished", "load1", "rustc", "backend_build", "finished_utc", "procs", "command",
]
PROCS_HEADER = ["event", "pid", "role", "crate", "kind", "dep", "opt", "cgu", "debug", "start", "wall_s", "maxrss_kib", "status"]


class Fail(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def main(argv):
    if os.environ.get("MEASURE_MEMORY_RECORDS") and len(argv) > 1 and argv[1] not in ("matrix", "run", "table", "top"):
        return link(argv[1:]) if os.environ.get("MEASURE_REAL_LINKER") else rustc(argv[1], argv[2:])
    try:
        if len(argv) == 3 and argv[1] == "matrix":
            return matrix(argv[2])
        if len(argv) == 7 and argv[1] == "run":
            return 0 if measure(*argv[2:])["exit"] == 0 else 1
        if len(argv) == 2 and argv[1] == "table":
            print(table(read_tsv(runs_path())))
            return 0
        if len(argv) == 4 and argv[1] == "top":
            print(top(read_tsv(runs_path()), argv[2], argv[3], out_dir()))
            return 0
    except Fail as e:
        print(f"measure-memory: {e}", file=sys.stderr)
        return e.code
    print(__doc__.strip(), file=sys.stderr)
    return USAGE


# The wrappers: cargo runs `<this> <rustc> <args>`, and that rustc runs this as its linker.


def flag(args, name):
    """The value of `-C name=v` (also `-Cname=v`), or of `--name v` when `name` starts with `--`."""
    for i, a in enumerate(args):
        if name.startswith("--"):
            if a == name and i + 1 < len(args):
                return args[i + 1]
        elif a == "-C" and i + 1 < len(args) and args[i + 1].startswith(name + "="):
            return args[i + 1].split("=", 1)[1]
        elif a.startswith("-C" + name + "="):
            return a.split("=", 1)[1]
    return ""


def without_linker(args):
    """`args` without a `-C linker=...`, and the linker it named (rustc's default, `cc`, when none)."""
    out, linker, i = [], "cc", 0
    while i < len(args):
        if args[i] == "-C" and i + 1 < len(args) and args[i + 1].startswith("linker="):
            linker, i = args[i + 1].split("=", 1)[1], i + 2
        elif args[i].startswith("-Clinker="):
            linker, i = args[i].split("=", 1)[1], i + 1
        else:
            out.append(args[i])
            i += 1
    return out, linker


def kind(args):
    if "--test" in args:
        return "test"
    return flag(args, "--crate-type") or "lib"


def record(fields):
    line = "\t".join(str(f) for f in fields) + "\n"
    fd = os.open(os.environ["MEASURE_MEMORY_RECORDS"], os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    try:
        os.write(fd, line.encode())  # one write to an O_APPEND file: lines from parallel rustcs don't interleave
    finally:
        os.close(fd)


def maxrss_kib(ru):
    return ru.ru_maxrss // 1024 if sys.platform == "darwin" else ru.ru_maxrss  # bytes on macOS, KiB on Linux


def exit_like(status):
    """Exit the way the child did: its code, or its signal, so cargo reports a kill as one."""
    if os.WIFSIGNALED(status):
        sig = os.WTERMSIG(status)
        signal.signal(sig, signal.SIG_DFL)
        os.kill(os.getpid(), sig)
    return os.WEXITSTATUS(status) if os.WIFEXITED(status) else 1


def status_text(status):
    return f"signal {os.WTERMSIG(status)}" if os.WIFSIGNALED(status) else str(os.WEXITSTATUS(status))


def spawn(program, args, env=None):
    pid = os.fork()
    if pid == 0:
        try:
            if env is None:
                os.execvp(program, [program] + args)
            os.execvpe(program, [program] + args, env)
        except OSError as e:
            print(f"measure-memory: can't run {program}: {e}", file=sys.stderr)
        os._exit(127)
    return pid


def rustc(program, args):
    crate = flag(args, "--crate-name")
    if crate in ("", "___"):  # cargo's `rustc -vV` and `--print` probes
        os.execvp(program, [program] + args)
    args, linker = without_linker(args)
    links = os.environ["MEASURE_MEMORY_LINKERS"]
    os.makedirs(links, exist_ok=True)
    # Named as the real linker, so rustc infers the same linker flavor from the name.
    shim = os.path.join(links, os.path.basename(linker))
    if not os.path.exists(shim):
        try:
            os.symlink(os.path.abspath(__file__), shim)
        except FileExistsError:
            pass
    env = dict(os.environ, MEASURE_REAL_LINKER=linker, MEASURE_LINK_CRATE=crate)
    fields = [crate, kind(args), int("--cap-lints" in args), flag(args, "opt-level") or "0",
              flag(args, "codegen-units") or "-", flag(args, "debuginfo") or "0"]
    start = time.time()
    pid = spawn(program, args + ["-C", f"linker={shim}"], env)
    record(["start", pid, "rustc"] + fields + [f"{start:.3f}", "", "", ""])
    _, status, ru = os.wait4(pid, 0)
    record(["end", pid, "rustc"] + fields + [f"{start:.3f}", f"{time.time() - start:.3f}", maxrss_kib(ru), status_text(status)])
    return exit_like(status)


def link(args):
    """Runs the real linker in a process this one never reaps, so rustc's ru_maxrss stays rustc's own."""
    linker, crate = os.environ["MEASURE_REAL_LINKER"], os.environ.get("MEASURE_LINK_CRATE", "")
    env = {k: v for k, v in os.environ.items() if k not in ("MEASURE_REAL_LINKER", "MEASURE_LINK_CRATE")}
    out = os.path.basename(next((args[i + 1] for i, a in enumerate(args[:-1]) if a == "-o"), ""))
    fields = [crate, out or "-", "", "", "", ""]
    read_end, write_end = os.pipe()
    first = os.fork()
    if first == 0:
        os.close(read_end)
        if os.fork() == 0:  # orphaned when `first` exits: its parent becomes init (or a subreaper), not rustc
            start = time.time()
            pid = spawn(linker, args, env)
            record(["start", pid, "link"] + fields + [f"{start:.3f}", "", "", ""])
            _, status, ru = os.wait4(pid, 0)
            record(["end", pid, "link"] + fields + [f"{start:.3f}", f"{time.time() - start:.3f}", maxrss_kib(ru), status_text(status)])
            os.write(write_end, str(status).encode())
        os._exit(0)
    os.close(write_end)
    os.waitpid(first, 0)
    got = b""
    while True:
        chunk = os.read(read_end, 64)
        if not chunk:
            break
        got += chunk
    if not got:
        return 1
    return exit_like(int(got))


# One build.


def out_dir():
    return os.environ.get("MEASURE_OUT", "measure-out")


def runs_path():
    return os.path.join(out_dir(), "runs.tsv")


def read_tsv(path, empty_ok=False):
    try:
        with open(path) as f:
            lines = [l.rstrip("\n").split("\t") for l in f if l.strip()]
    except OSError as e:
        raise Fail(NO_INPUT, f"can't read {path}: {e.strerror}")
    if len(lines) < 2 and not empty_ok:
        raise Fail(NO_INPUT, f"{path} has no records")
    head = lines[0]
    return [dict(zip(head, l)) for l in lines[1:]]


def cargo_args(command, backend, jobs, cgu, deps_opt):
    words = shlex.split(command)
    if not words or words[0] != "cargo":
        raise Fail(USAGE, f"the command starts with cargo: {command}")
    at = 2 if len(words) > 1 and words[1].startswith("+") else 1
    config = ["profile.dev.opt-level=0", 'profile.dev.debug="line-tables-only"', f"profile.dev.codegen-units={cgu}",
              'profile.dev.package."*".codegen-units=256']
    if deps_opt:
        config.append(f'profile.dev.package."*".opt-level={deps_opt}')
    words[at:at] = [w for c in config for w in ("--config", c)]
    if backend == "clif":
        words[0:1] = [os.environ.get("BRRRLIFT", "brrrlift"), "cargo"]
    return words


class Cgroup:
    """A new cgroup v2 beside this process's own, for one build; None where it can't be made."""

    @staticmethod
    def make(name):
        try:
            with open("/proc/self/cgroup") as f:
                own = next(l.split(":", 2)[2].strip() for l in f if l.startswith("0::"))
        except (OSError, StopIteration):
            return None
        parent = os.environ.get("MEASURE_CGROUP_PARENT") or os.path.dirname("/sys/fs/cgroup" + own.rstrip("/"))
        try:
            with open(os.path.join(parent, "cgroup.subtree_control")) as f:
                if "memory" not in f.read().split():
                    return None
            path = os.path.join(parent, name)
            os.mkdir(path)
        except OSError:
            return None
        cg = Cgroup()
        cg.path = path
        limit = os.environ.get("MEASURE_MEMORY_MAX")
        if limit:
            cg.write("memory.max", limit)
            cg.write("memory.swap.max", "0")
        return cg

    def read(self, name):
        with open(os.path.join(self.path, name)) as f:
            return f.read()

    def write(self, name, value):
        with open(os.path.join(self.path, name), "w") as f:
            f.write(value)

    def stat(self, key):
        for line in self.read("memory.stat").splitlines():
            k, v = line.split()
            if k == key:
                return int(v)
        return 0

    def events(self, key):
        for line in self.read("memory.events").splitlines():
            k, v = line.split()
            if k == key:
                return int(v)
        return 0

    def remove(self):
        for _ in range(50):
            try:
                os.rmdir(self.path)
                return
            except OSError:
                time.sleep(0.1)
        print(f"measure-memory: can't remove {self.path}: processes are left in it", file=sys.stderr)


def tree_rss(root):
    """The sum of RSS, in bytes, over `root` and its descendants."""
    parents, rss = {}, {}
    page = os.sysconf("SC_PAGE_SIZE")
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            with open(f"/proc/{pid}/stat") as f:
                stat = f.read()
            fields = stat[stat.rindex(")") + 2:].split()
            parents[int(pid)] = int(fields[1])
            rss[int(pid)] = int(fields[21]) * page
        except (OSError, ValueError, IndexError):
            continue
    total, seen = 0, {root}
    changed = True
    while changed:
        changed = False
        for pid, ppid in parents.items():
            if ppid in seen and pid not in seen:
                seen.add(pid)
                changed = True
    for pid in seen:
        total += rss.get(pid, 0)
    return total


def summarize(procs):
    """The largest rustc and link by ru_maxrss, how many ran, and those that started and never ended."""
    ended, started, best = set(), {}, {"rustc": (0, "-"), "link": (0, "-")}
    counts = {"rustc": 0, "link": 0}
    for r in procs:
        key = (r["role"], r["pid"])
        if r["event"] == "start":
            started[key] = r["crate"] if r["role"] == "rustc" else f"link:{r['crate']}"
            continue
        ended.add(key)
        counts[r["role"]] += 1
        kib = int(r["maxrss_kib"])
        if kib > best[r["role"]][0]:
            best[r["role"]] = (kib, r["crate"])
    unfinished = sorted(v for k, v in started.items() if k not in ended)
    return best, counts, unfinished


def mib(kib):
    return round(kib / 1024)


def measure(backend, run, jobs, cgu, command):
    if backend not in ("llvm", "clif"):
        raise Fail(USAGE, f"the back end is llvm or clif, not {backend}")
    if not (jobs == "default" or jobs.isdigit()) or not cgu.isdigit():
        raise Fail(USAGE, f"jobs is a number or default, and codegen-units a number: {jobs} {cgu}")
    deps_opt = os.environ.get("MEASURE_DEPS_OPT", "")
    out = out_dir()
    os.makedirs(out, exist_ok=True)
    words = cargo_args(command, backend, jobs, cgu, deps_opt)
    cell = f"{backend}-j{jobs}-cgu{cgu}-o{deps_opt or 'profile'}-{run}"
    procs = os.path.join(out, f"{cell}.procs.tsv")
    with open(procs, "w") as f:
        f.write("\t".join(PROCS_HEADER) + "\n")
    target = tempfile.mkdtemp(prefix="measure-target.", dir=os.environ.get("MEASURE_TARGET_PARENT"))
    env = {k: v for k, v in os.environ.items() if k not in ("RUSTC_WRAPPER", "CARGO_BUILD_JOBS", "BRRRLIFT_INNER_WRAPPER")}
    env.update(CARGO_TARGET_DIR=target, CARGO_INCREMENTAL="0", RUSTC_WRAPPER=os.path.abspath(__file__),
               MEASURE_MEMORY_RECORDS=os.path.abspath(procs), MEASURE_MEMORY_LINKERS=os.path.join(target, "measure-linkers"))
    if jobs != "default":
        env["CARGO_BUILD_JOBS"] = jobs
    backend_build = "llvm"
    if backend == "clif":
        found = subprocess.run([words[0], "path"], capture_output=True, text=True)
        if found.returncode != 0:
            raise Fail(found.returncode, f"no backend: {found.stderr.strip()}")
        backend_build = os.path.basename(os.path.dirname(found.stdout.strip()))
    version = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout
    release = re.search(r"^release: (.+)$", version, re.M)
    commit = re.search(r"^commit-hash: (.{9})", version, re.M)
    rustc_id = f"{release.group(1) if release else '?'}-{commit.group(1) if commit else '?'}"
    load1 = os.getloadavg()[0]
    cg = Cgroup.make(f"measure-memory-{os.getpid()}-{cell}")

    def enter():
        if cg:
            with open(os.path.join(cg.path, "cgroup.procs"), "w") as f:
                f.write(str(os.getpid()))

    log = open(os.path.join(out, f"{cell}.log"), "w")
    start = time.time()
    child = subprocess.Popen(words, env=env, stdout=log, stderr=subprocess.STDOUT, preexec_fn=enter)
    peak, stop = [0], threading.Event()

    def sample():
        while not stop.is_set():
            try:
                now = cg.stat("anon") if cg else tree_rss(child.pid)
            except OSError:
                now = 0
            peak[0] = max(peak[0], now)
            stop.wait(0.1)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    code = child.wait()
    wall = time.time() - start
    stop.set()
    sampler.join()
    log.close()
    cgroup_peak, oom_kills = "", ""
    if cg:
        cgroup_peak = str(round(int(cg.read("memory.peak")) / 2**20))
        oom_kills = str(cg.events("oom_kill"))
        cg.remove()
    shutil.rmtree(target, ignore_errors=True)
    best, counts, unfinished = summarize(read_tsv(procs, empty_ok=True))
    row = [backend, run, jobs, cgu, deps_opt or "profile", f"{wall:.1f}", code, oom_kills or "-", cgroup_peak or "-",
           round(peak[0] / 2**20), "cgroup anon" if cg else "RSS sum", mib(best["rustc"][0]), best["rustc"][1],
           mib(best["link"][0]), best["link"][1], counts["rustc"], counts["link"], ",".join(unfinished) or "-",
           f"{load1:.2f}", rustc_id, backend_build, time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
           os.path.basename(procs), command]
    new = not os.path.exists(runs_path())
    with open(runs_path(), "a") as f:
        if new:
            f.write("\t".join(RUNS_HEADER) + "\n")
        f.write("\t".join(str(v) for v in row) + "\n")
    print("\t".join(str(v) for v in row[:21]), flush=True)
    return dict(zip(RUNS_HEADER, row))


def machine():
    lines = [f"date: {time.strftime('%Y-%m-%d')}", f"host: {' '.join(os.uname()[i] for i in (0, 2, 4))}",
             f"cpus: {os.cpu_count()}"]
    try:
        with open("/proc/meminfo") as f:
            lines.append(next(l.strip() for l in f if l.startswith("MemTotal")))
        with open("/proc/cpuinfo") as f:
            lines.append(next((l.split(":", 1)[1].strip() for l in f if l.startswith("model name")), "?"))
    except OSError:
        pass
    lines.append(subprocess.run(["rustc", "-V"], capture_output=True, text=True).stdout.strip())
    return "\n".join(lines)


def matrix(command):
    runs = int(os.environ.get("MEASURE_RUNS", "3"))
    deps_opt = os.environ.get("MEASURE_DEPS_OPT", "") or "profile"
    done = set()
    if os.path.exists(runs_path()):
        done = {(r["backend"], r["run"], r["jobs"], r["cgu"], r["deps_opt"]) for r in read_tsv(runs_path())}
    print(machine(), flush=True)
    for jobs in os.environ.get("MEASURE_JOBS", "1 default").split():
        for cgu in os.environ.get("MEASURE_CGUS", "256 16 1").split():
            for run in range(1, runs + 1):
                order = ("llvm", "clif") if run % 2 else ("clif", "llvm")
                for backend in order:
                    if (backend, str(run), jobs, cgu, deps_opt) not in done:
                        measure(backend, str(run), jobs, cgu, command)
    print(table(read_tsv(runs_path())))
    return 0


# The table.


def median(values):
    return statistics.median(values) if values else None


def spread(values, digits=0):
    """`median (min–max)`, or `-` for no values."""
    if not values:
        return "-"
    f = f"{{:.{digits}f}}"
    m = f.format(median(values))
    if len(values) == 1:
        return m
    return f"{m} ({f.format(min(values))}–{f.format(max(values))})"


def numbers(rows, key):
    out = []
    for r in rows:
        try:
            out.append(float(r[key]))
        except (KeyError, ValueError):
            pass
    return out


def ratio(a, b):
    return f"{a / b:.2f}" if a is not None and b else "-"


def table(rows):
    cells = []
    for r in rows:
        cell = (r["jobs"], r["cgu"], r["deps_opt"])
        if cell not in cells:
            cells.append(cell)
    out = [
        "| Jobs | codegen-units | Deps opt-level | Back end | Runs: passed, failed | Wall s | Build peak, sampled MiB | "
        "Build peak, cgroup memory.peak MiB | Largest rustc, ru_maxrss MiB | Largest link, ru_maxrss MiB |",
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ]
    ratios = [
        "| Jobs | codegen-units | Deps opt-level | Wall | Build peak, sampled | Build peak, memory.peak | Largest rustc | Largest link |",
        "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ]
    for cell in cells:
        med = {}
        for backend in ("llvm", "clif"):
            rs = [r for r in rows if (r["jobs"], r["cgu"], r["deps_opt"]) == cell and r["backend"] == backend]
            if not rs:
                continue
            passed = sum(1 for r in rs if r["exit"] == "0")
            failed = [r for r in rs if r["exit"] != "0"]
            how = f"{passed}, {len(failed)}"
            if failed:
                how += " (" + "; ".join(f"exit {r['exit']}, oom_kill {r['oom_kills']}, running {r['unfinished']}" for r in failed) + ")"
            crates = sorted({r["rustc_peak_crate"] for r in rs})
            links = sorted({r["link_peak_crate"] for r in rs})
            out.append(
                f"| {cell[0]} | {cell[1]} | {cell[2]} | {backend} | {how} | {spread(numbers(rs, 'wall_s'), 1)} | "
                f"{spread(numbers(rs, 'build_peak_mib'))} | {spread(numbers(rs, 'cgroup_peak_mib'))} | "
                f"{spread(numbers(rs, 'rustc_peak_mib'))} ({', '.join(crates)}) | "
                f"{spread(numbers(rs, 'link_peak_mib'))} ({', '.join(links)}) |"
            )
            med[backend] = {k: median(numbers(rs, k)) for k in ("wall_s", "build_peak_mib", "cgroup_peak_mib", "rustc_peak_mib", "link_peak_mib")}
        if len(med) == 2:
            c, l = med["clif"], med["llvm"]
            ratios.append(
                f"| {cell[0]} | {cell[1]} | {cell[2]} | "
                + " | ".join(ratio(c[k], l[k]) for k in ("wall_s", "build_peak_mib", "cgroup_peak_mib", "rustc_peak_mib", "link_peak_mib"))
                + " |"
            )
    return "\n".join(out) + "\n\nCranelift's median over LLVM's:\n\n" + "\n".join(ratios)


def top(rows, jobs, cgu, out, n=10):
    """The `n` largest rustcs and links of a cell by their median ru_maxrss over its runs, for each back end."""
    rs = [r for r in rows if r["jobs"] == jobs and r["cgu"] == cgu]
    if not rs:
        raise Fail(NO_INPUT, f"no runs with jobs {jobs} and codegen-units {cgu}")
    lines = []
    for backend in ("llvm", "clif"):
        peaks = {}
        for r in (r for r in rs if r["backend"] == backend):
            for p in read_tsv(os.path.join(out, r["procs"])):
                if p["event"] == "end":
                    key = (p["role"], p["crate"], p["kind"] if p["role"] == "rustc" else "link")
                    peaks.setdefault(key, []).append(int(p["maxrss_kib"]))
        if not peaks:
            continue
        lines += [f"{backend}, jobs {jobs}, codegen-units {cgu}:", "",
                  "| Process | Crate | Kind | Peak MiB, median | Runs |", "| --- | --- | --- | --- | --- |"]
        ranked = sorted(peaks.items(), key=lambda kv: (-median(kv[1]), kv[0]))
        for (role, crate, kind_), kib in ranked[:n]:
            lines.append(f"| {role} | {crate} | {kind_} | {mib(median(kib))} | {len(kib)} |")
        lines.append("")
    return "\n".join(lines).rstrip()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
