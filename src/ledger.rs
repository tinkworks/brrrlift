//! Admission: before a rustc starts, its wrapper waits until what that crate needed last time fits in the memory that
//! is free, so cargo's jobs never take more together than there is.
//!
//! The ledger is a directory under the target directory (`BRRRLIFT_LEDGER`), shared by every build that uses it:
//! - `lock`: held while a wrapper reads or changes `run/`, for microseconds.
//! - `run/<ticket>`: one file per wrapper that waits or runs, locked by that wrapper for as long as it lives. The
//!   kernel drops the lock when the process ends, however it ends, so a file whose lock can be taken is left by a
//!   wrapper that is gone, and is removed. Whether an entry is
//!   live never depends on its PID, which only says whose resident memory to read. Ticket names sort in arrival order.
//! - `peak/<crate>-<hash>`, and `peak/<crate>` for any build of it: the largest resident memory of that rustc and
//!   the link it ran, last time it built.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::limits::{self, Limits, Sys, gib};

/// How often a waiting wrapper looks again without being woken: memory can free up outside the ledger.
const RECHECK: Duration = Duration::from_millis(200);
/// A wait longer than this gets its line on stderr.
const LASTING: Duration = Duration::from_secs(1);
/// The longest a rustc waits. Waits end as running rustcs finish, so this is reached only when something is wrong
/// (a stopped process holding a place); then it starts anyway, and says so.
const MAX_WAIT: Duration = Duration::from_secs(3600);
/// The longest a wrapper waits for the ledger's lock, which is held for microseconds.
const LOCK_WAIT: Duration = Duration::from_secs(60);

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

/// Whether a rustc that needs `need` starts now. Always when nothing runs, so a build never stalls, whoever else
/// waits. Else not beside a rustc that runs alone, nor when it must run alone itself; not before rustcs that came
/// first and wait; and only when `need`, plus what the running rustcs still grow to (`need - rss` each), fits in
/// `free`. With `budget` (`BRRRLIFT_MEMORY_BUDGET`), also when the running rustcs and this one fit in it.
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
        Ok(Self { dir: dir.to_owned() })
    }

    /// Takes the ledger's lock, waiting at most `LOCK_WAIT`.
    fn lock(&self) -> Result<File, String> {
        let path = self.dir.join("lock");
        let file =
            OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) => {}
            Err(fs::TryLockError::Error(e)) => return Err(format!("can't lock {}: {e}", path.display())),
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // If the wait below gave up, the send fails and the file, with its lock, is dropped at once.
            let _ = file.lock().map(|()| tx.send(file));
        });
        rx.recv_timeout(LOCK_WAIT).map_err(|_| format!("{} stayed locked for {} s", path.display(), LOCK_WAIT.as_secs()))
    }

    /// What `unit` needed last time, and whether that is a record; the default when there is none. A record that
    /// can't be read is said, and replaced when this build records its own.
    pub(crate) fn estimate(&self, unit: &Unit, say: &mut dyn FnMut(String)) -> (u64, bool) {
        for key in [&unit.key, &unit.name] {
            let path = self.dir.join("peak").join(key);
            match fs::read_to_string(&path) {
                Ok(text) => match text.trim().parse::<u64>() {
                    Ok(peak) if peak > 0 => return (peak, true),
                    _ => say(format!("{} is damaged: {} for now, and rewritten after this build", path.display(), gib(limits::PER_JOB))),
                },
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => say(format!("can't read {}: {e}", path.display())),
            }
        }
        (limits::PER_JOB, false)
    }

    /// Records `peak` as what `unit` needs, for its own build and for any build of the crate. A record within 5% of
    /// it is left as it is. Each file is replaced whole (a rename), so a reader never sees half of one.
    pub(crate) fn record(&self, unit: &Unit, peak: u64) -> Result<(), String> {
        let tmp = self.dir.join("peak").join(format!(".tmp-{}", std::process::id()));
        for key in [&unit.key, &unit.name] {
            let path = self.dir.join("peak").join(key);
            let old = fs::read_to_string(&path).ok().and_then(|t| t.trim().parse::<u64>().ok());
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

    /// Every other live entry; entries left by wrappers that are gone are removed. Call with the lock held.
    fn scan(&self, me: &Path, sys: &Sys) -> Result<Seen, String> {
        let run = self.dir.join("run");
        let mut seen = Seen { others: Vec::new(), damaged: 0 };
        let mut names: Vec<PathBuf> =
            fs::read_dir(&run).map_err(|e| format!("{}: {e}", run.display()))?.filter_map(|e| Some(e.ok()?.path())).collect();
        names.sort();
        let my_name = me.file_name().unwrap_or_default().to_owned();
        for path in names {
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
                seen.others.push(Other { running: true, alone: false, need: limits::PER_JOB, rss: 0, ahead });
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
            if verdict.is_ok() || waited >= MAX_WAIT {
                ticket.write(true).map_err(|e| format!("{}: {e}", ticket.path.display()))?;
                drop(lock);
                if let Err(why) = verdict {
                    say(format!("{} waited {} min ({}): starting it anyway", ticket.name, waited.as_secs() / 60, describe(&why)));
                }
                return Ok(());
            }
            // Wake when a running rustc's wrapper ends: its lock is dropped then.
            for o in fs::read_dir(self.dir.join("run")).into_iter().flatten().filter_map(Result::ok) {
                let path = o.path();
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
                    format!(", {} damaged ledger entries counted at {}", seen.damaged, gib(limits::PER_JOB))
                } else {
                    String::new()
                };
                let why = verdict.map_or_else(|w| describe(&w), |()| String::new());
                say(format!("holding {}: {why}, {running} rustcs running{damaged}", ticket.name));
            }
            let _ = woken.recv_timeout(RECHECK);
        }
    }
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

/// A process's resident memory from `/proc/<pid>/status`; 0 when it can't be read (macOS), which counts its whole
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
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (limits::PER_JOB, false));
        l.record(&u, 3 * GI).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (3 * GI, true));
        // Another build of the same crate starts from it.
        assert_eq!(l.estimate(&Unit { key: "big-ffff".into(), ..u.clone() }, &mut |s| said.push(s)), (3 * GI, true));
        assert_eq!(said, Vec::<String>::new());
        fs::write(l.dir.join("peak").join("big-0123"), "garbage").unwrap();
        fs::write(l.dir.join("peak").join("big"), "").unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (limits::PER_JOB, false));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("damaged"), "{said:?}");
        l.record(&u, GI).unwrap();
        assert_eq!(l.estimate(&u, &mut |s| said.push(s)), (GI, true));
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
        assert_eq!(seen.others, [other(true, limits::PER_JOB, 0, true)]);
    }
}
