#!/usr/bin/env python3
"""What a first build waits for, by the memory a crate without a record is taken to need (ledger.rs, FIRST_NEED).

Usage: simulate-waits.py [records]     (default: docs/memory-runs)

Replays every rustc of the recorded cold builds (*.procs.tsv, scripts/measure-memory.py) through the rule in
ledger.rs `decide`: a rustc starts when nothing runs, else when what it needs fits in what is available less a tenth,
beside what the running ones still grow to. No crate has a record at first; one that finished has, by name.

The model, where the records don't say:
- a rustc's memory grows evenly from BASE to its recorded peak over its recorded time (BASE is the compiler's own
  library pages, which every rustc shares, so they are in its resident memory and not in what the build uses up);
- "as recorded" keeps the recorded build's order: a rustc may start once everything that had ended before it started,
  in the record, has ended. "all at once" has no dependencies, so every CPU always has a rustc: more memory at once
  than a real build of that many CPUs takes;
- memory slows nothing down, and a build over the limit isn't killed: how far over it goes is printed.
"""

import glob
import os
import sys

MIB = 1024
BASE = 90  # MiB: with it the most memory in use comes to 1.00 to 1.09 times each recorded build's peak
NEEDS = [256, 384, 512, 640, 768, 1024, 2048]
TIGHT = [1600, 2048, 3072, 4096]


def load(path):
    """The rustcs of one build, in the order they started: (name, start, seconds, peak MiB, the link it ran included)."""
    rustcs, links = [], []
    with open(path, encoding="utf-8") as f:
        head = f.readline().rstrip("\n").split("\t")
        for line in f:
            r = dict(zip(head, line.rstrip("\n").split("\t")))
            if r["event"] == "end":
                row = (r["crate"], float(r["start"]), float(r["wall_s"]), int(r["maxrss_kib"]) / MIB)
                (rustcs if r["role"] == "rustc" else links).append(row)
    rustcs.sort(key=lambda r: r[1])
    out = []
    for name, start, wall, peak in rustcs:
        inside = [p for n, s, w, p in links if n == name and s >= start and s + w <= start + wall + 0.05]
        out.append((name, start, wall, max([peak, *inside])))
    return out


def run(units, need, available, cpus, recorded):
    """Seconds, the most memory in use at once, and the rustcs that waited for memory."""
    after = [0] * len(units)
    if recorded:
        for i, (_, start, _, _) in enumerate(units):
            after[i] = sum(1 for _, s, w, _ in units if s + w <= start)
        ends = sorted(range(len(units)), key=lambda i: units[i][1] + units[i][2])
        before = [set(ends[:n]) for n in after]
    else:
        before = [set() for _ in units]
    records, running, done = {}, {}, set()
    todo, waited = list(range(len(units))), set()
    now = most = 0.0
    held = {}  # a waiting wrapper keeps cargo's job, and what it needs was looked up when it came

    def rss(i):
        _, _, wall, peak = units[i]
        return min(BASE, peak) + max(0, peak - BASE) * min(1.0, (now - running[i][0]) / wall)

    while todo or held or running:
        for i in list(todo):
            if len(running) + len(held) >= cpus:
                break
            if before[i] <= done:
                todo.remove(i)
                held[i] = records.get(units[i][0], need)
        for i in list(held):
            growth = sum(max(0, n - rss(j)) for j, (_, n) in running.items())
            used = sum(rss(j) - BASE for j in running)
            if running and held[i] > available * 0.9 - used - growth:
                waited.add(i)
                break  # the ones behind it wait for it
            running[i] = (now, held.pop(i))
        most = max(most, sum(rss(j) - BASE for j in running))
        # The next moment anything can change: an end, or a waiting one's look 0.2 s from now.
        end = min(running[j][0] + units[j][2] for j in running)
        now = min(end, now + 0.2) if held else end
        most = max(most, sum(rss(j) - BASE for j in running))
        for j in [j for j in running if running[j][0] + units[j][2] <= now + 1e-9]:
            records[units[j][0]] = units[j][3]
            done.add(j)
            del running[j]
    return now, most, len(waited)


def fits(units, need, cpus, recorded):
    """The least available memory (MiB) at which nothing waits, to 64 MiB."""
    lo, hi = 0, 64 * 1024 // 64
    while lo < hi:
        mid = (lo + hi) // 2
        if run(units, need, mid * 64, cpus, recorded)[2]:
            lo = mid + 1
        else:
            hi = mid
    return lo * 64


def main():
    root = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "..", "docs", "memory-runs")
    cases = []
    for workspace in sorted(os.listdir(root)):
        for backend in ("llvm", "clif"):
            for path in sorted(glob.glob(os.path.join(root, workspace, f"{backend}-jdefault-cgu256-*-1-*.procs.tsv"))):
                cases.append((f"{workspace}, {backend}", load(path)))
    if not cases:
        sys.exit(f"no recorded builds in {root}")
    for cpus, recorded in ((4, True), (16, False)):
        how = "as recorded" if recorded else "all at once"
        print(f"\nThe least available memory, GiB, at which a first build never waits; {cpus} CPUs, {how}:\n")
        print("| Build | It uses at most | " + " | ".join(f"{n} MiB" for n in NEEDS) + " |")
        print("| --- |" + " --- |" * (len(NEEDS) + 1))
        for name, units in cases:
            most = run(units, 1, 1 << 30, cpus, recorded)[1]
            cells = [f"{fits(units, n, cpus, recorded) / 1024:.1f}" for n in NEEDS]
            print(f"| {name} | {most / 1024:.1f} | " + " | ".join(cells) + " |")
    print("\nA first build with less: seconds against no limit, and the most memory in use against what is available:\n")
    print("| Build, 4 CPUs as recorded | Available | " + " | ".join(f"{n} MiB" for n in NEEDS) + " |")
    print("| --- | --- |" + " --- |" * len(NEEDS))
    for name, units in cases:
        free = run(units, 1, 1 << 30, 4, True)[0]
        for available in TIGHT:
            cells = []
            for n in NEEDS:
                wall, most, _ = run(units, n, available, 4, True)
                cells.append(f"{wall / free:.2f}, {most / available:.0%}")
            print(f"| {name} | {available / 1024:.1f} GiB | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    main()
