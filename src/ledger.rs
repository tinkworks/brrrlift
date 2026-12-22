//! Admission: before a rustc starts, its wrapper waits until what that crate needed last time fits in the memory that
//! is free, to keep what cargo's jobs take together within what there is.
//!
//! The ledger is a directory under the target directory (`BRRRLIFT_LEDGER`), shared by every build that uses it:
//! - `lock`: held while a wrapper reads or changes `run/`, and the memory in use: a few small files.
//! - `stuck`: there after a wrapper gave up on `lock`, until one takes it: the others give up sooner.
//! - `run/<ticket>`: one file per wrapper that waits or runs, locked by that wrapper for as long as it lives. The
//!   kernel drops the lock when the process ends, however it ends, so a file whose lock can be taken is left by a
//!   wrapper that is gone, and is removed. Whether an entry is live never depends on its PID, which only says whose
//!   resident memory to read. Ticket names sort in arrival order. What isn't a regular file isn't a wrapper's.
//! - `peak/<crate>-<hash>`, and `peak/<crate>` for any build of it: the largest resident memory of that rustc and
//!   the link it ran, last time it built.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::limits::{self, Limits, Sys, gib};

/// A wait longer than this gets its line on stderr.
const LASTING: Duration = Duration::from_secs(1);

/// How long a wrapper waits, and for what. Tests set their own.
#[derive(Debug, Clone, Copy)]
struct Waits {
    /// How often a waiting wrapper looks again without being woken: memory can free up outside the ledger.
    recheck: Duration,
    /// The longest a rustc waits. Waits end as running rustcs finish, so reaching this most likely means that
    /// something is wrong (a stopped process holding a place); then it starts anyway, and says so.
    turn: Duration,
    /// The longest a wrapper waits for the ledger's lock, which is held only while a few small files are read,
    /// unless its holder is stopped.
    lock: Duration,
    /// The same, after another wrapper has already waited that long in vain.
    stuck_lock: Duration,
}

const WAITS: Waits = Waits {
    recheck: Duration::from_millis(200),
    turn: Duration::from_secs(3600),
    lock: Duration::from_secs(60),
    stuck_lock: Duration::from_secs(1),
};

/// One rustc compile, as the ledger names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    /// `--crate-name`.
    pub(crate) name: String,
    /// The name and cargo's hash for this build of it (`-C extra-filename`, else `-C metadata`), which differs by
    /// profile, features and target.
    pub(crate) key: String,
}

impl Unit {
    /// The compile `args` runs, or `None` for a query (`-vV`, `--print`) that compiles nothing.
    pub(crate) fn from_args(args: &[OsString]) -> Option<Self> {
        let args: Vec<&str> = args.iter().filter_map(|a| a.to_str()).collect();
        if args.iter().any(|a| a.starts_with("--print") || matches!(*a, "-vV" | "-V" | "--version")) {
            return None;
        }
        let value = |flag: &str| {
            args.iter().enumerate().find_map(|(i, a)| match a.strip_prefix(flag) {
                Some("") => args.get(i + 1).copied(),
                Some(rest) => rest.strip_prefix('='),
                None => None,
            })
        };
        let codegen = |opt: &str| {
            args.iter().enumerate().find_map(|(i, a)| {
                let c = if *a == "-C" { *args.get(i + 1)? } else { a.strip_prefix("-C")? };
                c.strip_prefix(opt)?.strip_prefix('=')
            })
        };
        let name = clean(value("--crate-name")?);
        let hash = codegen("extra-filename").map(str::to_owned).or_else(|| codegen("metadata").map(|m| format!("-{m}")));
        let key = format!("{name}{}", hash.as_deref().map_or_else(String::new, clean));
        Some(Self { name, key })
    }
}

/// Only what is safe in a file name.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// Another wrapper in the ledger, as one deciding sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Other {
    pub(crate) running: bool,
    /// Runs with nothing beside it: a retry after an out-of-memory kill.
    pub(crate) alone: bool,
    pub(crate) need: u64,
    /// Its rustc's resident memory now, already counted in what is in use (0 when unknown).
    pub(crate) rss: u64,
    /// It came before this one.
    pub(crate) ahead: bool,
}

/// Why a rustc waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wait {
    /// What it needs, and what is free once the running rustcs grow to what they need.
    Memory { need: u64, free: Option<u64> },
    /// Rustcs that came first are waiting.
    Queue(usize),
    /// A rustc runs alone, or this one must.
    Alone,
}

/// Whether a rustc that needs `need` starts now. Always when nothing runs, whoever else waits, so some rustc of a
/// build can always start. Else not beside a rustc that runs alone, nor when it must run alone itself; not before
/// rustcs that came first and wait; and only when `need`, plus what the running rustcs still grow to (`need - rss`
/// each), fits in `free`. With `budget` (`BRRRLIFT_MEMORY_BUDGET`), also when the running rustcs and this one fit in
/// it.
pub(crate) fn decide(need: u64, alone: bool, others: &[Other], free: Option<u64>, budget: Option<u64>) -> Result<(), Wait> {
    let running: Vec<&Other> = others.iter().filter(|o| o.running).collect();
    if running.is_empty() {
        return Ok(());
    }
    if alone || running.iter().any(|o| o.alone) {
        return Err(Wait::Alone);
    }
    let ahead = others.iter().filter(|o| o.ahead && !o.running).count();
    if ahead > 0 {
        return Err(Wait::Queue(ahead));
    }
    let growth: u64 = running.iter().map(|o| o.need.saturating_sub(o.rss)).fold(0, u64::saturating_add);
    let in_budget = budget.map(|b| b.saturating_sub(running.iter().map(|o| o.rss).sum()));
    let room = match (free, in_budget) {
        (Some(f), Some(b)) => Some(f.min(b)),
        (f, b) => f.or(b),
    };
    let free = room.map(|r| r.saturating_sub(growth));
    if free.is_some_and(|f| need <= f) { Ok(()) } else { Err(Wait::Memory { need, free }) }
}

/// A ledger directory.
pub(crate) struct Ledger {
    dir: PathBuf,
    waits: Waits,
}

/// This wrapper's place in the ledger: its `run/` file, locked while it lives.
pub(crate) struct Ticket {
    file: File,
    path: PathBuf,
    name: String,
    need: u64,
    alone: bool,
    pid: u32,
}

/// What one look at the ledger found.
struct Seen {
    others: Vec<Other>,
    /// Damaged entries, counted as running with the default estimate.
    damaged: usize,
}

impl Ledger {
    /// Opens the ledger at `dir`, making it if need be. A symlink in its place is refused: the ledger is written to.
    pub(crate) fn open(dir: &Path) -> Result<Self, String> {
        for d in [dir.to_owned(), dir.join("run"), dir.join("peak")] {
            match fs::symlink_metadata(&d) {
                Ok(m) if m.file_type().is_symlink() => return Err(format!("{} is a symlink", d.display())),
                Ok(m) if !m.is_dir() => return Err(format!("{} is not a directory", d.display())),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir_all(&d).map_err(|e| format!("can't create {}: {e}", d.display()))?;
                }
                Err(e) => return Err(format!("{}: {e}", d.display())),
            }
        }
        Ok(Self { dir: dir.to_owned(), waits: WAITS })
    }

    /// Takes the ledger's lock, waiting at most `waits.lock`, or `waits.stuck_lock` once a wrapper has given up on it.
    fn lock(&self) -> Result<File, String> {
        let path = self.dir.join("lock");
        if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Err(format!("{} is not a regular file", path.display()));
        }
        let file =
            OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mark = self.dir.join("stuck");
        let stuck = fs::symlink_metadata(&mark).is_ok();
        let file = match file.try_lock() {
            Ok(()) => file,
            Err(fs::TryLockError::Error(e)) => return Err(format!("can't lock {}: {e}", path.display())),
            Err(fs::TryLockError::WouldBlock) => {
                let limit = if stuck { self.waits.stuck_lock } else { self.waits.lock };
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    // If the wait below gave up, the send fails and the file, with its lock, is dropped at once.
                    let _ = file.lock().map(|()| tx.send(file));
                });
                rx.recv_timeout(limit).map_err(|_| {
                    // `create_new`: never through a link someone put there.
                    let _ = OpenOptions::new().write(true).create_new(true).open(&mark);
                    format!("{} stayed locked for {} s", path.display(), limit.as_secs())
                })?
            }
        };
        if stuck {
            let _ = fs::remove_file(&mark);
        }
        Ok(file)
    }

    /// What `unit` needed last time, and whether that is a record; the default when there is none. A record that
    /// can't be read is said, and replaced when this build records its own.
    pub(crate) fn estimate(&self, unit: &Unit, say: &mut dyn FnMut(String)) -> (u64, bool) {
        for key in [&unit.key, &unit.name] {
            let path = self.dir.join("peak").join(key);
            match read_regular(&path) {
                Ok(text) => match text.trim().parse::<u64>() {
                    Ok(peak) if peak > 0 => return (peak, true),
                    _ => say(format!("{} is damaged: {} for now, and rewritten after this build", path.display(), gib(limits::FIRST_NEED))),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => say(format!("can't read {}: {e}", path.display())),
            }
        }
        (limits::FIRST_NEED, false)
    }

    /// Records `peak` as what `unit` needs, for its own build and for any build of the crate. A record within 5% of
    /// it is left as it is. Each file is replaced whole (a rename), so a reader never sees half of one.
    pub(crate) fn record(&self, unit: &Unit, peak: u64) -> Result<(), String> {
        let tmp = self.dir.join("peak").join(format!(".tmp-{}", std::process::id()));
        for key in [&unit.key, &unit.name] {
            let path = self.dir.join("peak").join(key);
            let old = read_regular(&path).ok().and_then(|t| t.trim().parse::<u64>().ok());
            if old.is_some_and(|o| o.abs_diff(peak) <= o / 20) {
                continue;
            }
            let _ = fs::remove_file(&tmp);
            // `create_new`: never through a link someone put there.
            let new = OpenOptions::new().write(true).create_new(true).open(&tmp);
            new.and_then(|mut f| f.write_all(format!("{peak}\n").as_bytes())).and_then(|()| fs::rename(&tmp, &path)).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("{}: {e}", path.display())
            })?;
        }
        Ok(())
    }

    /// Joins the queue: a new `run/` file, locked, that says this wrapper waits.
    fn enter(&self, unit: &Unit, need: u64, alone: bool) -> Result<Ticket, String> {
        let _lock = self.lock()?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = self.dir.join("run").join(format!("{nanos:024}-{:010}", std::process::id()));
        let file =
            OpenOptions::new().read(true).write(true).create_new(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        file.try_lock().map_err(|e| format!("can't lock {}: {e}", path.display()))?;
        let mut t = Ticket { file, path, name: unit.name.clone(), need, alone, pid: 0 };
        t.write(false).map_err(|e| format!("{}: {e}", t.path.display()))?;
        Ok(t)
    }

    /// The files in `run/`, in arrival order. Only regular files: opening a FIFO would wait for its other end.
    fn entries(&self) -> Result<Vec<PathBuf>, String> {
        let run = self.dir.join("run");
        let dir = fs::read_dir(&run).map_err(|e| format!("{}: {e}", run.display()))?;
        let mut paths: Vec<PathBuf> =
            dir.filter_map(Result::ok).filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.path()).collect();
        paths.sort();
        Ok(paths)
    }

    /// Every other live entry; entries left by wrappers that are gone are removed. Call with the lock held.
    fn scan(&self, me: &Path, sys: &Sys) -> Result<Seen, String> {
        let mut seen = Seen { others: Vec::new(), damaged: 0 };
        let my_name = me.file_name().unwrap_or_default().to_owned();
        for path in self.entries()? {
            if path == me {
                continue;
            }
            let Ok(mut file) = File::open(&path) else { continue };
            match file.try_lock() {
                // Its wrapper is gone: it was killed, or stopped half way.
                Ok(()) => {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                // Live; and a lock that can't be tested is taken for a live one.
                Err(fs::TryLockError::WouldBlock | fs::TryLockError::Error(_)) => {}
            }
            let mut text = String::new();
            let _ = file.read_to_string(&mut text);
            let ahead = path.file_name().unwrap_or_default() < my_name.as_os_str();
            if let Some((running, alone, need, pid)) = parse_entry(&text) {
                seen.others.push(Other { running, alone, need, rss: if running { rss(sys, pid) } else { 0 }, ahead });
            } else {
                seen.damaged += 1;
                seen.others.push(Other { running: true, alone: false, need: limits::FIRST_NEED, rss: 0, ahead });
            }
        }
        Ok(seen)
    }

    /// Waits until `unit` may start, then marks it running. `say` gets the line for a wait that lasts.
    pub(crate) fn admit(&self, unit: &Unit, need: u64, alone: bool, sys: &Sys, say: &mut dyn FnMut(String)) -> Result<Ticket, String> {
        let mut ticket = self.enter(unit, need, alone)?;
        self.wait_turn(&mut ticket, sys, say)?;
        Ok(ticket)
    }

    /// Puts `ticket` back in its place in the queue, to run alone, and waits for its turn.
    pub(crate) fn readmit_alone(&self, ticket: &mut Ticket, need: u64, sys: &Sys, say: &mut dyn FnMut(String)) -> Result<(), String> {
        ticket.need = need;
        ticket.alone = true;
        ticket.pid = 0;
        {
            let _lock = self.lock()?;
            ticket.write(false).map_err(|e| format!("{}: {e}", ticket.path.display()))?;
        }
        self.wait_turn(ticket, sys, say)
    }

    fn wait_turn(&self, ticket: &mut Ticket, sys: &Sys, say: &mut dyn FnMut(String)) -> Result<(), String> {
        let start = Instant::now();
        let (wake, woken) = mpsc::channel::<()>();
        let mut watched: Vec<PathBuf> = Vec::new();
        let mut said = false;
        loop {
            let lock = self.lock()?;
            let seen = self.scan(&ticket.path, sys)?;
            let limits = seen.others.iter().any(|o| o.running).then(|| Limits::read(sys));
            let free = limits.as_ref().and_then(Limits::free);
            let budget = limits.as_ref().and_then(|l| l.budget_override);
            let verdict = decide(ticket.need, ticket.alone, &seen.others, free, budget);
            let waited = start.elapsed();
            if verdict.is_ok() || waited >= self.waits.turn {
                ticket.write(true).map_err(|e| format!("{}: {e}", ticket.path.display()))?;
                drop(lock);
                if let Err(why) = verdict {
                    say(format!("{} waited {} min ({}): starting it anyway", ticket.name, waited.as_secs() / 60, describe(&why)));
                }
                return Ok(());
            }
            // Wake when a running rustc's wrapper ends: its lock is dropped then.
            for path in self.entries()? {
                if path == ticket.path || watched.contains(&path) {
                    continue;
                }
                watched.push(path.clone());
                let wake = wake.clone();
                std::thread::spawn(move || {
                    if let Ok(f) = File::open(&path) {
                        let _ = f.lock();
                    }
                    let _ = wake.send(());
                });
            }
            drop(lock);
            if !said && waited >= LASTING {
                said = true;
                let running = seen.others.iter().filter(|o| o.running).count();
                let damaged = if seen.damaged > 0 {
                    format!(", {} damaged ledger entries counted at {}", seen.damaged, gib(limits::FIRST_NEED))
                } else {
                    String::new()
                };
                let why = verdict.map_or_else(|w| describe(&w), |()| String::new());
                say(format!("holding {}: {why}, {running} rustcs running{damaged}", ticket.name));
            }
            let _ = woken.recv_timeout(self.waits.recheck);
        }
    }
}

/// `path`'s text when it is a regular file: reading a FIFO would wait for its other end.
fn read_regular(path: &Path) -> io::Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    fs::read_to_string(path)
}

fn describe(why: &Wait) -> String {
    match why {
        Wait::Memory { need, free } => {
            format!("it needs {}, {} free", gib(*need), free.map_or_else(|| "unknown".into(), gib))
        }
        Wait::Queue(n) => format!("{n} rustcs came first"),
        Wait::Alone => "a rustc runs alone after an out-of-memory kill".into(),
    }
}

/// An entry's text: `running|waiting alone|shared <need> <pid> <crate>`.
fn parse_entry(text: &str) -> Option<(bool, bool, u64, u32)> {
    let mut it = text.split_whitespace();
    let running = match it.next()? {
        "running" => true,
        "waiting" => false,
        _ => return None,
    };
    let alone = match it.next()? {
        "alone" => true,
        "shared" => false,
        _ => return None,
    };
    Some((running, alone, it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}

/// A process's resident memory from `/proc/<pid>/status`; 0 when it can't be read (not Linux), which counts its whole
/// estimate as still to come.
fn rss(sys: &Sys, pid: u32) -> u64 {
    if pid == 0 || !sys.linux() {
        return 0;
    }
    fs::read_to_string(sys.path(Path::new(&format!("/proc/{pid}/status"))))
        .ok()
        .and_then(|t| limits::kv(&t, "VmRSS"))
        .map_or(0, |kib| kib * 1024)
}

impl Ticket {
    fn write(&mut self, running: bool) -> io::Result<()> {
        let state = if running { "running" } else { "waiting" };
        let alone = if self.alone { "alone" } else { "shared" };
        let text = format!("{state} {alone} {} {} {}\n", self.need, self.pid, self.name);
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(text.as_bytes())
    }

    /// Notes the rustc's PID, so others count its resident memory as part of its estimate already in use.
    pub(crate) fn started(&mut self, ledger: &Ledger, pid: u32) {
        self.pid = pid;
        if let Ok(_lock) = ledger.lock() {
            let _ = self.write(true);
        }
    }

    /// Leaves the ledger: the file goes while its lock is still held, so no look at the ledger takes it for one
    /// left behind.
    pub(crate) fn finish(self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GI: u64 = 1 << 30;

    fn other(running: bool, need: u64, rss: u64, ahead: bool) -> Other {
        Other { running, alone: false, need, rss, ahead }
    }

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn ledger(name: &str) -> Ledger {
        let dir = crate::limits::tests::tmpdir().join("ledger").join(name);
        let _ = fs::remove_dir_all(&dir);
        Ledger::open(&dir).unwrap()
    }

    fn unit(name: &str) -> Unit {
        Unit { name: name.into(), key: format!("{name}-0123") }
    }

    /// A ledger's view without real limits: pretend files with nothing in them.
    fn no_sys(name: &str) -> Sys {
        let dir = crate::limits::tests::tmpdir().join("ledger-sys").join(name);
        fs::create_dir_all(&dir).unwrap();
        Sys::fake(dir)
    }

    #[test]
    fn nothing_running_always_starts_whoever_waits() {
        assert_eq!(decide(100 * GI, false, &[], Some(0), None), Ok(()));
        assert_eq!(decide(GI, true, &[], None, None), Ok(()));
        // Everyone else waits too: one of them must start, or the build stalls.
        let waiting = [other(false, GI, 0, true), other(false, GI, 0, true)];
        assert_eq!(decide(GI, false, &waiting, Some(0), None), Ok(()));
    }

    #[test]
    fn a_rustc_starts_when_it_fits_beside_what_the_running_ones_still_grow_to() {
        let running = [other(true, 2 * GI, GI, false)];
        // 1 GiB of the running one's 2 is to come: 2 of 3 free are left.
        assert_eq!(decide(2 * GI, false, &running, Some(3 * GI), None), Ok(()));
        assert_eq!(decide(2 * GI + 1, false, &running, Some(3 * GI), None), Err(Wait::Memory { need: 2 * GI + 1, free: Some(2 * GI) }));
        // Free memory unknown: only one at a time.
        assert!(decide(1, false, &running, None, None).is_err());
        // A budget counts what the running ones hold and still need.
        assert_eq!(decide(GI, false, &running, Some(100 * GI), Some(3 * GI)), Ok(()));
        assert!(decide(GI, false, &running, Some(100 * GI), Some(3 * GI - 1)).is_err());
    }

    #[test]
    fn rustcs_that_came_first_go_first_and_a_retry_runs_alone() {
        let ahead = [other(true, GI, 0, false), other(false, GI, 0, true)];
        assert_eq!(decide(1, false, &ahead, Some(100 * GI), None), Err(Wait::Queue(1)));
        let behind = [other(true, GI, 0, false), other(false, GI, 0, false)];
        assert_eq!(decide(1, false, &behind, Some(100 * GI), None), Ok(()));
        let alone = [Other { alone: true, ..other(true, GI, 0, false) }];
        assert_eq!(decide(1, false, &alone, Some(100 * GI), None), Err(Wait::Alone));
        assert_eq!(decide(1, true, &[other(true, 1, 0, false)], Some(100 * GI), None), Err(Wait::Alone));
    }

    #[test]
    fn a_unit_is_named_by_crate_and_cargo_hash_and_queries_are_not_units() {
        let u = Unit::from_args(&os(&["--crate-name", "hir_ty", "--edition=2024", "-C", "metadata=ab12", "-C", "extra-filename=-ab12"]));
        assert_eq!(u, Some(Unit { name: "hir_ty".into(), key: "hir_ty-ab12".into() }));
        let u = Unit::from_args(&os(&["--crate-name=x", "-Cmetadata=99"])).unwrap();
        assert_eq!(u.key, "x-99");
        assert_eq!(Unit::from_args(&os(&["--crate-name", "../../e/vil"])).unwrap().name, "______e_vil");
        assert_eq!(Unit::from_args(&os(&["-vV"])), None);
        assert_eq!(Unit::from_args(&os(&["-", "--crate-name", "___", "--print=file-names"])), None);
        assert_eq!(Unit::from_args(&os(&["src/main.rs"])), None);
    }

    #[test]
    fn a_left_entry_is_removed_whatever_pid_it_names_and_a_live_one_is_kept() {
        let l = ledger("stale");
        let sys = no_sys("stale");
        // Left by a wrapper that was killed: nobody holds its lock, and it names a PID that is alive (this one).
        fs::write(l.dir.join("run").join("000-1"), format!("running shared {} {} gone\n", 2 * GI, std::process::id())).unwrap();
        // A live one, waiting: its lock is held. With nothing running, this one starts anyway.
        let live = l.dir.join("run").join("000-2");
        fs::write(&live, format!("waiting shared {GI} 0 live\n")).unwrap();
        let held = File::open(&live).unwrap();
        held.lock().unwrap();
        let mut said = Vec::new();
        let t = l.admit(&unit("me"), GI, false, &sys, &mut |s| said.push(s)).unwrap();
        assert!(!l.dir.join("run").join("000-1").exists());
        assert!(live.exists());
        assert_eq!(fs::read_to_string(&t.path).unwrap(), "running shared 1073741824 0 me\n");
        t.finish();
        assert_eq!(fs::read_dir(l.dir.join("run")).unwrap().count(), 1);
    }

    #[test]
    fn peaks_are_recorded_and_a_damaged_one_is_said_and_replaced() {
        let l = ledger("peaks");
        let u = unit("big");
        let mut said = Vec::new();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (limits::FIRST_NEED, false));
        l.record(&u, 3 * GI).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (3 * GI, true));
        // Another build of the same crate starts from it.
        assert_eq!(l.estimate(&Unit { key: "big-ffff".into(), ..u.clone() }, &mut |s| said.push(s)), (3 * GI, true));
        assert_eq!(said, Vec::<String>::new());
        fs::write(l.dir.join("peak").join("big-0123"), "garbage").unwrap();
        fs::write(l.dir.join("peak").join("big"), "").unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (limits::FIRST_NEED, false));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("damaged"), "{said:?}");
        l.record(&u, GI).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (GI, true));
        // A good record follows the crate as it grows, but not by less than 5%.
        l.record(&u, GI + GI / 25).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (GI, true));
        l.record(&u, 2 * GI).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (2 * GI, true));
        assert_eq!(said.len(), 2, "{said:?}");
    }

    #[test]
    fn a_symlink_or_a_file_in_place_of_the_ledger_is_refused() {
        let dir = crate::limits::tests::tmpdir().join("ledger").join("refused");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("run"), "").unwrap();
        assert!(Ledger::open(&dir).err().unwrap().contains("not a directory"));
        #[cfg(unix)]
        {
            let link = dir.with_file_name("refused-link");
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(&dir, &link).unwrap();
            assert!(Ledger::open(&link).err().unwrap().contains("symlink"));
        }
    }

    #[test]
    fn a_damaged_entry_counts_as_a_running_rustc() {
        let l = ledger("damaged");
        let sys = no_sys("damaged");
        let path = l.dir.join("run").join("000-1");
        fs::write(&path, "nonsense").unwrap();
        let held = File::open(&path).unwrap();
        held.lock().unwrap();
        let seen = l.scan(&l.dir.join("run").join("zzz"), &sys).unwrap();
        assert_eq!(seen.damaged, 1);
        assert_eq!(seen.others, [other(true, limits::FIRST_NEED, 0, true)]);
    }

    /// An entry in `run/` that holds `text`, locked as a live wrapper's is while the file lives.
    fn live(l: &Ledger, name: &str, text: &str) -> (PathBuf, File) {
        let path = l.dir.join("run").join(name);
        fs::write(&path, text).unwrap();
        let held = File::open(&path).unwrap();
        held.lock().unwrap();
        (path, held)
    }

    #[test]
    fn a_running_rustcs_resident_memory_is_read_by_the_pid_it_noted() {
        let l = ledger("rss");
        let dir = crate::limits::tests::tmpdir().join("ledger-sys").join("rss");
        fs::create_dir_all(dir.join("proc/4242")).unwrap();
        fs::write(dir.join("proc/4242/status"), "Name:\trustc\nVmHWM:\t  900000 kB\nVmRSS:\t  524288 kB\n").unwrap();
        let sys = Sys::fake(dir);
        let _running = live(&l, "000-1", &format!("running shared {GI} 4242 big\n"));
        // Waiting ones have no rustc yet, and one whose rustc just ended has no status.
        let _waiting = live(&l, "000-2", &format!("waiting shared {GI} 4242 next\n"));
        let _ended = live(&l, "000-3", &format!("running shared {GI} 4243 gone\n"));
        let seen = l.scan(&l.dir.join("run").join("zzz"), &sys).unwrap();
        assert_eq!(seen.others, [other(true, GI, GI / 2, true), other(false, GI, 0, true), other(true, GI, 0, true)]);
    }

    #[test]
    fn a_rustc_that_waited_the_longest_it_may_starts_and_says_so() {
        let l = Ledger { waits: Waits { recheck: Duration::from_millis(1), turn: Duration::from_millis(5), ..WAITS }, ..ledger("longest") };
        // Nothing can be read of the memory here, so it waits for the one that runs, which never ends.
        let _held = live(&l, "000-1", &format!("running shared {GI} 0 stopped\n"));
        let mut said = Vec::new();
        let t = l.admit(&unit("me"), GI, false, &no_sys("longest"), &mut |s| said.push(s)).unwrap();
        assert_eq!(fs::read_to_string(&t.path).unwrap(), "running shared 1073741824 0 me\n");
        assert_eq!(said, ["me waited 0 min (it needs 1.0 GiB, unknown free): starting it anyway"]);
    }

    #[test]
    fn a_waiting_rustc_is_woken_when_a_running_one_ends() {
        // It would look again by itself only after an hour.
        let hour = Duration::from_secs(3600);
        let l = Ledger { waits: Waits { recheck: hour, turn: hour, ..WAITS }, ..ledger("woken") };
        let (path, held) = live(&l, "000-1", &format!("running shared {GI} 0 first\n"));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let t = l.admit(&unit("me"), GI, false, &no_sys("woken"), &mut |_| {}).unwrap();
            let _ = tx.send(l.dir.join("run").join("000-1").exists());
            t.finish();
        });
        assert_eq!(rx.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout), "started beside it");
        fs::remove_file(&path).unwrap();
        drop(held);
        assert_eq!(rx.recv_timeout(Duration::from_secs(30)), Ok(false));
    }

    #[test]
    fn a_lock_that_stays_held_is_given_up_on_sooner_the_next_time() {
        let l = Ledger { waits: Waits { lock: Duration::from_millis(5), stuck_lock: Duration::ZERO, ..WAITS }, ..ledger("stuck") };
        let mark = l.dir.join("stuck");
        let held = l.lock().unwrap();
        assert!(l.lock().unwrap_err().contains("stayed locked"));
        assert!(mark.exists());
        // The mark is there, so the full wait (now an hour) is not taken again.
        let l = Ledger { waits: Waits { lock: Duration::from_secs(3600), ..l.waits }, ..l };
        assert!(l.lock().unwrap_err().contains("stayed locked for 0 s"));
        // Once it is free, whoever takes it removes the mark.
        drop(held);
        let l = Ledger { waits: WAITS, ..l };
        drop(l.lock().unwrap());
        assert!(!mark.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_in_the_ledger_is_never_opened() {
        let l = ledger("fifo");
        let fifo = |path: &Path| assert!(std::process::Command::new("mkfifo").arg(path).status().unwrap().success());
        fifo(&l.dir.join("run").join("000-1"));
        fifo(&l.dir.join("peak").join("me-0123"));
        let (tx, rx) = mpsc::channel();
        // On a thread: opening one waits for its other end, which nobody opens.
        std::thread::spawn(move || {
            let mut said = Vec::new();
            let need = l.estimate(&unit("me"), &mut |s| said.push(s));
            let t = l.admit(&unit("me"), GI, false, &no_sys("fifo"), &mut |_| {}).unwrap();
            t.finish();
            l.record(&unit("me"), GI).unwrap();
            fs::remove_file(l.dir.join("lock")).unwrap();
            fifo(&l.dir.join("lock"));
            let _ = tx.send((need, said, l.estimate(&unit("me"), &mut |_| {}), l.lock().unwrap_err()));
        });
        let (need, said, after, lock) = rx.recv_timeout(Duration::from_secs(30)).expect("it hangs");
        assert_eq!(need, (limits::FIRST_NEED, false));
        assert!(said.len() == 1 && said[0].ends_with("me-0123: not a regular file"), "{said:?}");
        assert_eq!(after, (GI, true));
        assert!(lock.ends_with("lock is not a regular file"), "{lock}");
    }
}
