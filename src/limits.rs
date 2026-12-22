//! What a build may use: the memory and CPU limits of this process's cgroup (v2 or v1, every parent included, since a
//! parent's limit counts too) and of the machine. Linux reads `/proc` and `/sys`; macOS runs `sysctl` and `vm_stat`.
//!
//! The parsing is pure and tested with pretend files; `read` does the I/O.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

/// What a rustc is expected to need when there is no record of it, and what each job is sized to. Measured, cold
/// builds at 4 jobs took 0.4 to 0.65 GiB a job, and the largest single rustc was 1.1 GiB (rust-analyzer's `hir_ty`,
/// docs/memory.md) and 0.8 GiB (docs/memory.md, the generated workspace); 2 GiB held back builds that fit.
pub(crate) const PER_JOB: u64 = 1 << 30;

/// The share of the limit kept back for cargo, the linker's own spikes and the shell.
const KEEP_BACK_PERCENT: u64 = 10;

/// cgroup v1 writes "no limit" as a page-rounded `i64::MAX`; anything this large is no limit.
const V1_UNLIMITED: u64 = 1 << 62;

/// `BRRRLIFT_MEMORY_BUDGET=off`: no job count, no waits, no retry.
const OFF: &str = "off";

/// Whether brrrlift fits builds to the memory here: on Linux, unless `BRRRLIFT_MEMORY_BUDGET=off`. Elsewhere only with
/// a budget set: no container limit applies there, and macOS's free pages say little about what it can give.
pub(crate) fn fits_builds(sys: &Sys) -> bool {
    match env::var_os("BRRRLIFT_MEMORY_BUDGET").filter(|v| !v.is_empty()) {
        Some(v) => v != OFF,
        None => sys.linux(),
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
    /// In use and not reclaimable: usage less inactive page cache (`None` when it couldn't be read).
    pub(crate) used: Option<u64>,
}

/// The machine's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Machine {
    pub(crate) total: u64,
    pub(crate) available: u64,
    pub(crate) source: &'static str,
}

/// Everything read, and every read that failed.
#[derive(Debug, Clone, Default)]
pub(crate) struct Limits {
    pub(crate) memory_cgroup: Option<Hierarchy>,
    pub(crate) memory: Vec<MemLimit>,
    /// The smallest `memory.swap.max` (cgroup v2), shown only: swap is not counted as room for the build.
    pub(crate) swap_max: Option<(u64, PathBuf)>,
    pub(crate) machine: Option<Machine>,
    /// Whole CPUs a cgroup's quota allows, and the cgroup that sets it.
    pub(crate) cpu_quota: Option<(usize, PathBuf)>,
    /// `std::thread::available_parallelism`: what cargo itself runs at by default.
    pub(crate) cpus: Option<usize>,
    /// The file whose `oom_kill` count goes up when the kernel kills a process here for lack of memory.
    pub(crate) oom_file: Option<PathBuf>,
    /// `BRRRLIFT_MEMORY_BUDGET`, when set.
    pub(crate) budget_override: Option<u64>,
    pub(crate) problems: Vec<String>,
}

impl Limits {
    /// Reads them all. A read that fails is in `problems`, never taken for "no limit".
    pub(crate) fn read(sys: &Sys) -> Self {
        let mut l = Self { cpus: std::thread::available_parallelism().ok().map(std::num::NonZero::get), ..Self::default() };
        if l.cpus.is_none() {
            l.problems.push("can't tell how many CPUs cargo would use (available_parallelism failed)".into());
        }
        match env::var("BRRRLIFT_MEMORY_BUDGET") {
            Ok(v) if !v.is_empty() && v != OFF => match parse_size(&v) {
                Some(b) => l.budget_override = Some(b),
                None => l.problems.push(format!("BRRRLIFT_MEMORY_BUDGET={v} is not a size such as 6G, 6GiB or 6442450944: ignored")),
            },
            Err(env::VarError::NotUnicode(_)) => l.problems.push("BRRRLIFT_MEMORY_BUDGET is not UTF-8: ignored".into()),
            _ => {}
        }
        if sys.linux() {
            l.read_linux(sys);
        } else if cfg!(target_os = "macos") {
            l.read_macos();
        } else {
            l.problems.push("memory limits are read on Linux and macOS only".into());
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
        let found = find_hierarchies(&own, &mounts);
        self.problems.extend(found.problems);
        if let Some(h) = found.memory {
            self.read_memory(sys, &h);
            self.memory_cgroup = Some(h);
        }
        if let Some(h) = found.cpu {
            self.read_cpu(sys, &h);
        }
        match sys.read(Path::new("/proc/meminfo")) {
            Ok(text) => match (kv(&text, "MemTotal"), kv(&text, "MemAvailable")) {
                (Some(total), Some(available)) => {
                    self.machine = Some(Machine { total: total * 1024, available: available * 1024, source: "/proc/meminfo MemAvailable" });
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

    fn read_cpu(&mut self, sys: &Sys, h: &Hierarchy) {
        for dir in h.ancestors() {
            let quota = if h.v1 {
                match (self.read_raw(sys, &dir.join("cpu.cfs_quota_us")), self.read_raw(sys, &dir.join("cpu.cfs_period_us"))) {
                    (Some(q), Some(p)) => v1_cpu_quota(&q, &p),
                    _ => None,
                }
            } else {
                self.read_raw(sys, &dir.join("cpu.max")).and_then(|t| v2_cpu_quota(&t))
            };
            if let Some(q) = quota
                && self.cpu_quota.as_ref().is_none_or(|(c, _)| q < *c)
            {
                self.cpu_quota = Some((q, dir.to_owned()));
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

    fn read_macos(&mut self) {
        let run = |cmd: &str, args: &[&str]| {
            Command::new(cmd)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        let total = run("sysctl", &["-n", "hw.memsize"]).and_then(|t| t.trim().parse::<u64>().ok());
        let free = run("vm_stat", &[]).and_then(|t| vm_stat_free(&t));
        match (total, free) {
            (Some(total), Some(available)) => self.machine = Some(Machine { total, available, source: "vm_stat Pages free" }),
            (None, _) => self.problems.push("can't read sysctl hw.memsize".into()),
            (_, None) => self.problems.push("can't read the free pages vm_stat reports".into()),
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

    /// The memory the build is sized to: `BRRRLIFT_MEMORY_BUDGET` when set, else what is free now.
    pub(crate) fn budget(&self) -> Option<u64> {
        self.budget_override.or_else(|| self.free())
    }

    /// The CPUs cargo would use, no more than a cgroup's quota allows.
    pub(crate) fn cpus(&self) -> usize {
        let cpus = self.cpus.unwrap_or(1);
        self.cpu_quota.as_ref().map_or(cpus, |(q, _)| cpus.min(*q)).max(1)
    }

    /// The job count: one per CPU, no more than the budget holds at `PER_JOB` each, at least 1. With no budget read,
    /// 1: a build that can't see its memory runs one rustc at a time rather than risk a kill.
    pub(crate) fn jobs(&self) -> usize {
        let by_memory = self.budget().map_or(1, |b| usize::try_from(b / PER_JOB).unwrap_or(usize::MAX));
        self.cpus().min(by_memory).max(1)
    }

    /// What `brrrlift limits` prints.
    pub(crate) fn report(&self) -> String {
        let mut s = String::new();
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
            s.push_str("memory limit: none\n");
        }
        if let Some((swap, dir)) = &self.swap_max {
            let _ = writeln!(s, "memory.swap.max: {} at {} (not counted)", gib(*swap), dir.display());
        }
        if let Some(m) = &self.machine {
            let _ = writeln!(s, "machine: {} available of {} ({})", gib(m.available), gib(m.total), m.source);
        }
        let quota = self.cpu_quota.as_ref().map_or_else(|| "no cpu quota".to_owned(), |(q, d)| format!("cpu quota {q} at {}", d.display()));
        let cpus = self.cpus.map_or_else(|| "unknown".to_owned(), |c| c.to_string());
        let _ = writeln!(s, "cpus: {} (available_parallelism {cpus}, {quota})", self.cpus());
        match (self.budget_override, self.free()) {
            (Some(b), free) => {
                let free = free.map_or_else(|| "unknown".to_owned(), gib);
                let _ = writeln!(s, "budget: {} (BRRRLIFT_MEMORY_BUDGET), {free} free now", gib(b));
            }
            (None, Some(f)) => {
                let _ = writeln!(s, "budget: {} free now, {KEEP_BACK_PERCENT}% of each limit kept back", gib(f));
            }
            (None, None) => s.push_str("budget: unknown\n"),
        }
        let _ = writeln!(s, "jobs: {} ({} a job, at most {} CPUs)", self.jobs(), gib(PER_JOB), self.cpus());
        if !fits_builds(&Sys::new()) {
            s.push_str("not used here: rustcs start as cargo starts them (set BRRRLIFT_MEMORY_BUDGET, such as 6G, to use them)\n");
        }
        for p in &self.problems {
            let _ = writeln!(s, "problem: {p}");
        }
        s
    }
}

/// The file that counts out-of-memory kills in this process's cgroup, found with two reads (the wrapper's, before
/// and after each rustc): `memory.events` on v2, `memory.oom_control` on v1. `None` with no memory cgroup.
pub(crate) fn oom_file(sys: &Sys) -> Option<PathBuf> {
    let found = find_hierarchies(&sys.read(Path::new("/proc/self/cgroup")).ok()?, &sys.read(Path::new("/proc/self/mountinfo")).ok()?);
    let h = found.memory?;
    Some(h.dir.join(if h.v1 { "memory.oom_control" } else { "memory.events" }))
}

/// The `oom_kill` count in `file`.
pub(crate) fn oom_kills(sys: &Sys, file: &Path) -> Option<u64> {
    kv(&sys.read(file).ok()?, "oom_kill")
}

/// Who set cargo's job count, if anyone did: `CARGO_BUILD_JOBS`, `-j`/`--jobs` or `--config` naming jobs in `args`
/// (cargo's own, up to `--`), or `jobs` in a cargo config file cargo reads from `cwd` (each `.cargo/config.toml` up
/// from it, then `$CARGO_HOME`'s). A config file that can't be read counts as setting it: brrrlift never overrides
/// what it can't see.
pub(crate) fn jobs_set_by(args: &[std::ffi::OsString], cwd: &Path) -> Option<String> {
    if env::var_os("CARGO_BUILD_JOBS").is_some() {
        return Some("CARGO_BUILD_JOBS".into());
    }
    let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).take_while(|a| a != "--").collect();
    for (i, a) in args.iter().enumerate() {
        if a == "--jobs" || a.starts_with("--jobs=") || (a.starts_with("-j") && !a.starts_with("--")) {
            return Some(a.clone());
        }
        let config = if a == "--config" { args.get(i + 1).map(String::as_str) } else { a.strip_prefix("--config=") };
        if let Some(c) = config
            && (c.contains("jobs") || Path::new(c).is_file())
        {
            return Some(format!("--config {c}"));
        }
    }
    let cargo_home = env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| env::var_os("HOME").map(|h| Path::new(&h).join(".cargo")));
    let dirs = cwd.ancestors().map(|d| d.join(".cargo")).chain(cargo_home);
    for dir in dirs {
        for name in ["config.toml", "config"] {
            let path = dir.join(name);
            match fs::read_to_string(&path) {
                Ok(text) if config_sets_jobs(&text) => return Some(path.display().to_string()),
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Some(format!("{} (unreadable: {e})", path.display())),
                _ => {}
            }
        }
    }
    None
}

/// Whether cargo config text sets `jobs`: `jobs = 4` under `[build]`, `build.jobs = 4`, `build = { jobs = 4 }`. Read
/// line by line, so a `jobs =` anywhere outside a string or comment counts: it is never overridden by mistake.
pub(crate) fn config_sets_jobs(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.split('#').next().unwrap_or("");
        line.match_indices("jobs").any(|(i, _)| {
            let before = line[..i].chars().next_back();
            let after = line[i + 4..].trim_start().chars().next();
            matches!(before, None | Some(' ' | '\t' | '.' | '{' | ',')) && after == Some('=')
        })
    })
}

/// `limit` less the share kept back.
fn keep_back(limit: u64) -> u64 {
    limit - limit / 100 * KEEP_BACK_PERCENT
}

/// The hierarchies `/proc/self/cgroup` and `/proc/self/mountinfo` place this process in.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) memory: Option<Hierarchy>,
    pub(crate) cpu: Option<Hierarchy>,
    pub(crate) problems: Vec<String>,
}

/// Finds the memory and CPU hierarchies. cgroup v1 names its controllers; v2 (`0::/path`) holds every enabled one,
/// and is used for a controller v1 doesn't have. Inside a cgroup namespace or a bind mount, the mount's root is where
/// the path starts.
pub(crate) fn find_hierarchies(own: &str, mountinfo: &str) -> Found {
    let mut found = Found::default();
    let mut v2_path = None;
    let mut v1: Vec<(Vec<&str>, &str)> = Vec::new();
    for line in own.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(_), Some(controllers), Some(path)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if controllers.is_empty() {
            v2_path = Some(path);
        } else {
            v1.push((controllers.split(',').collect(), path));
        }
    }
    let mut mounts = Vec::new();
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let left: Vec<&str> = left.split(' ').collect();
        let right: Vec<&str> = right.split(' ').collect();
        if let (Some(root), Some(point), Some(fs), Some(opts)) = (left.get(3), left.get(4), right.first(), right.get(2)) {
            mounts.push((unescape(root), unescape(point), *fs, *opts));
        }
    }
    let mut place = |controller: &str| -> Option<Hierarchy> {
        let v1_path = v1.iter().find(|(c, _)| c.contains(&controller)).map(|(_, p)| *p);
        let (path, is_v1) = match (v1_path, v2_path) {
            (Some(p), _) => (p, true),
            (None, Some(p)) => (p, false),
            (None, None) => return None,
        };
        let mount = mounts.iter().find(
            |(_, _, fs, opts)| {
                if is_v1 { *fs == "cgroup" && opts.split(',').any(|o| o == controller) } else { *fs == "cgroup2" }
            },
        );
        let Some((root, point, _, _)) = mount else {
            found.problems.push(format!("this process is in a {controller} cgroup that no mount shows"));
            return None;
        };
        let dir = match place_in_mount(root, point, path) {
            Ok(dir) => dir,
            Err(why) => {
                found.problems.push(why);
                PathBuf::from(point)
            }
        };
        Some(Hierarchy { v1: is_v1, mount: point.into(), dir })
    };
    found.memory = place("memory");
    found.cpu = place("cpu");
    found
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

/// Whole CPUs from cgroup v2's `cpu.max` (`<quota> <period>` or `max <period>`), at least 1.
pub(crate) fn v2_cpu_quota(text: &str) -> Option<usize> {
    let mut it = text.split_whitespace();
    let (quota, period) = (it.next()?.parse::<u64>().ok()?, it.next()?.parse::<u64>().ok()?);
    whole_cpus(quota, period)
}

/// Whole CPUs from cgroup v1's `cpu.cfs_quota_us` (-1 for none) and `cpu.cfs_period_us`.
pub(crate) fn v1_cpu_quota(quota: &str, period: &str) -> Option<usize> {
    whole_cpus(quota.trim().parse().ok()?, period.trim().parse().ok()?)
}

fn whole_cpus(quota: u64, period: u64) -> Option<usize> {
    (period > 0).then(|| usize::try_from(quota / period).unwrap_or(usize::MAX).max(1))
}

/// The number after `key` in a `key value` or `Key: value kB` file (memory.stat, memory.events, /proc/meminfo).
pub(crate) fn kv(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut it = line.split_whitespace();
        (it.next()?.trim_end_matches(':') == key).then(|| it.next()?.parse().ok())?
    })
}

/// Free memory from `vm_stat`: "Pages free" times the page size in its first line.
pub(crate) fn vm_stat_free(text: &str) -> Option<u64> {
    let page: u64 = text.lines().next()?.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let pages: u64 = text.lines().find_map(|l| l.strip_prefix("Pages free:"))?.trim().trim_end_matches('.').parse().ok()?;
    Some(pages * page)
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
                ("/sys/fs/cgroup/ci.slice/memory.stat", "anon 805306368\nfile 805306368\ninactive_file 536870912\n"),
                ("/sys/fs/cgroup/ci.slice/memory.swap.max", "0\n"),
                ("/sys/fs/cgroup/ci.slice/cpu.max", "200000 100000\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert_eq!(l.memory.len(), 1);
        let m = &l.memory[0];
        assert_eq!((m.file, m.limit, m.used), ("memory.max", 4 * GI, Some(GI)));
        assert!(m.dir.ends_with("sys/fs/cgroup/ci.slice"));
        // 4 GiB less a tenth, less the 1 GiB in use (inactive page cache is not counted).
        assert_eq!(l.free(), Some(4 * GI - 4 * GI / 100 * 10 - GI));
        assert_eq!(l.cpus(), 2);
        assert_eq!(l.jobs(), 2);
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
        assert_eq!(l.jobs(), 5);
    }

    #[test]
    fn v1_reads_limit_usage_and_quota_and_treats_its_huge_number_as_none() {
        let mounts = "40 30 0:35 / /sys/fs/cgroup/memory rw - cgroup cgroup rw,memory\n\
                      41 30 0:36 / /sys/fs/cgroup/cpu,cpuacct rw - cgroup cgroup rw,cpu,cpuacct\n";
        let sys = root(
            "v1",
            &[
                ("/proc/self/cgroup", "12:memory:/docker/abc\n5:cpu,cpuacct:/docker/abc\n0::/\n"),
                ("/proc/self/mountinfo", mounts),
                ("/proc/meminfo", MEMINFO),
                ("/sys/fs/cgroup/memory/docker/abc/memory.limit_in_bytes", "8589934592\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.usage_in_bytes", "2147483648\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.stat", "cache 1\ntotal_inactive_file 1073741824\n"),
                ("/sys/fs/cgroup/memory/docker/abc/memory.oom_control", "oom_kill_disable 0\nunder_oom 0\noom_kill 4\n"),
                ("/sys/fs/cgroup/memory/docker/memory.limit_in_bytes", "9223372036854771712\n"),
                ("/sys/fs/cgroup/memory/memory.limit_in_bytes", "9223372036854771712\n"),
                ("/sys/fs/cgroup/cpu,cpuacct/docker/abc/cpu.cfs_quota_us", "350000\n"),
                ("/sys/fs/cgroup/cpu,cpuacct/docker/abc/cpu.cfs_period_us", "100000\n"),
                ("/sys/fs/cgroup/cpu,cpuacct/docker/cpu.cfs_quota_us", "-1\n"),
                ("/sys/fs/cgroup/cpu,cpuacct/docker/cpu.cfs_period_us", "100000\n"),
            ],
        );
        let l = limits(&sys);
        assert!(l.problems.is_empty(), "{:?}", l.problems);
        assert!(l.memory_cgroup.as_ref().unwrap().v1);
        assert_eq!(l.memory.len(), 1);
        assert_eq!((l.memory[0].limit, l.memory[0].used), (8 * GI, Some(GI)));
        assert_eq!(l.free(), Some(8 * GI - 8 * GI / 100 * 10 - GI));
        assert_eq!(l.cpus(), 3);
        assert_eq!(l.jobs(), 3);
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
        assert_eq!(l.jobs(), l.cpus().min(7));
        assert!(l.report().contains("memory limit: none"), "{}", l.report());
    }

    #[test]
    fn a_namespace_root_is_the_mount_itself() {
        let mounts = "30 23 0:26 / /sys/fs/cgroup ro - cgroup2 cgroup2 rw\n";
        let found = find_hierarchies("0::/\n", mounts);
        assert_eq!(found.memory.unwrap().dir, Path::new("/sys/fs/cgroup"));
        // A bind mount of a sub-tree: the path starts at its root.
        let mounts = "30 23 0:26 /docker/abc /sys/fs/cgroup/memory ro - cgroup cgroup rw,memory\n";
        let found = find_hierarchies("9:memory:/docker/abc/x\n", mounts);
        assert_eq!(found.memory.unwrap().dir, Path::new("/sys/fs/cgroup/memory/x"));
        // Outside the namespace: said, and the mount is used.
        let found = find_hierarchies("0::/../other\n", "30 23 0:26 / /sys/fs/cgroup ro - cgroup2 cgroup2 rw\n");
        assert_eq!(found.memory.unwrap().dir, Path::new("/sys/fs/cgroup"));
        assert!(found.problems[0].contains("outside"), "{:?}", found.problems);
    }

    #[test]
    fn a_read_that_fails_is_a_problem_and_one_job_not_no_limit() {
        let sys = root("unreadable", &[("/proc/self/mountinfo", V2_MOUNT)]);
        let l = limits(&sys);
        assert!(l.problems.iter().any(|p| p.contains("/proc/self/cgroup")), "{:?}", l.problems);
        assert!(l.problems.iter().any(|p| p.contains("/proc/meminfo")), "{:?}", l.problems);
        assert_eq!(l.free(), None);
        assert_eq!(l.jobs(), 1);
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
        assert_eq!(l.jobs(), 1);
    }

    #[test]
    fn a_budget_override_sizes_the_jobs() {
        let l = Limits { cpus: Some(16), budget_override: Some(9 * GI), ..Limits::default() };
        assert_eq!(l.jobs(), 9);
        let l = Limits { cpus: Some(2), budget_override: Some(90 * GI), ..Limits::default() };
        assert_eq!(l.jobs(), 2);
        let l = Limits { cpus: Some(2), budget_override: Some(GI + GI / 2), ..Limits::default() };
        assert_eq!(l.jobs(), 1);
    }

    #[test]
    fn jobs_in_a_cargo_config_are_seen_and_jobs_elsewhere_are_not() {
        for set in ["[build]\njobs = 4\n", "build.jobs=2", "build = { target-dir = \"t\", jobs = 2 }", "[build]\n  jobs\t= -1"] {
            assert!(config_sets_jobs(set), "{set}");
        }
        for not in ["[alias]\nt = \"test --jobs 2\"\n", "t = \"test --jobs=2\"", "# jobs = 4", "[build]\nrustflags = []\n", "myjobs = 1"] {
            assert!(!config_sets_jobs(not), "{not}");
        }
    }

    #[test]
    fn jobs_on_the_command_line_are_the_callers() {
        let os = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        let cwd = tmpdir();
        for args in [&["build", "-j", "2"][..], &["build", "-j2"], &["build", "--jobs=2"], &["build", "--config", "build.jobs=2"]] {
            assert!(jobs_set_by(&os(args), &cwd).is_some(), "{args:?}");
        }
        // After `--`, the arguments are the program's.
        assert!(!jobs_set_by(&os(&["test", "--", "-j", "2"]), &cwd).is_some_and(|by| by.contains("-j")));
    }

    #[test]
    fn values_and_sizes_parse() {
        assert_eq!(parse_limit("max\n"), Ok(None));
        assert_eq!(parse_limit("9223372036854771712"), Ok(None));
        assert_eq!(parse_limit("1024\n"), Ok(Some(1024)));
        assert_eq!(parse_limit("x"), Err(()));
        assert_eq!(v2_cpu_quota("max 100000\n"), None);
        assert_eq!(v2_cpu_quota("50000 100000\n"), Some(1));
        assert_eq!(v1_cpu_quota("-1", "100000"), None);
        assert_eq!(parse_size("6G"), Some(6 * GI));
        assert_eq!(parse_size("6 GiB"), Some(6 * GI));
        assert_eq!(parse_size("512mb"), Some(512 << 20));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("0"), None);
        assert_eq!(parse_size("6Q"), None);
        assert_eq!(parse_size("G"), None);
        assert_eq!(gib(3 * GI + GI / 2), "3.5 GiB");
        assert_eq!(unescape("/a\\040b"), "/a b");
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               12345.\nPages active: 1.\n";
        assert_eq!(vm_stat_free(vm), Some(12345 * 16384));
    }
}
