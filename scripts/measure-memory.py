#!/usr/bin/env python3
"""Peak memory and wall time of cold cargo builds, on LLVM or on Cranelift (brrrlift), and the table that compares them.

  measure-memory.py matrix '<cargo command>'
  measure-memory.py run <llvm|clif> <run> <jobs|default> <codegen-units> '<cargo command>'
  measure-memory.py table
  measure-memory.py top <jobs|default> <codegen-units>

Run it in the checkout, with the compiler its rust-toolchain.toml picks and that compiler's backend installed
(`brrrlift install`). The command starts with `cargo`, without --release or --profile: the profile is dev, set
here. Under `clif` it runs as `brrrlift cargo --all-cranelift` (BRRRLIFT, default `brrrlift`). `matrix` runs `cargo fetch`, then
measures every cell, MEASURE_RUNS times each (default 3), LLVM and Cranelift in turn, skips the builds runs.tsv already
has for the same command, memory.max, rustc and backend build, prints the table, and exits 1 if a run in it failed.
`run` measures one build. `table` prints, for each command, memory.max and rustc, the median and range of each cell
over the runs that passed, and Cranelift's medians over LLVM's; failed runs are listed apart, their peaks a lower
bound. `top` prints the 10 largest rustcs and links of a cell: each run's largest of a name, then the median over runs.

Every build: a fresh target directory, removed after it; no RUSTC_WRAPPER of yours; CARGO_INCREMENTAL=0; the
workspace's own crates at opt-level 0, line-tables-only debuginfo and the cell's codegen-units; the dependencies at
codegen-units 256 and opt-level MEASURE_DEPS_OPT (default: the profile's own).
  - The build's peak: memory.peak of a new cgroup v2 the build runs in (it counts page cache), and the largest anon
    memory sampled every 0.1 s ("cgroup anon"). Without a cgroup, the largest sum of RSS sampled from /proc over
    cargo's processes and the links still running ("RSS sum"; none on macOS). `-` where nothing was measured.
  - Each rustc's peak and each link's: wait4's ru_maxrss. A link is run apart from rustc, or rustc's would be the
    linker's: Linux counts a reaped child in its parent's ru_maxrss.

Environment:
  MEASURE_OUT            (default ./measure-out) holds runs.tsv, one line per build, a .procs.tsv per build, one line
                         per rustc and link start and end, and machine.txt: CPUs, model and memory.
  MEASURE_TARGET_PARENT  where each build's target directory is made (default MEASURE_OUT/targets). Not tmpfs: its
                         files would be memory, and counted in the cgroup's memory.peak.
  MEASURE_CGROUP_PARENT  the cgroup v2 directory the build's cgroup is made in (default: the parent of this process's
                         own), which must delegate the memory controller; `none` samples RSS instead.
  MEASURE_MEMORY_MAX     the cgroup's memory.max, such as 3500M: a container's limit. Needs the cgroup: without one,
                         the run fails before the build.
  MEASURE_JOBS (default "1 default"), MEASURE_CGUS ("256 16 1"), MEASURE_RUNS (3), MEASURE_DEPS_OPT.
Needs python3 3.8 or later, on Linux or macOS.

On a larger machine, in the checkout:

  brrrlift install && MEASURE_DEPS_OPT=2 python3 measure-memory.py matrix 'cargo test --workspace --no-run --locked'
"""

import errno
import hashlib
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
UNAVAILABLE = 69  # EX_UNAVAILABLE: no cgroup for a memory limit
CONFIG = 78  # EX_CONFIG: a target directory in memory, a runs.tsv of other columns
RUNS_HEADER = [
    "backend", "run", "jobs", "cgu", "deps_opt", "memory_max", "wall_s", "exit", "oom_kills", "cgroup_peak_mib",
    "build_peak_mib", "build_peak_from", "rustc_peak_mib", "rustc_peak_crate", "link_peak_mib", "link_peak_crate",
    "rustcs", "links", "rustc_signaled", "unfinished", "load1", "rustc", "backend_build", "finished_utc", "procs",
    "command",
]
PROCS_HEADER = ["event", "pid", "role", "crate", "kind", "dep", "opt", "cgu", "debug", "start", "wall_s", "maxrss_kib", "status"]
SETUP = ("command", "memory_max", "rustc")  # one question: never in one median with another
CELL = ("jobs", "cgu", "deps_opt")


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
            return 0 if measure(*argv[2:])["exit"] == "0" else 1
        if len(argv) == 2 and argv[1] == "table":
            text, failed = table(read_runs())
            print(text)
            return 1 if failed else 0
        if len(argv) == 4 and argv[1] == "top":
            print(top(read_runs(), argv[2], argv[3], out_dir()))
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
        if sig not in (signal.SIGKILL, signal.SIGSTOP):  # can't be caught, so their handler can't be set either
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
    if not lines:
        return []
    head = lines[0]
    return [dict(zip(head, l)) for l in lines[1:]]


def check_runs_file():
    """A runs.tsv written with other columns is refused, not mixed with these."""
    try:
        with open(runs_path()) as f:
            head = f.readline().rstrip("\n").split("\t")
    except FileNotFoundError:
        return
    except OSError as e:
        raise Fail(NO_INPUT, f"can't read {runs_path()}: {e.strerror}")
    if head != RUNS_HEADER:
        raise Fail(CONFIG, f"{runs_path()} has other columns, from another version of this script: move it, or set MEASURE_OUT")


def read_runs():
    check_runs_file()
    return read_tsv(runs_path())


def cargo_args(command, backend, jobs, cgu, deps_opt):
    words = shlex.split(command)
    if not words or words[0] != "cargo":
        raise Fail(USAGE, f"the command starts with cargo: {command}")
    at = 2 if len(words) > 1 and words[1].startswith("+") else 1
    for w in words[at:]:
        if w == "--":
            break
        if w in ("--release", "-r", "--profile") or w.startswith("--profile="):
            raise Fail(USAGE, f"the profile is dev, set here: drop {w} from {command}")
    config = ["profile.dev.opt-level=0", 'profile.dev.debug="line-tables-only"', f"profile.dev.codegen-units={cgu}",
              'profile.dev.package."*".codegen-units=256']
    if deps_opt:
        config.append(f'profile.dev.package."*".opt-level={deps_opt}')
    words[at:at] = [w for c in config for w in ("--config", c)]
    if backend == "clif":
        words[0:1] = [os.environ.get("BRRRLIFT", "brrrlift"), "cargo", "--all-cranelift"]
    return words


def identity(backend):
    """The compiler, `<release>-<commit>`, and the backend build: `llvm`, or the release brrrlift installed."""
    backend_build = "llvm"
    if backend == "clif":
        found = subprocess.run([os.environ.get("BRRRLIFT", "brrrlift"), "path"], capture_output=True, text=True)
        if found.returncode != 0:
            raise Fail(found.returncode, f"no backend: {found.stderr.strip()}")
        backend_build = os.path.basename(os.path.dirname(found.stdout.strip()))
    version = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout
    release = re.search(r"^release: (.+)$", version, re.M)
    commit = re.search(r"^commit-hash: (.{9})", version, re.M)
    return f"{release.group(1) if release else '?'}-{commit.group(1) if commit else '?'}", backend_build


def fs_type(path):
    """The type of the filesystem `path` is on, from /proc/self/mountinfo; None where there's none (macOS)."""
    path = os.path.realpath(path)
    best, found = "", None
    try:
        with open("/proc/self/mountinfo") as f:
            for line in f:
                left, _, right = line.partition(" - ")
                point = left.split()[4].replace("\\040", " ")
                if (path == point or path.startswith(point.rstrip("/") + "/")) and len(point) >= len(best):
                    best, found = point, right.split()[0]
    except (OSError, IndexError):
        return None
    return found


def cgroup_parent(own):
    """The cgroup a new sibling of `own` (a path from /proc/self/cgroup) is made in. A cgroup namespace's root is `/`,
    its own parent: the new cgroup goes under it."""
    return os.path.normpath("/sys/fs/cgroup/" + os.path.dirname(own.rstrip("/") or "/"))


class Cgroup:
    """A new cgroup v2 for one build."""

    @staticmethod
    def make(parent, name, limit):
        """(the cgroup, "") or (None, why there's none)."""
        if not parent:
            try:
                with open("/proc/self/cgroup") as f:
                    own = next((l.split(":", 2)[2].strip() for l in f if l.startswith("0::")), None)
            except OSError as e:
                return None, f"can't read /proc/self/cgroup: {e.strerror}"
            if own is None:
                return None, "this process is in no cgroup v2"
            parent = cgroup_parent(own)
        try:
            with open(os.path.join(parent, "cgroup.subtree_control")) as f:
                controllers = f.read().split()
        except OSError as e:
            return None, f"can't read {parent}/cgroup.subtree_control: {e.strerror}"
        if "memory" not in controllers:
            return None, f"{parent} gives its children no memory controller (cgroup.subtree_control: {' '.join(controllers) or 'empty'})"
        path = os.path.join(parent, name)
        try:
            os.mkdir(path)
        except OSError as e:
            return None, f"can't make {path}: {e.strerror}"
        cg = Cgroup()
        cg.path = path
        if limit:
            try:
                cg.write("memory.max", limit)
            except OSError as e:
                cg.remove()
                return None, f"can't set {path}/memory.max to {limit}: {e.strerror}"
            try:
                cg.write("memory.swap.max", "0")
            except FileNotFoundError:
                pass  # no swap accounting: nothing to keep the build from
        return cg, ""

    def read(self, name):
        with open(os.path.join(self.path, name)) as f:
            return f.read()

    def write(self, name, value):
        with open(os.path.join(self.path, name), "w") as f:
            f.write(value)

    def stat(self, file, key):
        for line in self.read(file).splitlines():
            k, v = line.split()
            if k == key:
                return int(v)
        raise OSError(f"no {key} in {file}")

    def remove(self):
        for _ in range(50):
            try:
                os.rmdir(self.path)
                return
            except OSError as e:
                if e.errno != errno.EBUSY:
                    break
                time.sleep(0.1)
        print(f"measure-memory: can't remove {self.path}", file=sys.stderr)


def build_cgroup(name):
    """The build's cgroup, or None to sample RSS; fails where a cgroup is asked for and can't be made."""
    parent, limit = os.environ.get("MEASURE_CGROUP_PARENT", ""), os.environ.get("MEASURE_MEMORY_MAX", "")
    if parent == "none":
        cg, why = None, "MEASURE_CGROUP_PARENT is none"
    else:
        cg, why = Cgroup.make(parent, name, limit)
    if cg is None and limit:
        raise Fail(UNAVAILABLE, f"MEASURE_MEMORY_MAX={limit} needs a cgroup v2 to hold the build, and there is none: {why}")
    if cg is None and parent not in ("", "none"):
        raise Fail(UNAVAILABLE, f"MEASURE_CGROUP_PARENT={parent}: {why}")
    return cg


def open_links(procs):
    """The pids of the links the records file has a start for and no end."""
    started, ended = set(), set()
    try:
        with open(procs) as f:
            for line in f:
                p = line.rstrip("\n").split("\t")
                if len(p) > 2 and p[2] == "link" and p[1].isdigit():
                    if p[0] == "start":
                        started.add(int(p[1]))
                    elif p[0] == "end":
                        ended.add(int(p[1]))
    except OSError:
        pass
    return started - ended


def tree_rss(roots):
    """The sum of RSS, in bytes, over `roots` and their descendants; None when none of them is running."""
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
    seen = {r for r in roots if r in parents}
    if not seen:
        return None
    changed = True
    while changed:
        changed = False
        for pid, ppid in parents.items():
            if ppid in seen and pid not in seen:
                seen.add(pid)
                changed = True
    return sum(rss.get(pid, 0) for pid in seen)


def summarize(procs):
    """The largest rustc and link by ru_maxrss, how many ran, the crates whose rustc a signal ended, and the processes
    that started and never ended."""
    ended, started, best = set(), {}, {"rustc": (None, "-"), "link": (None, "-")}
    counts, signaled = {"rustc": 0, "link": 0}, []
    for r in procs:
        key = (r["role"], r["pid"])
        if r["event"] == "start":
            started[key] = r["crate"] if r["role"] == "rustc" else f"link:{r['crate']}"
            continue
        ended.add(key)
        counts[r["role"]] += 1
        if r["role"] == "rustc" and r["status"].startswith("signal"):
            signaled.append(r["crate"])
        kib = int(r["maxrss_kib"])
        if best[r["role"]][0] is None or kib > best[r["role"]][0]:
            best[r["role"]] = (kib, r["crate"])
    unfinished = sorted(v for k, v in started.items() if k not in ended)
    return best, counts, sorted(set(signaled)), unfinished


def mib(kib):
    return "-" if kib is None else round(kib / 1024)


def measure(backend, run, jobs, cgu, command):
    if backend not in ("llvm", "clif"):
        raise Fail(USAGE, f"the back end is llvm or clif, not {backend}")
    if not (jobs == "default" or jobs.isdigit()) or not cgu.isdigit():
        raise Fail(USAGE, f"jobs is a number or default, and codegen-units a number: {jobs} {cgu}")
    deps_opt = os.environ.get("MEASURE_DEPS_OPT", "")
    memory_max = os.environ.get("MEASURE_MEMORY_MAX", "") or "-"
    words = cargo_args(command, backend, jobs, cgu, deps_opt)
    out = out_dir()
    os.makedirs(out, exist_ok=True)
    check_runs_file()
    target_parent = os.environ.get("MEASURE_TARGET_PARENT") or os.path.join(out, "targets")
    os.makedirs(target_parent, exist_ok=True)
    if fs_type(target_parent) in ("tmpfs", "ramfs"):
        raise Fail(CONFIG, f"{target_parent} is on {fs_type(target_parent)}: the build's files would be memory, counted in "
                           "its peak. Set MEASURE_TARGET_PARENT to a directory on disk")
    rustc_id, backend_build = identity(backend)
    note_machine()
    tag = hashlib.sha256("\0".join([command, memory_max, rustc_id, backend_build]).encode()).hexdigest()[:8]
    cell = f"{backend}-j{jobs}-cgu{cgu}-o{deps_opt or 'profile'}-{run}-{tag}"
    cg = build_cgroup(f"measure-memory-{os.getpid()}-{cell}")
    procs = os.path.join(out, f"{cell}.procs.tsv")
    with open(procs, "w") as f:
        f.write("\t".join(PROCS_HEADER) + "\n")
    target = tempfile.mkdtemp(prefix="measure-target.", dir=target_parent)
    env = {k: v for k, v in os.environ.items() if k not in ("RUSTC_WRAPPER", "CARGO_BUILD_JOBS", "BRRRLIFT_INNER_WRAPPER")}
    env.update(CARGO_TARGET_DIR=target, CARGO_INCREMENTAL="0", RUSTC_WRAPPER=os.path.abspath(__file__),
               MEASURE_MEMORY_RECORDS=os.path.abspath(procs), MEASURE_MEMORY_LINKERS=os.path.join(target, "measure-linkers"))
    if jobs != "default":
        env["CARGO_BUILD_JOBS"] = jobs
    load1 = os.getloadavg()[0]

    def enter():
        if cg:
            with open(os.path.join(cg.path, "cgroup.procs"), "w") as f:
                f.write(str(os.getpid()))

    log = open(os.path.join(out, f"{cell}.log"), "w")
    start = time.time()
    child = subprocess.Popen(words, env=env, stdout=log, stderr=subprocess.STDOUT, preexec_fn=enter)
    peak, stop = [None], threading.Event()

    def sample():
        while not stop.is_set():
            try:
                now = cg.stat("memory.stat", "anon") if cg else tree_rss({child.pid} | open_links(procs))
            except (OSError, ValueError):
                now = None
            if now is not None:
                peak[0] = now if peak[0] is None else max(peak[0], now)
            stop.wait(0.1)

    sampler = threading.Thread(target=sample, daemon=True)
    sampler.start()
    code = child.wait()
    wall = time.time() - start
    stop.set()
    sampler.join()
    log.close()
    cgroup_peak, oom_kills = "-", "-"
    if cg:
        try:
            cgroup_peak = str(round(int(cg.read("memory.peak")) / 2**20))
        except (OSError, ValueError):
            pass
        try:
            oom_kills = str(cg.stat("memory.events", "oom_kill"))
        except (OSError, ValueError):
            pass
        cg.remove()
    shutil.rmtree(target, ignore_errors=True)
    best, counts, signaled, unfinished = summarize(read_tsv(procs, empty_ok=True))
    row = [backend, run, jobs, cgu, deps_opt or "profile", memory_max, f"{wall:.1f}", code, oom_kills, cgroup_peak,
           "-" if peak[0] is None else round(peak[0] / 2**20), "cgroup anon" if cg else "RSS sum",
           mib(best["rustc"][0]), best["rustc"][1], mib(best["link"][0]), best["link"][1], counts["rustc"], counts["link"],
           ",".join(signaled) or "-", ",".join(unfinished) or "-", f"{load1:.2f}", rustc_id, backend_build,
           time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), os.path.basename(procs), command]
    new = not os.path.exists(runs_path())
    with open(runs_path(), "a") as f:
        if new:
            f.write("\t".join(RUNS_HEADER) + "\n")
        f.write("\t".join(str(v) for v in row) + "\n")
    print("\t".join(str(v) for v in row[:-2]), flush=True)
    return dict(zip(RUNS_HEADER, (str(v) for v in row)))


def machine():
    lines = [f"host: {' '.join(os.uname()[i] for i in (0, 2, 4))}", f"cpus: {os.cpu_count()}"]
    try:
        with open("/proc/cpuinfo") as f:
            lines.append("model: " + next((l.split(":", 1)[1].strip() for l in f if l.startswith("model name")), "?"))
        with open("/proc/meminfo") as f:
            lines += [" ".join(l.split()) for l in f if l.startswith(("MemTotal", "SwapTotal"))]
    except OSError:
        found = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string", "hw.memsize"], capture_output=True, text=True)
        lines += [f"model, memory bytes: {' '.join(found.stdout.split())}"]
    lines.append(subprocess.run(["rustc", "-V"], capture_output=True, text=True).stdout.strip())
    return "\n".join(lines)


def note_machine():
    """machine.txt, beside runs.tsv: what the builds ran on, a new block when it changes."""
    path, now = os.path.join(out_dir(), "machine.txt"), machine()
    try:
        with open(path) as f:
            last = f.read().strip().split("\n\n")[-1]
    except FileNotFoundError:
        last = ""
    if last.split("\n", 1)[-1] != now:
        with open(path, "a") as f:
            f.write(f"{'' if not last else chr(10)}since: {time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())}\n{now}\n")


def fetch(command):
    """`cargo fetch` before the first build, so no build's time or memory includes a download."""
    words = shlex.split(command)
    at = 2 if len(words) > 1 and words[1].startswith("+") else 1
    args = words[:at] + ["fetch"] + [w for w in words[at:] if w in ("--locked", "--frozen", "--offline")]
    env = {k: v for k, v in os.environ.items() if k != "RUSTC_WRAPPER"}
    done = subprocess.run(args, env=env, stdout=sys.stderr)
    if done.returncode != 0:
        raise Fail(done.returncode, f"{' '.join(args)} failed")


def matrix(command):
    runs = int(os.environ.get("MEASURE_RUNS", "3"))
    deps_opt = os.environ.get("MEASURE_DEPS_OPT", "") or "profile"
    memory_max = os.environ.get("MEASURE_MEMORY_MAX", "") or "-"
    cargo_args(command, "llvm", "1", "1", "")
    os.makedirs(out_dir(), exist_ok=True)
    check_runs_file()
    ids = {b: identity(b) for b in ("llvm", "clif")}
    done = set()
    if os.path.exists(runs_path()):
        done = {tuple(r[k] for k in ("backend", "run", "jobs", "cgu", "deps_opt", "command", "memory_max", "rustc", "backend_build"))
                for r in read_tsv(runs_path(), empty_ok=True)}
    note_machine()
    with open(os.path.join(out_dir(), "machine.txt")) as f:
        print(f.read().strip().split("\n\n")[-1], flush=True)
    fetch(command)
    for jobs in os.environ.get("MEASURE_JOBS", "1 default").split():
        for cgu in os.environ.get("MEASURE_CGUS", "256 16 1").split():
            for run in range(1, runs + 1):
                order = ("llvm", "clif") if run % 2 else ("clif", "llvm")
                for backend in order:
                    if (backend, str(run), jobs, cgu, deps_opt, command, memory_max) + ids[backend] not in done:
                        measure(backend, str(run), jobs, cgu, command)
    text, failed = table(read_runs())
    print(text)
    return 1 if failed else 0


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


def number(r, key):
    try:
        return float(r[key])
    except (KeyError, ValueError):
        return None


def numbers(rows, key):
    return [v for v in (number(r, key) for r in rows) if v is not None]


def ratio(a, b):
    return f"{a / b:.2f}" if a is not None and b else "-"


def named(rows, role):
    """The spread of a role's peak, and the crates that had it."""
    measured = [r for r in rows if number(r, f"{role}_peak_mib") is not None]
    if not measured:
        return "-"
    crates = sorted({r[f"{role}_peak_crate"] for r in measured})
    return f"{spread(numbers(measured, f'{role}_peak_mib'))} ({', '.join(crates)})"


def first_seen(items):
    return list(dict.fromkeys(items))


def backend_name(r):
    return "llvm" if r["backend"] == "llvm" else f"clif {r['backend_build']}"


def setups(rows):
    """The rows of each command, memory.max and rustc, in the order they were first measured."""
    for setup in first_seen(tuple(r[k] for k in SETUP) for r in rows):
        yield setup, [r for r in rows if tuple(r[k] for k in SETUP) == setup]


def groups(rows):
    """The rows of each back end and kind of build peak, LLVM first: one median never takes two of either."""
    keys = sorted(first_seen((backend_name(r), r["build_peak_from"]) for r in rows), key=lambda k: k[0] != "llvm")
    return [(k, [r for r in rows if (backend_name(r), r["build_peak_from"]) == k]) for k in keys]


METRICS = ("wall_s", "build_peak_mib", "cgroup_peak_mib", "rustc_peak_mib", "link_peak_mib")


def table(rows):
    """The table, and whether a run in it failed."""
    out, failed = [], []
    for setup, srows in setups(rows):
        out += [f"`{setup[0]}`, memory.max {setup[1]}, rustc {setup[2]}:", "",
                "| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Runs: passed, failed | Wall s | "
                "Build peak MiB | Build peak, cgroup memory.peak MiB | Largest rustc, ru_maxrss MiB | Largest link, ru_maxrss MiB |",
                "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
        ratios = []
        for cell in first_seen(tuple(r[k] for k in CELL) for r in srows):
            med = {}
            head = f"| {cell[0]} | {cell[1]} | {cell[2]} |"
            for key, rs in groups([r for r in srows if tuple(r[k] for k in CELL) == cell]):
                ok = [r for r in rs if r["exit"] == "0"]
                bad = [r for r in rs if r["exit"] != "0"]
                out.append(f"{head} {key[0]} | {key[1]} | {len(ok)}, {len(bad)} | {spread(numbers(ok, 'wall_s'), 1)} | "
                           f"{spread(numbers(ok, 'build_peak_mib'))} | {spread(numbers(ok, 'cgroup_peak_mib'))} | "
                           f"{named(ok, 'rustc')} | {named(ok, 'link')} |")
                med[key] = {k: median(numbers(ok, k)) for k in METRICS}
                for r in bad:
                    failed.append(
                        f"- `{setup[0]}`, memory.max {setup[1]}, rustc {setup[2]}, jobs {cell[0]}, codegen-units {cell[1]}, "
                        f"deps {cell[2]}, {key[0]}, run {r['run']}: exit {r['exit']}, oom_kill {r['oom_kills']}, "
                        f"rustc killed by a signal: {r['rustc_signaled']}, still running: {r['unfinished']}; at least: "
                        f"wall {r['wall_s']} s, build {r['build_peak_mib']} ({r['build_peak_from']}), memory.peak "
                        f"{r['cgroup_peak_mib']}, rustc {r['rustc_peak_mib']} ({r['rustc_peak_crate']}), link "
                        f"{r['link_peak_mib']} ({r['link_peak_crate']})")
            for key in med:
                base = med.get(("llvm", key[1]))
                if key[0] != "llvm" and base:
                    ratios.append(f"{head} {key[0]} | {key[1]} | " + " | ".join(ratio(med[key][k], base[k]) for k in METRICS) + " |")
        if ratios:
            out += ["", "Cranelift's median over LLVM's, runs that passed:", "",
                    "| Jobs | codegen-units | Deps opt-level | Back end | Build peak from | Wall | Build peak | "
                    "Build peak, memory.peak | Largest rustc | Largest link |",
                    "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"] + ratios
        out.append("")
    if failed:
        out += ["Failed runs, in no median; their peaks are lower bounds:", ""] + failed
    return "\n".join(out).rstrip(), bool(failed)


def top(rows, jobs, cgu, out, n=10):
    """The `n` largest rustcs and links of a cell, for each setup and back end: each run's largest of a name, then the
    median over the runs that passed, so that two crates of one name don't hide the larger."""
    rs = [r for r in rows if r["jobs"] == jobs and r["cgu"] == cgu and r["exit"] == "0"]
    if not rs:
        raise Fail(NO_INPUT, f"no passed runs with jobs {jobs} and codegen-units {cgu}")
    lines = []
    for setup, srows in setups(rs):
        for name in sorted(first_seen(backend_name(r) for r in srows), key=lambda b: b != "llvm"):
            peaks = {}
            for r in (r for r in srows if backend_name(r) == name):
                run = {}
                for p in read_tsv(os.path.join(out, r["procs"]), empty_ok=True):
                    if p["event"] == "end":
                        key = (p["role"], p["crate"], p["kind"] if p["role"] == "rustc" else "link")
                        run[key] = max(run.get(key, 0), int(p["maxrss_kib"]))
                for key, kib in run.items():
                    peaks.setdefault(key, []).append(kib)
            if not peaks:
                continue
            lines += [f"`{setup[0]}`, memory.max {setup[1]}, rustc {setup[2]}, {name}, jobs {jobs}, codegen-units {cgu}:", "",
                      "| Process | Crate | Kind | Peak MiB, median over runs | Runs |", "| --- | --- | --- | --- | --- |"]
            ranked = sorted(peaks.items(), key=lambda kv: (-median(kv[1]), kv[0]))
            for (role, crate, kind_), kib in ranked[:n]:
                lines.append(f"| {role} | {crate} | {kind_} | {mib(median(kib))} | {len(kib)} |")
            lines.append("")
    return "\n".join(lines).rstrip()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
