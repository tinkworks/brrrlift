#!/usr/bin/env python3
"""Checks brrrlift's memory waits and its retry in a real cgroup limit, with real cargo, rustc and out-of-memory kills.

    python3 scripts/check-memory-limit.py target/ci/brrrlift

Linux with systemd 253 or later, cgroup v2 and sudo without a password, as on GitHub's hosted runners; CI's `rust` job
runs it. It starts itself again as the same user in a scope with 800 MiB and no swap, and there:

1. `brrrlift limits` says the limit.
2. Three crates whose rustcs take 500 MiB each (a proc macro does): with the waits off the kernel kills one and the build
   fails; with them on the build passes, says that it waited, and nothing is killed.
3. A library's rustc that the kernel kills after cargo read that its metadata is written: with brrrlift's memory
   handling off the build fails; with it on that rustc runs again and the build passes. No luck in it: the library
   bundles a static library that is a FIFO, so its rustc stops at opening that, after the notice and before its end.
   Then a process takes memory until the kernel kills something, and that is the rustc, whose oom_score_adj is the
   highest.

rustc builds with LLVM: this is about memory, so no backend is needed. A CARGO that brrrlift runs puts `llvm` in the
place of a pretend backend.
"""

import hashlib
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

LIMIT_MIB = 800
EACH_MIB = 500
# The whole check, and one wait in it. The first is the scope's: systemd then ends everything in it.
ALL_SECS = 180
ONE_SECS = 60

EAT = """use proc_macro::TokenStream;

/// Takes this many MiB in the rustc that expands it, for two seconds.
#[proc_macro]
pub fn eat(mib: TokenStream) -> TokenStream {
    let memory = vec![1u8; mib.to_string().parse::<usize>().unwrap() << 20];
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(std::hint::black_box(&memory)[0], 1);
    TokenStream::new()
}
"""


class Failed(Exception):
    pass


def check(ok, what):
    if not ok:
        raise Failed(what)


def wait_until(ready, what, secs=ONE_SECS):
    """What `ready` returns, once that is true."""
    end = time.monotonic() + secs
    while not (value := ready()):
        check(time.monotonic() < end, f"not within {secs} s: {what}")
        time.sleep(0.02)
    return value


# The kernel's side.


def cgroup():
    """This process's cgroup v2 directory."""
    lines = Path("/proc/self/cgroup").read_text().splitlines()
    own = [line[3:] for line in lines if line.startswith("0::")]
    check(own, f"no cgroup v2 here: {lines}")
    return Path("/sys/fs/cgroup") / own[0].lstrip("/")


def oom_kills():
    events = dict(line.split() for line in (cgroup() / "memory.events").read_text().splitlines())
    return int(events["oom_kill"])


def fill(before):
    """Takes memory, 8 MiB at a time, until the kernel has killed something in this cgroup."""
    taken = []
    while oom_kills() <= before:
        check(len(taken) * 8 < 2 * LIMIT_MIB, f"took {len(taken) * 8} MiB in a limit of {LIMIT_MIB} and nothing was killed")
        taken.append(b"\1" * (8 << 20))


def kernel_kills(pid):
    """Has the kernel kill `pid`, which is held and can't end by itself, for lack of memory."""
    # Counts as if it took the whole limit on top of what it has: more than any other process here can.
    Path(f"/proc/{pid}/oom_score_adj").write_text("1000")
    before = oom_kills()
    subprocess.run([sys.executable, __file__, "--fill", str(before)], timeout=ONE_SECS, check=False)
    check(oom_kills() > before, "the kernel killed nothing")
    wait_until(lambda: ended(pid), f"process {pid} is the one the kernel killed", 10)


def ended(pid):
    """Gone, or a zombie: its parent is stopped and can't ask for its status yet."""
    out = subprocess.run(["ps", "-o", "state=", "-p", str(pid)], capture_output=True, text=True, timeout=ONE_SECS, check=False)
    return out.stdout.strip()[:1] in ("", "Z")


def processes():
    """(PID, parent's PID, command line) of each process."""
    out = subprocess.run(["ps", "-axww", "-o", "pid=,ppid=,args="], capture_output=True, text=True, timeout=ONE_SECS, check=True)
    rows = (line.split(None, 2) for line in out.stdout.splitlines())
    return [(int(row[0]), int(row[1]), row[2]) for row in rows if len(row) == 3]


# The builds.


class World:
    """A folder with the generated workspaces, and what runs brrrlift's cargo in them."""

    def __init__(self, folder, brrrlift, sysroot):
        self.dir, self.brrrlift = folder, brrrlift
        self.rustc = f"{sysroot}/bin/rustc"
        clean = {k: v for k, v in os.environ.items() if not k.startswith(("CARGO", "RUST", "BRRRLIFT"))}
        shim = folder / "cargo"
        shim.write_text(f'#!/bin/sh\nBRRRLIFT_BACKEND=llvm exec "{sysroot}/bin/cargo" "$@"\n')
        shim.chmod(0o755)
        self.env = clean | {
            "BRRRLIFT_HOME": str(folder / "home"),
            "CARGO": str(shim),
            "CARGO_BUILD_JOBS": "4",
            "CARGO_INCREMENTAL": "0",
            "RUSTC": self.rustc,
        }

    def write(self, files):
        for name, text in files.items():
            path = self.dir / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)

    def install(self):
        """A backend that is only a name, through `brrrlift install`: `brrrlift cargo` wants one."""
        about = subprocess.run([self.rustc, "-vV"], capture_output=True, text=True, timeout=ONE_SECS, check=True).stdout
        about = dict(line.split(": ", 1) for line in about.splitlines() if ": " in line)
        asset = f"librustc_codegen_cranelift-{about['host']}.{'dylib' if 'apple' in about['host'] else 'so'}"
        text = "not a backend\n"
        release = f"releases/rustc-{about['release']}"
        self.write({f"{release}/{asset}": text, f"{release}/SHA256SUMS": f"{hashlib.sha256(text.encode()).hexdigest()}  {asset}\n"})
        env = self.env | {"BRRRLIFT_RELEASES": f"file://{self.dir}/releases"}
        subprocess.run([self.brrrlift, "install"], env=env, stdout=subprocess.DEVNULL, timeout=ONE_SECS, check=True)

    def build(self, workspace, waits, meanwhile=None):
        """`brrrlift cargo build`: its exit code, its output and how many processes the kernel killed."""
        print(f"\n--- {workspace}, memory handling {'on' if waits else 'off'}", flush=True)
        target = self.dir / f"target-{workspace}-{'on' if waits else 'off'}"
        env = self.env | {"CARGO_TARGET_DIR": str(target)} | ({} if waits else {"BRRRLIFT_MEMORY_BUDGET": "off"})
        before, start, lines = oom_kills(), time.monotonic(), []
        # A pipe, as in most CI: brrrlift writes its own lines straight to it.
        cargo = subprocess.Popen(
            [self.brrrlift, "cargo", "build", "--offline"],
            cwd=self.dir / workspace,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
            start_new_session=True,
        )

        def show():
            for line in cargo.stdout:
                lines.append(line)
                print(f"    {line}", end="", flush=True)

        reader = threading.Thread(target=show, daemon=True)
        reader.start()
        try:
            if meanwhile:
                meanwhile(cargo, target, lines)
            code = cargo.wait(timeout=ONE_SECS)
        except subprocess.TimeoutExpired:
            raise Failed(f"the build was not done within {ONE_SECS} s") from None
        finally:
            # What is left of it, if anything: its own process group.
            try:
                os.killpg(cargo.pid, signal.SIGKILL)
            except (ProcessLookupError, PermissionError):
                pass
            cargo.wait()
            reader.join(10)
        killed = oom_kills() - before
        print(f"exit {code} after {time.monotonic() - start:.1f} s, oom_kill count +{killed}", flush=True)
        return code, "".join(lines), killed


def check_limits(world):
    print("--- brrrlift limits", flush=True)
    out = subprocess.run([world.brrrlift, "limits"], env=world.env, capture_output=True, text=True, timeout=ONE_SECS, check=False)
    print(out.stdout + out.stderr, end="", flush=True)
    check(out.returncode == 0, f"brrrlift limits: exit {out.returncode}")
    want = f"memory.max: {LIMIT_MIB / 1024:.1f} GiB at {cgroup()}, "
    check(any(line.startswith(want) for line in out.stdout.splitlines()), f"brrrlift limits doesn't say {want!r}")


def check_waits(world):
    crates = ["one", "two", "three"]
    package = '[package]\nname = "{}"\nversion = "0.0.0"\nedition = "2024"\n'
    world.write(
        {
            "together/Cargo.toml": f'[workspace]\nresolver = "3"\nmembers = {["eat", *crates]}\n[profile.dev]\ndebug = false\n'.replace("'", '"'),
            "together/eat/Cargo.toml": package.format("eat") + "[lib]\nproc-macro = true\n",
            "together/eat/src/lib.rs": EAT,
        }
        | {f"together/{c}/Cargo.toml": package.format(c) + '[dependencies]\neat = { path = "../eat" }\n' for c in crates}
        | {f"together/{c}/src/lib.rs": f"eat::eat!({EACH_MIB});\n" for c in crates}
    )
    code, _, killed = world.build("together", waits=False)
    check(code != 0 and killed > 0, "without waits these rustcs were to go over the limit: this checks nothing")
    code, said, killed = world.build("together", waits=True)
    check(code == 0, "the build with waits failed")
    check("brrrlift: holding " in said, "no rustc waited")
    check(killed == 0, "the waits let the build go over the limit")


def check_retry(world):
    package = '[package]\nname = "{}"\nversion = "0.0.0"\nedition = "2024"\n'
    world.write(
        {
            "retried/Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["killed", "dependent", "program"]\n[profile.dev]\ndebug = false\n',
            "retried/.cargo/config.toml": f"[build]\nrustflags = ['-Lnative={world.dir}/native']\n",
            "retried/killed/Cargo.toml": package.format("killed"),
            "retried/killed/src/lib.rs": '#[link(name = "held", kind = "static")]\nunsafe extern "C" {}\npub fn answer() -> u32 { 42 }\n',
            "retried/dependent/Cargo.toml": package.format("dependent") + '[dependencies]\nkilled = { path = "../killed" }\n',
            "retried/dependent/src/lib.rs": "pub fn answer() -> u32 { killed::answer() }\n",
            "retried/program/Cargo.toml": package.format("program") + '[dependencies]\ndependent = { path = "../dependent" }\n',
            "retried/program/src/main.rs": 'fn main() { println!("{}", dependent::answer()); }\n',
        }
    )
    held = world.dir / "native/libheld.a"
    held.parent.mkdir()

    def kill_after_its_metadata(cargo, target, lines):
        def dependent_started():
            check(cargo.poll() is None, "the build ended before its rustc was killed")
            return any("Compiling dependent " in line for line in lines)

        # cargo starts the dependent when it reads the notice, and only then.
        wait_until(dependent_started, "cargo starts the crate that waits for the metadata")
        rustc_line = f"{world.rustc} --crate-name killed "
        all_now = [p for p in processes() if str(target) in p[2]]
        rustcs = [p for p in all_now if p[2].startswith(rustc_line)]
        check(len(rustcs) == 1, f"not one rustc that is held, but {rustcs}")
        rustc, wrapper, _ = rustcs[0]
        check(any(p[0] == wrapper and p[2].startswith(f"{world.brrrlift} {rustc_line}") for p in all_now), "its parent is not brrrlift")
        # Stopped, so that the second run can't start before there is a library to read.
        os.kill(wrapper, signal.SIGSTOP)
        kernel_kills(rustc)
        held.unlink()
        held.write_bytes(b"!<arch>\n")
        os.kill(wrapper, signal.SIGCONT)

    again = "brrrlift: killed was killed for lack of memory: running it again, alone"
    os.mkfifo(held)
    code, said, killed = world.build("retried", waits=False, meanwhile=kill_after_its_metadata)
    check(code != 0 and killed > 0 and again not in said, "without the retry this build was to fail: this checks nothing")
    held.unlink()
    os.mkfifo(held)
    code, said, killed = world.build("retried", waits=True, meanwhile=kill_after_its_metadata)
    check(killed > 0, "nothing was killed")
    check(again in said, "the killed rustc was not run again")
    check(code == 0, "the build with a rustc run again failed")
    program = world.dir / "target-retried-on/debug/program"
    out = subprocess.run([program], capture_output=True, text=True, timeout=ONE_SECS, check=True).stdout
    check(out == "42\n", f"the program that was built says {out!r}")


def inside(brrrlift, sysroot):
    # Beside the binary: on a disk, not in a /tmp that may be memory and count.
    folder = Path(tempfile.mkdtemp(prefix="memory-limit-", dir=Path(brrrlift).parent))
    try:
        world = World(folder, brrrlift, sysroot)
        world.install()
        check_limits(world)
        check_waits(world)
        check_retry(world)
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    print(f"\npassed; oom_kill count of {cgroup()}: {oom_kills()}")


def outside(brrrlift):
    """Runs `inside` in its own scope, as this user."""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, timeout=ONE_SECS, check=True).stdout.strip()
    # A runner's processes have an oom_score_adj of their own, which only root may lower: at 0 the one that is to be
    # killed stands out. OOMPolicy: else systemd stops the whole scope at the first kill.
    adjust = 'echo 0 >/proc/self/oom_score_adj && exec "$@"'
    properties = [f"MemoryMax={LIMIT_MIB}M", "MemorySwapMax=0", "OOMPolicy=continue", f"RuntimeMaxSec={ALL_SECS}"]
    scope = ["systemd-run", "--scope", "--quiet", "--collect", f"--uid={os.getuid()}", f"--gid={os.getgid()}"]
    scope += [f"--property={p}" for p in properties]
    # sudo drops the environment.
    env = ["env", f"PATH={os.environ['PATH']}", f"HOME={os.environ['HOME']}"]
    again = [sys.executable, str(Path(__file__).resolve()), "--inside", str(Path(brrrlift).resolve(strict=True)), sysroot]
    return subprocess.run(["sudo", "--non-interactive", "sh", "-c", adjust, "sh", *scope, *env, *again], check=False).returncode


def main(args):
    match args:
        case ["--fill", before]:
            fill(int(before))
        case ["--inside", brrrlift, sysroot]:
            inside(brrrlift, sysroot)
        case [brrrlift] if not brrrlift.startswith("-"):
            return outside(brrrlift)
        case _:
            print(__doc__, file=sys.stderr)
            return 2
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Failed as why:
        sys.exit(f"check-memory-limit: {why}")
