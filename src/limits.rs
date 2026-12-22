//! What memory a build may use: the limits of this process's cgroup (v2 or v1, every parent included, since a parent's
//! limit counts too) and of the machine, from `/proc` and `/sys` on Linux. Elsewhere only `BRRRLIFT_MEMORY_BUDGET` says.
//!
//! How many CPUs is cargo's business: its default job count, `available_parallelism`, follows a cgroup's CPU quota.
//!
//! The parsing is pure and tested with pretend files; `read` does the I/O.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::{env, fs, io};

/// What a rustc is taken to need when there is no record of it. Too much holds back first builds that fit, too little
/// starts more than fits. `scripts/simulate-waits.py` replays the recorded cold builds for both: at this, none
/// of them waits with 0.8 GiB available a CPU (docs/memory.md, "What a crate without a record needs").
pub(crate) const FIRST_NEED: u64 = 512 << 20;

/// The share of the limit kept back for cargo, the linker's own spikes and the shell.
const KEEP_BACK_PERCENT: u64 = 10;

/// cgroup v1 writes "no limit" as a page-rounded `i64::MAX`; anything this large is no limit.
const V1_UNLIMITED: u64 = 1 << 62;

/// What `BRRRLIFT_MEMORY_BUDGET` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Setting {
    Unset,
    /// `off`: no waits, no retry, nothing recorded.
    Off,
    Budget(u64),
    /// Neither a size nor `off`, and why: said, and otherwise as if unset.
    Bad(String),
}

impl Setting {
    pub(crate) fn read() -> Self {
        match env::var("BRRRLIFT_MEMORY_BUDGET") {
            Ok(v) => Self::parse(&v),
            Err(env::VarError::NotPresent) => Self::Unset,
            Err(env::VarError::NotUnicode(_)) => Self::Bad("BRRRLIFT_MEMORY_BUDGET is not UTF-8: ignored".into()),
        }
    }

    fn parse(v: &str) -> Self {
        match v.trim() {
            "" => Self::Unset,
            t if t.eq_ignore_ascii_case("off") => Self::Off,
            t => parse_size(t).map_or_else(
                || Self::Bad(format!("BRRRLIFT_MEMORY_BUDGET={v} is not off or a size such as 6G, 6GiB or 6442450944: ignored")),
                Self::Budget,
            ),
        }
    }

    /// Whether rustcs wait for memory: on Linux unless off, elsewhere only with a budget, since no memory is read there.
    pub(crate) fn waits(&self, sys: &Sys) -> bool {
        match self {
            Self::Off => false,
            Self::Budget(_) => true,
            Self::Unset | Self::Bad(_) => sys.linux(),
        }
    }
}

/// Where `/proc` and `/sys` are read: `/`, or a directory of pretend files in tests (`BRRRLIFT_TEST_SYSROOT`), which
/// is then read the Linux way on every host.
#[derive(Clone)]
pub(crate) struct Sys {
    root: PathBuf,
    fake: bool,
}

impl Sys {
    pub(crate) fn new() -> Self {
        match env::var_os("BRRRLIFT_TEST_SYSROOT").filter(|r| !r.is_empty()) {
            Some(root) => Self { root: root.into(), fake: true },
            None => Self { root: "/".into(), fake: false },
        }
    }

    #[cfg(test)]
    pub(crate) fn fake(root: PathBuf) -> Self {
        Self { root, fake: true }
    }

    /// `abs` (such as `/proc/self/cgroup`) under the root.
    pub(crate) fn path(&self, abs: &Path) -> PathBuf {
        self.root.join(abs.strip_prefix("/").unwrap_or(abs))
    }

    fn read(&self, abs: &Path) -> io::Result<String> {
        fs::read_to_string(self.path(abs))
    }

    /// Whether this host reads `/proc`: Linux, or any host with pretend files.
    pub(crate) fn linux(&self) -> bool {
        self.fake || cfg!(target_os = "linux")
    }
}

/// A cgroup hierarchy this process is in: the directory of its own cgroup, and where the hierarchy is mounted (the
/// top a walk up the parents stops at).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hierarchy {
    pub(crate) v1: bool,
    pub(crate) mount: PathBuf,
    pub(crate) dir: PathBuf,
}

impl Hierarchy {
    /// Its own cgroup first, then each parent up to the mount.
    fn ancestors(&self) -> impl Iterator<Item = &Path> {
        self.dir.ancestors().take_while(|d| d.starts_with(&self.mount))
    }
}

/// A memory limit on a cgroup this process is in, and how much of it is in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MemLimit {
    pub(crate) dir: PathBuf,
    pub(crate) file: &'static str,
    pub(crate) limit: u64,
    /// In use and not reclaimable: usage less the file cache (`None` when it couldn't be read).
    pub(crate) used: Option<u64>,
}

/// The machine's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Machine {
    pub(crate) total: u64,
    pub(crate) available: u64,
}

/// Everything read, and every read that failed.
#[derive(Debug, Clone, Default)]
pub(crate) struct Limits {
    pub(crate) memory_cgroup: Option<Hierarchy>,
    pub(crate) memory: Vec<MemLimit>,
    /// The smallest `memory.swap.max` (cgroup v2), shown only: swap is not counted as room for the build.
    pub(crate) swap_max: Option<(u64, PathBuf)>,
    pub(crate) machine: Option<Machine>,
    /// `std::thread::available_parallelism`: cargo's default job count, a cgroup's CPU quota included.
    pub(crate) cpus: Option<usize>,
    /// The file whose `oom_kill` count goes up when the kernel kills a process here for lack of memory.
    pub(crate) oom_file: Option<PathBuf>,
    /// `BRRRLIFT_MEMORY_BUDGET`, when set.
    pub(crate) budget_override: Option<u64>,
    pub(crate) problems: Vec<String>,
}

impl Limits {
    /// Reads them all. A read that fails is in `problems`; a limit that can't be read itself is left out of `free`.
    pub(crate) fn read(sys: &Sys) -> Self {
        let mut l = Self { cpus: std::thread::available_parallelism().ok().map(std::num::NonZero::get), ..Self::default() };
        if l.cpus.is_none() {
            l.problems.push("can't tell how many CPUs cargo would use (available_parallelism failed)".into());
        }
        match Setting::read() {
            Setting::Budget(b) => l.budget_override = Some(b),
            Setting::Bad(why) => l.problems.push(why),
            Setting::Unset | Setting::Off => {}
        }
        if sys.linux() {
            l.read_linux(sys);
        }
        l
    }

    fn read_linux(&mut self, sys: &Sys) {
        let (own, mounts) = match (sys.read(Path::new("/proc/self/cgroup")), sys.read(Path::new("/proc/self/mountinfo"))) {
            (Ok(own), Ok(mounts)) => (own, mounts),
            (Err(e), _) => {
                self.problems.push(format!("can't read /proc/self/cgroup: {e}"));
                (String::new(), String::new())
            }
            (_, Err(e)) => {
                self.problems.push(format!("can't read /proc/self/mountinfo: {e}"));
                (String::new(), String::new())
            }
        };
        let (found, problem) = memory_hierarchy(&own, &mounts);
        self.problems.extend(problem);
        if let Some(h) = found {
            self.read_memory(sys, &h);
            self.memory_cgroup = Some(h);
        }
        match sys.read(Path::new("/proc/meminfo")) {
            Ok(text) => match (kv(&text, "MemTotal"), kv(&text, "MemAvailable")) {
                (Some(total), Some(available)) => {
                    self.machine = Some(Machine { total: total * 1024, available: available * 1024 });
                }
                _ => self.problems.push("/proc/meminfo has no MemTotal or MemAvailable".into()),
            },
            Err(e) => self.problems.push(format!("can't read /proc/meminfo: {e}")),
        }
    }

    fn read_memory(&mut self, sys: &Sys, h: &Hierarchy) {
        let (limit_files, usage, inactive, active, oom): (&[&'static str], _, _, _, _) = if h.v1 {
            (&["memory.limit_in_bytes"], "memory.usage_in_bytes", "total_inactive_file", "total_active_file", "memory.oom_control")
        } else {
            (&["memory.max", "memory.high"], "memory.current", "inactive_file", "active_file", "memory.events")
        };
        self.oom_file = Some(h.dir.join(oom));
        // Else a cgroup that isn't where the mount says would look like one without a limit.
        if !sys.path(&h.dir).is_dir() {
            self.problems.push(format!("this process's cgroup {} is not there: its own limit is unknown", h.dir.display()));
        }
        for dir in h.ancestors() {
            for &file in limit_files {
                let Some(limit) = self.read_value(sys, &dir.join(file)) else { continue };
                let used = match (self.read_value(sys, &dir.join(usage)), sys.read(&dir.join("memory.stat"))) {
                    (Some(usage), Ok(stat)) => {
                        let cache = [inactive, active].iter().filter_map(|k| kv(&stat, k)).fold(0, u64::saturating_add);
                        Some(usage.saturating_sub(cache))
                    }
                    (Some(_), Err(e)) => {
                        self.problems.push(format!("can't read {}: {e}", dir.join("memory.stat").display()));
                        None
                    }
                    (None, _) => None,
                };
                if used.is_none() {
                    self.problems.push(format!("can't tell how much of {}'s {file} is in use", dir.display()));
                }
                self.memory.push(MemLimit { dir: dir.to_owned(), file, limit, used });
            }
            if !h.v1
                && let Some(swap) = self.read_value(sys, &dir.join("memory.swap.max"))
                && self.swap_max.as_ref().is_none_or(|(s, _)| swap < *s)
            {
                self.swap_max = Some((swap, dir.to_owned()));
            }
        }
    }

    /// A file's text; `None` when it isn't there (a cgroup without that controller, or the root cgroup), and a
    /// problem when it is there and can't be read.
    fn read_raw(&mut self, sys: &Sys, path: &Path) -> Option<String> {
        match sys.read(path) {
            Ok(t) => Some(t),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                self.problems.push(format!("can't read {}: {e}", path.display()));
                None
            }
        }
    }

    /// A limit or usage file's value; `None` for "max" (no limit) as well as for no file.
    fn read_value(&mut self, sys: &Sys, path: &Path) -> Option<u64> {
        let text = self.read_raw(sys, path)?;
        if let Ok(v) = parse_limit(&text) {
            v
        } else {
            self.problems.push(format!("{} holds {:?}, not a number or max", path.display(), text.trim()));
            None
        }
    }

    /// How much more the build may take now: for each limit, what is left of it less a tenth, and of the machine, what
    /// is available less a tenth of it; the smallest. A limit whose use can't be read leaves no room. `None` when
    /// nothing could be read.
    pub(crate) fn free(&self) -> Option<u64> {
        let cgroups = self.memory.iter().map(|m| keep_back(m.limit).saturating_sub(m.used.unwrap_or(m.limit)));
        let machine = self.machine.iter().map(|m| keep_back(m.available));
        cgroups.chain(machine).min()
    }

    /// The memory the build may take: `BRRRLIFT_MEMORY_BUDGET` when set, else what is free now.
    pub(crate) fn budget(&self) -> Option<u64> {
        self.budget_override.or_else(|| self.free())
    }

    /// What `brrrlift limits` prints.
    pub(crate) fn report(&self, sys: &Sys) -> String {
        let mut s = String::new();
        if sys.linux() {
            self.report_memory(&mut s);
        } else {
            s.push_str("memory: not read here, only on Linux\n");
        }
        match (self.budget_override, self.free()) {
            (Some(b), Some(f)) => {
                let _ = writeln!(s, "budget: {} (BRRRLIFT_MEMORY_BUDGET), {} free now", gib(b), gib(f));
            }
            (Some(b), None) => {
                let _ = writeln!(s, "budget: {} (BRRRLIFT_MEMORY_BUDGET)", gib(b));
            }
            (None, Some(f)) => {
                let _ = writeln!(s, "budget: {} free now, {KEEP_BACK_PERCENT}% of each limit kept back", gib(f));
            }
            (None, None) if sys.linux() => s.push_str("budget: unknown, so one rustc at a time\n"),
            (None, None) => s.push_str("budget: none\n"),
        }
        let setting = Setting::read();
        if setting.waits(sys) {
            let _ =
                writeln!(s, "waits: on: a rustc starts when what its crate needed last time fits ({} without a record)", gib(FIRST_NEED));
        } else if setting == Setting::Off {
            s.push_str("waits: off (BRRRLIFT_MEMORY_BUDGET=off)\n");
        } else {
            s.push_str("waits: off here unless BRRRLIFT_MEMORY_BUDGET is a size, such as 6G\n");
        }
        let cpus = self.cpus.map_or_else(|| "unknown".to_owned(), |c| c.to_string());
        let _ = writeln!(
            s,
            "jobs: cargo's own count, {cpus} here by default (its CPUs, a container's CPU quota included); brrrlift doesn't change it"
        );
        for p in &self.problems {
            let _ = writeln!(s, "problem: {p}");
        }
        s
    }

    fn report_memory(&self, s: &mut String) {
        match &self.memory_cgroup {
            Some(h) => {
                let _ = writeln!(s, "cgroup: {} ({})", h.dir.display(), if h.v1 { "v1" } else { "v2" });
            }
            None => s.push_str("cgroup: none with a memory controller\n"),
        }
        for m in &self.memory {
            let used = m.used.map_or_else(|| "use unknown".to_owned(), |u| format!("{} in use", gib(u)));
            let _ = writeln!(s, "{}: {} at {}, {used}", m.file, gib(m.limit), m.dir.display());
        }
        if self.memory_cgroup.is_some() && self.memory.is_empty() {
            s.push_str(if self.problems.is_empty() { "memory limit: none\n" } else { "memory limit: none read, see the problems below\n" });
        }
        if let Some((swap, dir)) = &self.swap_max {
            let _ = writeln!(s, "memory.swap.max: {} at {} (not counted)", gib(*swap), dir.display());
        }
        if let Some(m) = &self.machine {
            let _ = writeln!(s, "machine: {} available of {} (/proc/meminfo MemAvailable)", gib(m.available), gib(m.total));
        }
    }
}

/// The file that counts out-of-memory kills in this process's cgroup, found with two reads (the wrapper's, before
/// and after each rustc): `memory.events` on v2, `memory.oom_control` on v1. `None` with no memory cgroup.
pub(crate) fn oom_file(sys: &Sys) -> Option<PathBuf> {
    let h = memory_hierarchy(&sys.read(Path::new("/proc/self/cgroup")).ok()?, &sys.read(Path::new("/proc/self/mountinfo")).ok()?).0?;
    Some(h.dir.join(if h.v1 { "memory.oom_control" } else { "memory.events" }))
}

/// The `oom_kill` count in `file`.
pub(crate) fn oom_kills(sys: &Sys, file: &Path) -> Option<u64> {
    kv(&sys.read(file).ok()?, "oom_kill")
}

/// `limit` less the share kept back.
fn keep_back(limit: u64) -> u64 {
    limit - limit / 100 * KEEP_BACK_PERCENT
}

/// The memory hierarchy `/proc/self/cgroup` and `/proc/self/mountinfo` place this process in, and what was wrong with
/// what they say. cgroup v1 names its controllers; v2 (`0::/path`) is used when v1 doesn't have the memory one. Inside a
/// cgroup namespace or a bind mount, the mount's root is where the path starts.
pub(crate) fn memory_hierarchy(own: &str, mountinfo: &str) -> (Option<Hierarchy>, Option<String>) {
    let (mut v1_path, mut v2_path) = (None, None);
    for line in own.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(_), Some(controllers), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if controllers.is_empty() {
            v2_path = Some(path);
        } else if controllers.split(',').any(|c| c == "memory") {
            v1_path = Some(path);
        }
    }
    let Some(path) = v1_path.or(v2_path) else { return (None, None) };
    let v1 = v1_path.is_some();
    // Of several mounts (a container's own, the host's bound in beside it), one that holds this cgroup, and of those the
    // one with the shortest root, which shows the most parents. One that another mount covers can't be read.
    let all: Vec<Mount> = mountinfo.lines().filter_map(Mount::parse).collect();
    let memory = |m: &&Mount| if v1 { m.fs == "cgroup" && m.options.split(',').any(|o| o == "memory") } else { m.fs == "cgroup2" };
    let mounts: Vec<&Mount> = all.iter().filter(memory).filter(|m| !m.covered(&all)).collect();
    let placed = mounts.iter().filter_map(|m| Some((m, place_in_mount(&m.root, &m.point, path).ok()?)));
    let (point, dir, problem) = match placed.min_by_key(|(m, _)| Path::new(&m.root).components().count()) {
        Some((m, dir)) => (&m.point, dir, None),
        None => match mounts.first() {
            Some(m) => (&m.point, PathBuf::from(&m.point), place_in_mount(&m.root, &m.point, path).err()),
            None => return (None, Some("this process is in a memory cgroup that no mount shows".into())),
        },
    };
    (Some(Hierarchy { v1, mount: point.into(), dir }), problem)
}

/// A line of `/proc/self/mountinfo`.
struct Mount<'a> {
    id: &'a str,
    parent: &'a str,
    root: String,
    point: String,
    fs: &'a str,
    options: &'a str,
}

impl<'a> Mount<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let (left, right) = line.split_once(" - ")?;
        let (mut left, mut right) = (left.split(' '), right.split(' '));
        let (id, parent, _device) = (left.next()?, left.next()?, left.next()?);
        let (root, point) = (unescape(left.next()?), unescape(left.next()?));
        Some(Self { id, parent, root, point, fs: right.next()?, options: right.nth(1)? })
    }

    /// Whether another mount hides all of this one: over it or over a mount it is in, or beside one of those and above it.
    /// By the mounts' ids, since the order of the lines doesn't tell which came later.
    fn covered(&self, all: &[Self]) -> bool {
        let (mut at, mut below) = (self, self.id);
        // At most as many steps as there are mounts, so that ids that go round in a circle end too.
        for _ in all {
            let over = |m: &Self| m.parent == at.id && m.id != at.id && m.id != below && m.point == at.point;
            let above = |m: &Self| m.parent == at.parent && m.point != at.point && Path::new(&at.point).starts_with(&m.point);
            if all.iter().any(|m| over(m) || (above(m) && m.id != at.parent)) {
                return true;
            }
            match all.iter().find(|m| m.id == at.parent && m.id != at.id) {
                Some(parent) => (at, below) = (parent, at.id),
                None => return false,
            }
        }
        false
    }
}

/// The directory of the cgroup `path` (from `/proc/self/cgroup`) under a mount of `root` at `point`.
fn place_in_mount(root: &str, point: &str, path: &str) -> Result<PathBuf, String> {
    let rel = Path::new(path).strip_prefix(root).map_err(|_| format!("cgroup {path} is outside its mount's root {root}"))?;
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("cgroup {path} is outside this cgroup namespace"));
    }
    Ok(Path::new(point).join(rel))
}

/// mountinfo writes a space, tab, newline or backslash in a path as `\ooo`.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let code = rest.get(i + 1..i + 4).and_then(|o| u8::from_str_radix(o, 8).ok());
        if let Some(c) = code {
            out.push(char::from(c));
            rest = &rest[i + 4..];
        } else {
            out.push('\\');
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// A limit or usage value: `Ok(None)` for no limit (`max`, or v1's near-`i64::MAX`), `Err` for anything else.
pub(crate) fn parse_limit(text: &str) -> Result<Option<u64>, ()> {
    match text.trim() {
        "max" => Ok(None),
        t => t.parse::<u64>().map(|v| (v < V1_UNLIMITED).then_some(v)).map_err(|_| ()),
    }
}

/// The number after `key` in a `key value` or `Key: value kB` file (memory.stat, memory.events, /proc/meminfo).
pub(crate) fn kv(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut it = line.split_whitespace();
        (it.next()?.trim_end_matches(':') == key).then(|| it.next()?.parse().ok())?
    })
}

/// A size such as `6442450944`, `6G`, `6GiB`, `512M` or `512MB` (binary units either way).
pub(crate) fn parse_size(text: &str) -> Option<u64> {
    let t = text.trim();
    let digits = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let n: u64 = t[..digits].parse().ok()?;
    let shift = match t[digits..].trim().to_ascii_uppercase().as_str() {
        "" | "B" => 0,
        "K" | "KB" | "KIB" => 10,
        "M" | "MB" | "MIB" => 20,
        "G" | "GB" | "GIB" => 30,
        "T" | "TB" | "TIB" => 40,
        _ => return None,
    };
    n.checked_mul(1 << shift).filter(|b| *b > 0)
}

/// `bytes` in GiB, one decimal.
pub(crate) fn gib(bytes: u64) -> String {
    let tenths = (u128::from(bytes) * 10 + (1 << 29)) >> 30;
    format!("{}.{} GiB", tenths / 10, tenths % 10)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const GI: u64 = 1 << 30;

    /// `CARGO_TARGET_TMPDIR`, which cargo gives integration tests only: `tmp` in the target directory, the one the test
    /// binary is in that has cargo's `CACHEDIR.TAG`.
    pub(crate) fn tmpdir() -> PathBuf {
        let exe = env::current_exe().unwrap();
        exe.ancestors().find(|d| d.join("CACHEDIR.TAG").is_file()).expect("a target directory above the test binary").join("tmp")
    }

    /// A pretend root: each `(path, text)` is a file under it.
    fn root(name: &str, files: &[(&str, &str)]) -> Sys {
        let dir = tmpdir().join("limits").join(name);
        let _ = fs::remove_dir_all(&dir);
        for (path, text) in files {
            let p = dir.join(path.trim_start_matches('/'));
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        Sys::fake(dir)
    }

    const V2_MOUNT: &str = "30 23 0:26 / /sys/fs/cgroup rw,nosuid shared:4 - cgroup2 cgroup2 rw,nsdelegate\n";
    const MEMINFO: &str = "MemTotal:       16777216 kB\nMemFree:  1000 kB\nMemAvailable:   8388608 kB\n";

    fn limits(sys: &Sys) -> Limits {
        let mut l = Limits { cpus: Some(8), ..Limits::default() };
        l.read_linux(sys);
        l
    }

    #[test]
    fn v2_nested_takes_the_parents_limit_and_its_own_usage() {
        let sys = root(
            "v2_nested",
            &[
                ("/proc/self/cgroup", "0::/ci.slice/job.scope\n"),
                ("/proc/self/mountinfo", V2_MOUNT),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/ci.slice/job.scope/memory.max", "max\n"),
                ("/sys/fs/cgroup/ci.slice/job.scope/memory.high", "max\n"),
                ("/sys/fs/cgroup/ci.slice/job.scope/memory.events", "low 0\nhigh 0\nmax 3\noom 1\noom_kill 1\n"),
                ("/sys/fs/cgroup/ci.slice/memory.max", "4294967296\n"),
                ("/sys/fs/cgroup/ci.slice/memory.high", "max\n"),
                ("/sys/fs/cgroup/ci.slice/memory.current", "1610612736\n"),
                ("/sys/fs/cgroup/ci.slice/memory.stat", "anon 805306368\nfile 805306368\ninactive_file 134217728\nactive_file 402653184\n"),
                ("/sys/fs/cgroup/ci.slice/memory.swap.max", "0\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert_eq!(l.memory.len(), 1);
        let m = &l.memory[0];
        assert_eq!((m.file, m.limit, m.used), ("memory.max", 4 * GI, Some(GI)));
        assert!(m.dir.ends_with("sys/fs/cgroup/ci.slice"));
        // 4 GiB less a tenth, less the 1 GiB in use (the file cache is not counted).
        assert_eq!(l.free(), Some(4 * GI - 4 * GI / 100 * 10 - GI));
        assert_eq!(oom_kills(&sys, l.oom_file.as_ref().unwrap()), Some(1));
        assert_eq!(l.swap_max.as_ref().map(|s| s.0), Some(0));
    }

    #[test]
    fn v2_memory_high_counts_and_the_smallest_limit_wins() {
        let sys = root(
            "v2_high",
            &[
                ("/proc/self/cgroup", "0::/a/b\n"),
                ("/proc/self/mountinfo", V2_MOUNT),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/a/b/memory.max", "max\n"),
                ("/sys/fs/cgroup/a/b/memory.high", "6442450944\n"),
                ("/sys/fs/cgroup/a/b/memory.current", "0\n"),
                ("/sys/fs/cgroup/a/b/memory.stat", "inactive_file 0\n"),
                ("/sys/fs/cgroup/a/memory.max", "12884901888\n"),
                ("/sys/fs/cgroup/a/memory.current", "0\n"),
                ("/sys/fs/cgroup/a/memory.stat", "inactive_file 0\n"),
            ],
        );
        let l = limits(&sys);
        assert_eq!(l.memory.len(), 2);
        assert_eq!(l.free(), Some(6 * GI - 6 * GI / 100 * 10));
    }

    #[test]
    fn v1_reads_limit_and_usage_and_treats_its_huge_number_as_none() {
        let mounts = "41 30 0:36 / /sys/fs/cgroup/cpu,cpuacct rw - cgroup cgroup rw,cpu,cpuacct\n\
                      40 30 0:35 / /sys/fs/cgroup/memory rw - cgroup cgroup rw,memory\n";
        let sys = root(
            "v1",
            &[
                ("/proc/self/cgroup", "12:memory:/docker/abc\n5:cpu,cpuacct:/docker/abc\n0::/\n"),
                ("/proc/self/mountinfo", mounts),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/memory/docker/abc/memory.limit_in_bytes", "8589934592\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.usage_in_bytes", "2147483648\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.stat", "cache 1\ntotal_inactive_file 805306368\ntotal_active_file 268435456\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.oom_control", "oom_kill_disable 0\nunder_oom 0\noom_kill 4\n"),
                ("/sys/fs/cgroup/memory/docker/memory.limit_in_bytes", "9223372036854771712\n"),
                ("/sys/fs/cgroup/memory/memory.limit_in_bytes", "9223372036854771712\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert!(l.memory_cgroup.as_ref().unwrap().v1);
        assert_eq!(l.memory.len(), 1);
        assert_eq!((l.memory[0].limit, l.memory[0].used), (8 * GI, Some(GI)));
        assert_eq!(l.free(), Some(8 * GI - 8 * GI / 100 * 10 - GI));
        assert_eq!(oom_kills(&sys, l.oom_file.as_ref().unwrap()), Some(4));
    }

    #[test]
    fn no_limit_uses_what_the_machine_has_available() {
        let sys = root(
            "none",
            &[
                ("/proc/self/cgroup", "0::/user.slice\n"),
                ("/proc/self/mountinfo", V2_MOUNT),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/user.slice/memory.max", "max\n"),
                ("/sys/fs/cgroup/user.slice/memory.high", "max\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert_eq!(l.memory, []);
        // 8 GiB available, less a tenth of that: what the rest of the machine holds is out of it already.
        assert_eq!(l.free(), Some(keep_back(8 * GI)));
        assert!(l.report(&sys).contains("memory limit: none"), "{}", l.report(&sys));
    }

    #[test]
    fn a_namespace_root_is_the_mount_itself() {
        let mounts = "30 23 0:26 / /sys/fs/cgroup ro - cgroup2 cgroup2 rw\n";
        let (found, problem) = memory_hierarchy("0::/\n", mounts);
        assert_eq!(found.unwrap().dir, Path::new("/sys/fs/cgroup"));
        assert_eq!(problem, None);
        // A bind mount of a sub-tree: the path starts at its root.
        let mounts = "30 23 0:26 /docker/abc /sys/fs/cgroup/memory ro - cgroup cgroup rw,memory\n";
        let (found, problem) = memory_hierarchy("9:memory:/docker/abc/x\n", mounts);
        assert_eq!(found.unwrap().dir, Path::new("/sys/fs/cgroup/memory/x"));
        assert_eq!(problem, None);
        // Outside the namespace: said, and the mount is used.
        let (found, problem) = memory_hierarchy("0::/../other\n", "30 23 0:26 / /sys/fs/cgroup ro - cgroup2 cgroup2 rw\n");
        assert_eq!(found.unwrap().dir, Path::new("/sys/fs/cgroup"));
        assert!(problem.as_ref().unwrap().contains("outside"), "{problem:?}");
    }

    #[test]
    fn of_several_mounts_one_that_holds_the_cgroup_and_shows_the_most_parents_is_used() {
        let mount = |id: u32, root: &str, point: &str| format!("{id} 25 0:26 {root} {point} ro - cgroup2 cgroup2 rw\n");
        let dir = |own: &str, mounts: &[String]| {
            let (found, problem) = memory_hierarchy(own, &mounts.concat());
            assert_eq!(problem, None);
            found.unwrap().dir
        };
        let (own, host) = (mount(30, "/", "/sys/fs/cgroup"), mount(40, "/../..", "/host/sys/fs/cgroup"));
        assert_eq!(dir("0::/\n", &[host.clone(), own.clone()]), Path::new("/sys/fs/cgroup"));
        assert_eq!(dir("0::/\n", &[own, host]), Path::new("/sys/fs/cgroup"));
        // Without a namespace of its own: the host's mount shows the parents' limits too.
        let (own, host) = (mount(30, "/pod/ctr", "/sys/fs/cgroup"), mount(40, "/", "/host/sys/fs/cgroup"));
        assert_eq!(dir("0::/pod/ctr\n", &[own.clone(), host.clone()]), Path::new("/host/sys/fs/cgroup/pod/ctr"));
        // Not when something is mounted over it, over the mount it is in, or beside it on a folder above; in any order.
        let base =
            "1 0 0:2 / / rw - rootfs rootfs rw\n25 1 8:1 / / rw - ext4 /dev/sda1 rw\n45 25 8:2 / /home rw - ext4 /dev/sda2 rw\n".to_owned();
        for over in ["41 40 0:27 / /host/sys/fs/cgroup", "41 25 0:27 / /host/sys", "41 25 0:27 / /host"] {
            let over = format!("{over} rw - tmpfs tmpfs rw\n");
            for order in [[&base, &own, &host, &over], [&over, &host, &own, &base]] {
                assert_eq!(dir("0::/pod/ctr\n", &order.map(Clone::clone)), Path::new("/sys/fs/cgroup"), "{over}");
            }
        }
        let host = "40 39 0:26 / /host/sys/fs/cgroup ro - cgroup2 cgroup2 rw\n".to_owned();
        let sys = "39 25 0:28 / /host/sys ro - sysfs sysfs rw\n".to_owned();
        assert_eq!(dir("0::/pod/ctr\n", &[base.clone(), sys.clone(), host.clone(), own.clone()]), Path::new("/host/sys/fs/cgroup/pod/ctr"));
        let over = "41 39 0:27 / /host/sys rw - tmpfs tmpfs rw\n".to_owned();
        assert_eq!(dir("0::/pod/ctr\n", &[base.clone(), sys.clone(), host.clone(), over, own.clone()]), Path::new("/sys/fs/cgroup"));
        // Nor when that is over a folder the mount it is in is under.
        let over = "41 25 0:27 / /host rw - tmpfs tmpfs rw\n".to_owned();
        assert_eq!(dir("0::/pod/ctr\n", &[base, sys, host, over, own]), Path::new("/sys/fs/cgroup"));
        // Ids that name each other end, whatever they say.
        let _ = memory_hierarchy("0::/\n", "30 31 0:26 / /a ro - cgroup2 cgroup2 rw\n31 30 0:26 / /b ro - cgroup2 cgroup2 rw\n");
    }

    #[test]
    fn a_read_that_fails_is_a_problem_and_no_room_not_no_limit() {
        let sys = root("unreadable", &[("/proc/self/mountinfo", V2_MOUNT)]);
        let l = limits(&sys);
        assert!(l.problems.iter().any(|p| p.contains("/proc/self/cgroup")), "{:?}", l.problems);
        assert!(l.problems.iter().any(|p| p.contains("/proc/meminfo")), "{:?}", l.problems);
        assert_eq!(l.free(), None);
        let sys = root(
            "garbage",
            &[
                ("/proc/self/cgroup", "0::/a\n"),
                ("/proc/self/mountinfo", V2_MOUNT),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/a/memory.max", "lots\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.iter().any(|p| p.contains("not a number")), "{:?}", l.problems);
        assert!(!l.report(&sys).contains("memory limit: none\n"), "{}", l.report(&sys));
        // A cgroup that isn't where the mount says: its limit is unknown, not none.
        let sys = root("gone", &[("/proc/self/cgroup", "0::/a\n"), ("/proc/self/mountinfo", V2_MOUNT), ("/proc/meminfo", MEMINFO)]);
        let l = limits(&sys);
        assert!(l.problems.iter().any(|p| p.contains("/sys/fs/cgroup/a is not there")), "{:?}", l.problems);
        // A limit whose use can't be read doesn't count as room.
        let sys = root(
            "no_usage",
            &[
                ("/proc/self/cgroup", "0::/a\n"),
                ("/proc/self/mountinfo", V2_MOUNT),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/a/memory.max", "1073741824\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.iter().any(|p| p.contains("in use")), "{:?}", l.problems);
        assert_eq!(l.free(), Some(0));
    }

    #[test]
    fn a_budget_that_is_no_size_is_said_and_changes_nothing() {
        let (linux, mac) = (Sys::fake("/nowhere".into()), Sys { root: "/".into(), fake: false });
        for (text, setting, waits) in [
            ("", Setting::Unset, true),
            ("6G", Setting::Budget(6 * GI), true),
            ("off", Setting::Off, false),
            (" OFF ", Setting::Off, false),
        ] {
            assert_eq!(Setting::parse(text), setting, "{text}");
            assert_eq!(setting.waits(&linux), waits, "{text}");
        }
        for text in ["lots", "0", "6Q", "99999999999T"] {
            let bad = Setting::parse(text);
            assert!(matches!(&bad, Setting::Bad(why) if why.contains(text)), "{bad:?}");
            assert!(bad.waits(&linux), "{text}");
            // Where no memory is read, waits without a budget would be one rustc at a time.
            assert_eq!(bad.waits(&mac), cfg!(target_os = "linux"), "{text}");
        }
    }

    #[test]
    fn values_and_sizes_parse() {
        assert_eq!(parse_limit("max\n"), Ok(None));
        assert_eq!(parse_limit("9223372036854771712"), Ok(None));
        assert_eq!(parse_limit("1024\n"), Ok(Some(1024)));
        assert_eq!(parse_limit("x"), Err(()));
        assert_eq!(parse_size("6G"), Some(6 * GI));
        assert_eq!(parse_size("6 GiB"), Some(6 * GI));
        assert_eq!(parse_size("512mb"), Some(512 << 20));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("0"), None);
        assert_eq!(parse_size("6Q"), None);
        assert_eq!(parse_size("G"), None);
        assert_eq!(gib(3 * GI + GI / 2), "3.5 GiB");
        assert_eq!(unescape("/a\\040b"), "/a b");
    }
}
