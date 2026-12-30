//! Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.
//!
//! The decisions are in `plan.rs`; this file runs rustc, rustup, git, cargo and curl.

mod ledger;
mod limits;
mod patches;
mod plan;

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::{env, fs};

use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};

use crate::ledger::{Ledger, Unit};
use crate::limits::{Limits, Setting, Sys};
use crate::plan::Rustc;

/// Where releases are downloaded from: `<base>/<tag>/<asset>`.
const RELEASES: &str = "https://github.com/tinkworks/brrrlift/releases/download";
/// The rust-lang/rust repository a backend's source is fetched from, at the compiler's own commit.
const RUST_REPO: &str = "https://github.com/rust-lang/rust";
const CG_CLIF: &str = "compiler/rustc_codegen_cranelift";

/// Exit code when there is no backend for this compiler: not installed, or no release has one.
const NO_BACKEND: u8 = 2;
/// Exit code of `brrrlift limits` when a limit couldn't be read.
const UNREAD_LIMIT: u8 = 3;

#[derive(Parser)]
#[command(name = "brrrlift", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Builds the backend from the compiler's own source commit and installs it.
    Build {
        /// The rustup toolchain (default: the one rustup picks here, from rust-toolchain.toml).
        #[arg(long)]
        toolchain: Option<String>,
        /// Also copy it here under its release name, and add its line to SHA256SUMS there.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Downloads the prebuilt backend for a stable toolchain, checks its SHA-256 and installs it.
    Install {
        #[arg(long)]
        toolchain: Option<String>,
        /// The release to install, such as `rustc-1.99.1-2` (default: the newest build for the toolchain).
        #[arg(long)]
        tag: Option<String>,
        /// Where releases are: `<base>/<tag>/<asset>` (default: this repository's GitHub releases).
        #[arg(long, env = "BRRRLIFT_RELEASES", default_value = RELEASES)]
        releases: String,
    },
    /// Prints the installed backend's path. Exits 2 if there is none.
    Path {
        #[arg(long)]
        toolchain: Option<String>,
        /// The installed release to use (default: the newest build installed).
        #[arg(long)]
        tag: Option<String>,
    },
    /// Prints the environment that makes cargo build as `brrrlift cargo` does, as `NAME=value` lines.
    Env {
        #[arg(long)]
        toolchain: Option<String>,
        /// The installed release to use, with --all-cranelift (default: the newest build installed).
        #[arg(long)]
        tag: Option<String>,
        #[command(flatten)]
        mode: ModeArg,
    },
    /// Runs cargo: by default as it is, every crate on LLVM; with --all-cranelift on the backend, in its own target
    /// directory (`target/brrrlift` unless one is set).
    Cargo {
        #[arg(long)]
        toolchain: Option<String>,
        /// The installed release to use, with --all-cranelift (default: the newest build installed).
        #[arg(long)]
        tag: Option<String>,
        #[command(flatten)]
        mode: ModeArg,
        /// cargo's arguments.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<OsString>,
    },
    /// Prints the memory limits read here, where from, the budget they give, and whether rustcs wait for memory. Exits 3
    /// if one couldn't be read.
    Limits,
}

/// Which crates go to Cranelift.
#[derive(clap::Args)]
struct ModeArg {
    /// Every crate on Cranelift, except one whose bitcode LTO reads: the fastest cold build, for builds whose tests are
    /// short or run elsewhere (output in target/brrrlift). Without it, every crate stays on LLVM: no project measured
    /// built and tested faster on Cranelift for sure (docs/ci-jobs.md).
    #[arg(long, env = "BRRRLIFT_ALL_CRANELIFT", value_parser = all_cranelift, action = clap::ArgAction::SetTrue)]
    all_cranelift: bool,
}

impl ModeArg {
    fn get(&self) -> plan::Mode {
        if self.all_cranelift { plan::Mode::AllCranelift } else { plan::Mode::Llvm }
    }
}

/// `BRRRLIFT_ALL_CRANELIFT`'s value, read as the wrapper reads it: empty is off, as a workflow's `${{ ... }}` without a
/// value sets it.
fn all_cranelift(value: &str) -> Result<bool, String> {
    plan::Mode::from_flag(value).map(|m| m == plan::Mode::AllCranelift).ok_or_else(|| "expected 1 or 0".into())
}

/// A failure, and the exit code it ends with.
struct Fail(u8, String);

impl From<String> for Fail {
    fn from(message: String) -> Self {
        Self(1, message)
    }
}

impl From<&str> for Fail {
    fn from(message: &str) -> Self {
        Self(1, message.to_owned())
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().collect();
    // cargo runs `$RUSTC_WRAPPER <rustc> <args>`: brrrlift is that wrapper when `brrrlift cargo` set it up.
    if let (Some(backend), Some(first)) = (env::var_os("BRRRLIFT_BACKEND"), args.get(1))
        && !plan::is_own_argument(first)
    {
        return wrap(Path::new(&backend), &args[1], &args[2..]);
    }
    match run(Cli::parse_from(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail(code, message)) => {
            eprintln!("brrrlift: {message}");
            ExitCode::from(code)
        }
    }
}

fn run(cli: Cli) -> Result<(), Fail> {
    match cli.command {
        Cmd::Build { toolchain, out } => build(toolchain.as_deref(), out.as_deref()),
        Cmd::Install { toolchain, tag, releases } => install(toolchain.as_deref(), tag.as_deref(), &releases),
        Cmd::Path { toolchain, tag } => {
            println!("{}", installed(toolchain.as_deref(), tag.as_deref())?.1.display());
            Ok(())
        }
        Cmd::Env { toolchain, tag, mode } => {
            for (name, value) in mode_env(toolchain.as_deref(), tag.as_deref(), mode.get(), &[])? {
                println!("{name}={}", value.to_string_lossy());
            }
            Ok(())
        }
        Cmd::Cargo { toolchain, tag, mode, args } => {
            let vars = mode_env(toolchain.as_deref(), tag.as_deref(), mode.get(), &args)?;
            if plan::compiles(&args)
                && let Some(dir) = own_target_dir(&vars, &args)
            {
                claim_target_dir(&dir, mode.get(), |part, file| fs::hard_link(part, file))?;
                if mode.get() == plan::Mode::AllCranelift {
                    limit_backends(&dir, &vars, toolchain.as_deref(), &args)?;
                }
            }
            let status = cargo().args(&args).envs(vars).status().map_err(|e| format!("can't run cargo: {e}"))?;
            match status.code() {
                Some(0) => Ok(()),
                code => Err(Fail(code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1), format!("cargo exited with {status}"))),
            }
        }
        Cmd::Limits => {
            let sys = Sys::new();
            let limits = Limits::read(&sys);
            print!("{}", limits.report(&sys));
            if limits.problems.is_empty() {
                Ok(())
            } else {
                Err(Fail(UNREAD_LIMIT, format!("{} of the limits couldn't be read", limits.problems.len())))
            }
        }
    }
}

/// The file in a target directory that lists the backends `brrrlift cargo` built with there, one SHA-256 a line.
const BACKENDS_FILE: &str = "brrrlift-backends";

/// How many backends may build in one target directory: `brrrlift cargo` refuses the next, so what they leave has a limit.
const MOST_BACKENDS: usize = 5;

/// Notes that the backend `id` builds in `dir`, and returns how many have, when it is a new one beside others: cargo
/// gives each one's crates names of their own, so they pile up. One past `MOST_BACKENDS` is counted, not noted: the caller
/// refuses it. Nothing is removed here: cargo holds no lock while it runs the tests it built, so an old backend's programs
/// may be in use.
fn note_backend(dir: &Path, id: &str) -> std::io::Result<Option<usize>> {
    let mut file = fs::OpenOptions::new().read(true).append(true).create(true).open(dir.join(BACKENDS_FILE))?;
    let mut had = String::new();
    file.read_to_string(&mut had)?;
    if had.lines().any(|line| line == id) {
        return Ok(None);
    }
    // Two first builds at once may both have noted the same one.
    let others = had.lines().collect::<BTreeSet<_>>().len();
    if others < MOST_BACKENDS {
        file.write_all(format!("{id}\n").as_bytes())?;
    }
    Ok((others > 0).then_some(others + 1))
}

/// `note_backend` for the backend in `vars`, saying how to remove the old ones' crates, and failing when that many have
/// built there already. A list that can't be read or written is said and stops no build.
fn limit_backends(dir: &Path, vars: &[(&'static str, OsString)], toolchain: Option<&str>, args: &[OsString]) -> Result<(), Fail> {
    let backend = vars.iter().find(|(name, _)| *name == "BRRRLIFT_BACKEND").map_or(Path::new(""), |(_, path)| Path::new(path));
    match note_backend(dir, &backend_id(backend)?) {
        Ok(None) => {}
        Ok(Some(n)) => {
            // Without the tag cargo didn't make the directory, so other files may be in it: cleaning removes those too.
            let tagged = has_cachedir_tag(dir);
            let clean = plan::clean_command(toolchain, args, tagged, plan::Shell::HOST);
            let all = if tagged { "" } else { ", and every other file in that directory (it has no valid CACHEDIR.TAG)" };
            if n > MOST_BACKENDS {
                return Err(format!(
                    "{} may hold the crates of {MOST_BACKENDS} backends, and this one is new there: no more may pile up. \
                     `{clean}` removes them all{all}, when no build or test runs there; or give this \
                     build another target directory",
                    dir.display()
                )
                .into());
            }
            eprintln!(
                "brrrlift: {} may hold the crates of {n} backends: `{clean}` removes them all{all}, \
                 when no build or test runs there (at most {MOST_BACKENDS} may build there)",
                dir.display()
            );
        }
        Err(e) => eprintln!("brrrlift: can't note the backend in {}: {e}", dir.join(BACKENDS_FILE).display()),
    }
    Ok(())
}

/// Runs rustc (or the wrapper that was set before brrrlift's, such as sccache) with the backend. With a ledger
/// (`BRRRLIFT_LEDGER`), a compile first waits until what it needed last time fits in the memory that is free, and one
/// the kernel kills for lack of memory runs once more, alone.
fn wrap(backend: &Path, rustc: &OsString, args: &[OsString]) -> ExitCode {
    let wrapped = match wrap_args(args, backend) {
        Ok(wrapped) => wrapped,
        Err(message) => {
            eprintln!("brrrlift: {message}");
            return ExitCode::FAILURE;
        }
    };
    // Under `cargo clippy` the first argument is clippy-driver, and rustc comes before `-vV`.
    if args.last().is_some_and(|a| a == "-vV") && wrapper_mode() == Ok(plan::Mode::AllCranelift) {
        return version(backend, rustc, args);
    }
    // Only a compile on the backend needs `-Z`; one left on LLVM runs as plain cargo would run it.
    let on_backend = wrapped.len() > args.len();
    let args = wrapped;
    // Through an inner wrapper such as sccache, rustc may run in another process tree: its peak is not measured here.
    let measured = env::var_os("BRRRLIFT_INNER_WRAPPER").is_none_or(|w| w.is_empty());
    let mut command = through_inner_wrapper(rustc);
    // `-Z` needs it, and only rustc gets it: cargo and build scripts still see a stable compiler.
    // No ledger for it: a rustc that a proc macro starts would wait for the one it runs inside, and that one for it.
    command.args(&args).env_remove("BRRRLIFT_LEDGER");
    if on_backend {
        command.env("RUSTC_BOOTSTRAP", "1");
    }
    let sys = Sys::new();
    let unit = Unit::from_args(&args);
    // The switch is read here too: `brrrlift env` may have been run before it was set.
    let ledger = env::var_os("BRRRLIFT_LEDGER").filter(|l| !l.is_empty() && Setting::read().waits(&sys));
    let ledger = match (&unit, ledger) {
        (Some(unit), Some(dir)) => {
            Ledger::open(Path::new(&dir)).map_err(|e| say(&sys, &format!("{e}: {} runs without waiting for memory", unit.name))).ok()
        }
        _ => None,
    };
    let (Some(unit), Some(ledger)) = (unit, ledger) else {
        return exit_code(run_rustc(&mut command, rustc, None).0);
    };
    let mut tell = |line: String| say(&sys, &line);
    let (need, _) = ledger.estimate(&unit, &mut tell);
    let mut ticket = match ledger.admit(&unit, need, false, &sys, &mut tell) {
        Ok(t) => t,
        Err(e) => {
            tell(format!("{e}: {} runs without waiting for memory", unit.name));
            return exit_code(run_rustc(&mut command, rustc, None).0);
        }
    };
    let oom_file = limits::oom_file(&sys);
    let oom_kills = || oom_file.as_deref().and_then(|f| limits::oom_kills(&sys, f));
    let before = oom_kills();
    let (mut status, mut passing) = run_rustc(&mut command, rustc, Some((&mut ticket, &ledger)));
    if killed_for_memory(status, before, oom_kills()) {
        let budget = Limits::read(&sys).budget().unwrap_or(need).max(need);
        // Unmeasured, it would never be replaced by a real peak, and the crate would run alone from then on.
        if measured && let Err(e) = ledger.record(&unit, budget) {
            tell(format!("can't record {}'s estimate: {e}", unit.name));
        }
        tell(format!("{} was killed for lack of memory: running it again, alone", unit.name));
        if let Err(e) = ledger.readmit_alone(&mut ticket, budget, &sys, &mut tell) {
            tell(format!("{e}: {} can't run alone, so it isn't run again", unit.name));
            ticket.finish();
            return exit_code(status);
        }
        let before = oom_kills();
        // cargo may have read the first run's metadata notice already, and panics at a second: `pass_on` leaves it out.
        command.stderr(Stdio::piped());
        (status, passing) = run_rustc(&mut command, rustc, Some((&mut ticket, &ledger)));
        if killed_for_memory(status, before, oom_kills()) {
            tell(format!("{} was killed for lack of memory again, running alone", unit.name));
        }
    }
    if measured
        && matches!(status, Ok(s) if s.success())
        && let Some(peak) = children_peak()
        && let Err(e) = ledger.record(&unit, peak)
    {
        tell(format!("can't record {}'s peak memory: {e}", unit.name));
    }
    ticket.finish();
    // Only now, with its place given up: a process that rustc left behind can hold its stderr open for as long as it runs.
    // cargo waits for that too, with or without brrrlift.
    if let Some(passing) = passing {
        let _ = passing.join();
    }
    exit_code(status)
}

/// Answers cargo's `rustc -vV` with rustc's own lines and one that names the backend by its bytes. cargo hashes all of it
/// into every crate's fingerprint, and for a stable rustc into the crate's `-C metadata` and file names too, so another
/// backend compiles every crate again, away from the old one's incremental files. Without a backend to read it fails.
fn version(backend: &Path, rustc: &OsString, args: &[OsString]) -> ExitCode {
    let mut command = through_inner_wrapper(rustc);
    let out = match command.args(args).stderr(Stdio::inherit()).output() {
        Ok(out) => out,
        Err(e) => {
            eprintln!("brrrlift: can't run {}: {e}", rustc.to_string_lossy());
            return ExitCode::FAILURE;
        }
    };
    if !out.status.success() {
        return exit_code(Ok(out.status));
    }
    let said = backend_id(backend).and_then(|id| {
        let text = [out.stdout.trim_ascii_end(), format!("\nbrrrlift-backend: {id}\n").as_bytes()].concat();
        std::io::stdout().write_all(&text).map_err(|e| format!("can't write rustc's version: {e}"))
    });
    match said {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("brrrlift: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The SHA-256 of the backend's file: the same bytes installed again are the same backend.
fn backend_id(backend: &Path) -> Result<String, String> {
    fs::read(backend).map(|bytes| sha256(&bytes)).map_err(|e| format!("can't read the backend {}: {e}", backend.display()))
}

/// `rustc`, run by the wrapper that was set before brrrlift's, if any.
fn through_inner_wrapper(rustc: &OsString) -> Command {
    match env::var_os("BRRRLIFT_INNER_WRAPPER").filter(|w| !w.is_empty()) {
        Some(inner) => {
            let mut c = Command::new(inner);
            c.arg(rustc);
            c
        }
        None => Command::new(rustc),
    }
}

/// Starts `command` and waits for it; the ticket, if any, notes its PID while it runs. When its stderr is piped, also the
/// thread that passes it on, which ends when nobody holds that stderr open any more.
fn run_rustc(
    command: &mut Command,
    rustc: &OsString,
    ticket: Option<(&mut ledger::Ticket, &Ledger)>,
) -> (Result<ExitStatus, ()>, Option<JoinHandle<()>>) {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("brrrlift: can't run {}: {e}", rustc.to_string_lossy());
            return (Err(()), None);
        }
    };
    if let Some((ticket, ledger)) = ticket {
        ticket.started(ledger, child.id());
    }
    let passing = child.stderr.take().map(|stderr| thread::spawn(move || pass_on(stderr, std::io::stderr())));
    let status = child.wait().map_err(|e| eprintln!("brrrlift: can't wait for {}: {e}", rustc.to_string_lossy()));
    (status, passing)
}

/// More than a metadata notice takes: the longest path Linux allows, 4096 bytes, each written as up to 6 in JSON.
const LONGEST_NOTICE: u64 = 64 << 10;

/// Passes on a second run's stderr without rustc's notice that the crate's metadata is written. cargo starts the crates
/// that wait for it at the first notice and panics at another; a crate without one counts as written when its rustc ends,
/// so nothing is lost when the first run was killed before it. Line by line, a longer one than `LONGEST_NOTICE` in parts.
fn pass_on(from: impl Read, mut to: impl Write) {
    let (mut from, mut part, mut starts_line) = (BufReader::new(from), Vec::new(), true);
    loop {
        part.clear();
        let more = from.by_ref().take(LONGEST_NOTICE).read_until(b'\n', &mut part).is_ok_and(|n| n > 0);
        // When nobody reads it any more, it is still read here: rustc would stop at a full pipe.
        if !(starts_line && is_metadata_notice(&part)) {
            let _ = to.write_all(&part);
        }
        if !more {
            return;
        }
        starts_line = part.ends_with(b"\n");
    }
}

/// `plan::wrap_args` in the wrapper's mode, reading `@file` arguments.
fn wrap_args(args: &[OsString], backend: &Path) -> Result<Vec<OsString>, String> {
    Ok(plan::wrap_args(args, backend, wrapper_mode()?, |path| fs::read_to_string(path).ok()))
}

/// The mode `brrrlift cargo` passes to the wrapper in `BRRRLIFT_ALL_CRANELIFT`. Unset, every crate goes to Cranelift:
/// that is what an older `brrrlift env`'s output, which lacks it, asked for.
fn wrapper_mode() -> Result<plan::Mode, String> {
    match env::var_os("BRRRLIFT_ALL_CRANELIFT") {
        None => Ok(plan::Mode::AllCranelift),
        Some(value) => {
            value.to_str().and_then(plan::Mode::from_flag).ok_or_else(|| format!("BRRRLIFT_ALL_CRANELIFT is {}: 1 or 0", value.display()))
        }
    }
}

/// What says on stderr that the default left every crate on LLVM, and why.
const ON_LLVM: &str = "brrrlift: every crate on LLVM, as plain cargo builds it: no project measured built and tested faster \
                       on Cranelift for sure, and one took up to 84% longer (docs/ci-jobs.md). --all-cranelift for the fastest \
                       cold build";

/// The environment `brrrlift cargo` runs cargo with in `mode`; by default it says on stderr that every crate stays on
/// LLVM, and refuses a `--tag`, which would pick a backend that nothing uses.
fn mode_env(
    toolchain: Option<&str>,
    tag: Option<&str>,
    mode: plan::Mode,
    args: &[OsString],
) -> Result<Vec<(&'static str, OsString)>, Fail> {
    if mode == plan::Mode::Llvm {
        if let Some(tag) = tag {
            return Err(format!("--tag {tag} names a backend, and every crate stays on LLVM without --all-cranelift: add it").into());
        }
        eprintln!("{ON_LLVM}");
    }
    cargo_env(toolchain, tag, mode, args)
}

/// The cargo to run: `$CARGO`, else the one on the path.
fn cargo() -> Command {
    Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

/// The target and build directories cargo would use for `args`, as `cargo metadata` names them; `target` and `build`
/// stand in for `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` when given. A cargo older than build directories names
/// none. `None` when cargo can't say: no workspace here, or an argument it doesn't take (cargo then says so itself).
fn cargo_dirs(
    args: &[OsString],
    toolchain: Option<&str>,
    target: Option<&OsString>,
    build: Option<&OsString>,
) -> Option<(PathBuf, Option<PathBuf>)> {
    let mut command = cargo();
    command.args(plan::metadata_args(args)).stdin(Stdio::null()).stderr(Stdio::null());
    command.envs(toolchain.map(|t| ("RUSTUP_TOOLCHAIN", t)));
    command.envs(target.map(|t| ("CARGO_TARGET_DIR", t))).envs(build.map(|b| ("CARGO_BUILD_BUILD_DIR", b)));
    let out = command.output().ok().filter(|o| o.status.success())?;
    let json = String::from_utf8(out.stdout).ok()?;
    let dir = |key| plan::top_level_string(&json, key).map(PathBuf::from);
    Some((dir("target_directory")?, dir("build_directory")))
}

/// The name of the file in a target directory that says which mode built it.
const MODE_FILE: &str = "brrrlift-mode";

/// The target directory that is brrrlift's or the caller's own: `--target-dir`, else `CARGO_TARGET_DIR` as brrrlift sets
/// it, else as it is set outside. `None` for cargo's config or its default, which are left alone, and for an empty one,
/// which cargo refuses.
fn own_target_dir(vars: &[(&'static str, OsString)], args: &[OsString]) -> Option<PathBuf> {
    let set = || vars.iter().find(|(name, _)| *name == "CARGO_TARGET_DIR").map(|(_, dir)| dir.clone());
    let dir = plan::target_dir_flag(args).or_else(set).or_else(|| env::var_os("CARGO_TARGET_DIR"))?;
    (!dir.is_empty()).then(|| dir.into())
}

/// Marks the target directory `dir` with the mode, or fails if another mode built there: one build's crates
/// and programs would replace or pile up beside the other's. `link` is `fs::hard_link`, which not every file system has.
fn claim_target_dir(dir: &Path, mode: plan::Mode, link: impl Fn(&Path, &Path) -> std::io::Result<()>) -> Result<(), Fail> {
    if new_target_dir(dir, mode) {
        return Ok(());
    }
    let file = dir.join(MODE_FILE);
    match fs::read_to_string(&file) {
        Ok(had) if had.trim() == mode.name() => return Ok(()),
        Ok(had) if had.trim().is_empty() => {
            return Err(format!("{} is empty: remove it, or give this build another target directory", file.display()).into());
        }
        Ok(had) => {
            return Err(format!(
                "{} holds a build in mode {}, not {}: give each mode its own target directory, or `cargo clean` it",
                dir.display(),
                had.trim(),
                mode.name()
            )
            .into());
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", file.display()).into()),
        Err(_) => {}
    }
    // Written whole beside it, then linked into place: a stop halfway leaves no file that names a mode, and of two
    // runs at once in different modes, one gets the directory and the other fails above.
    fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let part = dir.join(format!("{MODE_FILE}.{}", std::process::id()));
    let text = format!("{}\n", mode.name());
    fs::write(&part, &text).map_err(|e| format!("{}: {e}", part.display()))?;
    let linked = link(&part, &file);
    let _ = fs::remove_file(&part);
    let exists = |e: &std::io::Error| e.kind() == std::io::ErrorKind::AlreadyExists;
    let marked = match linked {
        Err(e) if !exists(&e) => {
            // No hard links here (exFAT): only the first run creates the file. A stop before it is written leaves it empty,
            // which is refused above.
            fs::OpenOptions::new().write(true).create_new(true).open(&file).and_then(|mut f| f.write_all(text.as_bytes()))
        }
        linked => linked,
    };
    match marked {
        Ok(()) => Ok(()),
        Err(e) if exists(&e) => claim_target_dir(dir, mode, link),
        Err(e) => Err(format!("{}: {e}", file.display()).into()),
    }
}

/// A `CACHEDIR.TAG` (<https://bford.info/cachedir/>), known by its first line: `cargo clean --target-dir` deletes no directory
/// without one, and backup tools skip one that has it.
const CACHEDIR_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# Created by brrrlift, for cargo's target directory.\n";

/// Whether `dir` has a `CACHEDIR.TAG` that cargo takes for one: a regular file, not a symlink to one, that starts
/// with its signature, the first line.
fn has_cachedir_tag(dir: &Path) -> bool {
    let signature = CACHEDIR_TAG.lines().next().unwrap_or_default();
    let tag = dir.join("CACHEDIR.TAG");
    fs::symlink_metadata(&tag).is_ok_and(|m| m.is_file()) && fs::read(&tag).is_ok_and(|tag| tag.starts_with(signature.as_bytes()))
}

/// The property list "com.apple.backupd", in hex: the value of the attribute that keeps a folder out of Time Machine.
const BACKUP_EXCLUDED: &str = "62706c6973743030\
                               5f1011636f6d2e6170706c652e6261636b757064\
                               08000000000000010100000000000000010000000000000000000000000000001c";

/// Makes `dir`, if there is none yet, as cargo makes a target directory (which it tags only when it makes it itself) and
/// marked with the mode. Made beside its place and renamed, so it only ever appears whole. False when it is there
/// already, or can't be made this way: the caller then marks it, or says what is wrong.
fn new_target_dir(dir: &Path, mode: plan::Mode) -> bool {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else { return false };
    if fs::symlink_metadata(dir).is_ok() {
        return false;
    }
    let mut scratch = OsString::from(".");
    scratch.push(name);
    scratch.push(format!(".{}", std::process::id()));
    let scratch = parent.join(scratch);
    // One left by a run that was killed and had this PID.
    let _ = fs::remove_dir_all(&scratch);
    let filled = fs::create_dir_all(parent)
        .and_then(|()| fs::create_dir(&scratch))
        .and_then(|()| fs::write(scratch.join("CACHEDIR.TAG"), CACHEDIR_TAG))
        .and_then(|()| fs::write(scratch.join(MODE_FILE), format!("{}\n", mode.name())));
    if filled.is_ok() && cfg!(target_os = "macos") {
        // As cargo does, without failing over it: Time Machine doesn't read the tag. Not with `tmutil addexclusion`, which
        // writes the same attribute but took 11 s on a Mac (2026-12-22).
        let exclude = ["-wx", "com.apple.metadata:com_apple_backup_excludeItem", BACKUP_EXCLUDED];
        let _ = Command::new("/usr/bin/xattr").args(exclude).arg(&scratch).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let placed = filled.is_ok() && fs::rename(&scratch, dir).is_ok();
    if !placed {
        let _ = fs::remove_dir_all(&scratch);
    }
    placed
}

/// Whether cargo takes this line for the notice: a JSON object whose `artifact` ends in `.rmeta`, whatever `emit` says.
/// Before Rust 1.73 it had no `$message_type`. A quote inside a path is written `\"`, so `.rmeta"` is the path's end.
fn is_metadata_notice(line: &[u8]) -> bool {
    let artifact = [&b"{\"$message_type\":\"artifact\""[..], b"{\"artifact\":\""].iter().any(|start| line.starts_with(start));
    artifact && line.trim_ascii_end().ends_with(b"}") && line.windows(7).any(|w| w == b".rmeta\"")
}

/// rustc's exit code; 128 plus the signal that killed it, as a shell says it.
fn exit_code(status: Result<ExitStatus, ()>) -> ExitCode {
    let Ok(status) = status else { return ExitCode::FAILURE };
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return ExitCode::from(u8::try_from(128 + signal).unwrap_or(1));
    }
    ExitCode::from(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

/// Whether the kernel killed it for lack of memory: SIGKILL, and the cgroup's `oom_kill` count went up meanwhile.
/// Without a count to read (no memory cgroup, or not Linux) a kill is never taken for one.
fn killed_for_memory(status: Result<ExitStatus, ()>, before: Option<u64>, after: Option<u64>) -> bool {
    #[cfg(unix)]
    let sigkill = matches!(status, Ok(s) if std::os::unix::process::ExitStatusExt::signal(&s) == Some(9));
    #[cfg(not(unix))]
    let sigkill = {
        let _ = status;
        false
    };
    sigkill && matches!((before, after), (Some(b), Some(a)) if a > b)
}

/// The largest resident memory of a child this process waited for, and of the children they waited for: the
/// rustc, and the linker it ran.
#[cfg(unix)]
fn children_peak() -> Option<u64> {
    let max = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_CHILDREN).ok()?.max_rss();
    let max = u64::try_from(max).ok().filter(|m| *m > 0)?;
    // Bytes on macOS, KiB elsewhere.
    Some(if cfg!(target_os = "macos") { max } else { max * 1024 })
}

#[cfg(not(unix))]
fn children_peak() -> Option<u64> {
    None
}

/// A line for the user, `brrrlift: <line>`. cargo stores a rustc's stderr and replays it every time the crate is
/// fresh, so on Linux the line goes to cargo's own stderr when that is a terminal or a pipe; else (macOS, or cargo's
/// stderr is a file) through cargo, which shows it and replays it.
fn say(sys: &Sys, line: &str) {
    let line = format!("brrrlift: {line}\n");
    #[cfg(not(unix))]
    let _ = sys;
    #[cfg(unix)]
    if sys.linux() {
        use std::io::IsTerminal as _;
        use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _};
        let cargo_stderr = sys.path(Path::new(&format!("/proc/{}/fd/2", std::os::unix::process::parent_id())));
        let usable = fs::metadata(&cargo_stderr).is_ok_and(|m| m.file_type().is_fifo() || m.file_type().is_char_device());
        // Non-blocking: a pipe whose reader is gone fails to open at once rather than waiting for one.
        let open = fs::OpenOptions::new().append(true).custom_flags(nix::libc::O_NONBLOCK).open(&cargo_stderr);
        if usable && let Ok(mut f) = open {
            // Over cargo's progress bar, on a terminal.
            let clear = if f.is_terminal() { "\r\x1b[K" } else { "" };
            if f.write_all(format!("{clear}{line}").as_bytes()).is_ok() {
                return;
            }
        }
    }
    eprint!("{line}");
}

/// The wrapper to run inside brrrlift: the `RUSTC_WRAPPER` that is set. When that is brrrlift itself (inside
/// `brrrlift env`'s environment, or a test that `brrrlift cargo` runs), the one inside it: brrrlift as its own inner
/// wrapper would start itself without end.
fn inner_wrapper(me: &Path) -> OsString {
    let is_brrrlift = |w: &OsString| {
        let w = Path::new(w);
        w.file_stem() == Some("brrrlift".as_ref()) || (w.file_name().is_some() && w.file_name() == me.file_name())
    };
    ["RUSTC_WRAPPER", "BRRRLIFT_INNER_WRAPPER"]
        .into_iter()
        .map(|name| env::var_os(name).unwrap_or_default())
        .find(|w| !is_brrrlift(w))
        .unwrap_or_default()
}

/// The environment `brrrlift cargo` runs cargo with `args` with. Not cargo's job count: its default follows a container's
/// CPU quota, and memory is what the waits are for. brrrlift is the wrapper in both modes, for the waits; by default it
/// adds nothing to rustc's command line, needs no backend (`BRRRLIFT_BACKEND` is empty) and leaves cargo its own target
/// directory, as plain cargo would build there.
fn cargo_env(
    toolchain: Option<&str>,
    tag: Option<&str>,
    mode: plan::Mode,
    args: &[OsString],
) -> Result<Vec<(&'static str, OsString)>, Fail> {
    let (stable, backend) = match mode {
        plan::Mode::Llvm => (true, OsString::new()),
        plan::Mode::AllCranelift => {
            let (rustc, path) = installed(toolchain, tag)?;
            (rustc.is_stable(), path.into_os_string())
        }
    };
    let me = env::current_exe().map_err(|e| format!("can't find brrrlift's own path: {e}"))?;
    let mut vars = vec![
        ("BRRRLIFT_BACKEND", backend),
        ("BRRRLIFT_ALL_CRANELIFT", OsString::from(if mode == plan::Mode::AllCranelift { "1" } else { "0" })),
        ("BRRRLIFT_INNER_WRAPPER", inner_wrapper(&me)),
        ("RUSTC_WRAPPER", me.into_os_string()),
    ];
    if mode == plan::Mode::AllCranelift {
        // cargo keeps what `rustc -vV` said for as long as rustc and the wrapper are the same files; the backend, which
        // the wrapper names there (`version`), is neither.
        vars.push(("CARGO_CACHE_RUSTC_INFO", OsString::from("0")));
        if !stable {
            // A nightly cargo leaves `-vV` out of `-C metadata` otherwise, and rustc would take the old backend's incremental
            // files where the new backend has the same path.
            vars.push(("CARGO_UNSTABLE_SEPARATE_NIGHTLIES", OsString::from("true")));
        }
    }
    // An LLVM build and a Cranelift build never share a target directory: switching would rebuild everything.
    if mode == plan::Mode::AllCranelift && env::var_os("CARGO_TARGET_DIR").is_none() {
        vars.push(("CARGO_TARGET_DIR", OsString::from("target/brrrlift")));
    }
    let own = own_target_dir(&vars, args);
    // For `cargo clean` too: it empties the build directory as well, and the configured one is the LLVM build's.
    if mode == plan::Mode::AllCranelift
        && let Some(dir) = &own
        && let Some(build) = build_dir(args, toolchain, dir.as_os_str().to_owned())?
    {
        vars.push(("CARGO_BUILD_BUILD_DIR", build));
    }
    let (sys, setting) = (Sys::new(), Setting::read());
    if setting != Setting::Off {
        for p in Limits::read(&sys).problems {
            eprintln!("brrrlift: {p}");
        }
    }
    let ledger = if setting.waits(&sys) && plan::compiles(args) {
        let target = own.or_else(|| Some(cargo_dirs(args, toolchain, None, None)?.0));
        match target {
            Some(target) => {
                let cwd = env::current_dir().map_err(|e| format!("can't read the current directory: {e}"))?;
                cwd.join(target).join(".brrrlift-ledger").into_os_string()
            }
            // No workspace here (`cargo install`): no target directory to keep it in.
            None => home()?.join("ledger").into_os_string(),
        }
    } else {
        // Empty, so one set outside doesn't count: rustcs start as cargo starts them.
        OsString::new()
    };
    vars.push(("BRRRLIFT_LEDGER", ledger));
    if let Some(t) = toolchain {
        vars.push(("RUSTUP_TOOLCHAIN", t.into()));
    }
    Ok(vars)
}

/// `CARGO_BUILD_BUILD_DIR` for `--all-cranelift`: `target` where cargo's config names a build directory, which holds
/// the compiled crates and which the LLVM build uses too; `None` where it names none. It is left out then because a build
/// script that runs cargo with a target directory of its own would inherit it, and wait for the build it is part of.
fn build_dir(args: &[OsString], toolchain: Option<&str>, target: OsString) -> Result<Option<OsString>, Fail> {
    let build = match cargo_dirs(args, toolchain, Some(&target), None) {
        Some((dir, Some(build))) if build != dir => build,
        Some(_) => return Ok(None),
        // `brrrlift env` outside a workspace: the build may be in any, so only a build directory set here is known.
        None if args.is_empty() && env::var_os("CARGO_BUILD_BUILD_DIR").is_none() => {
            eprintln!(
                "brrrlift: no workspace here, so a build directory in the config of the one you build (build.build-dir) isn't \
                 seen, and both modes would share it: run `brrrlift env` in the workspace"
            );
            return Ok(None);
        }
        // cargo can't say: never share one.
        None => return Ok(Some(target)),
    };
    // `--config` on the command line wins over the variable.
    match cargo_dirs(args, toolchain, Some(&target), Some(&target)) {
        Some((dir, Some(now))) if now != dir && now == build => Err(format!(
            "--config sets the build directory {}, which an LLVM build may share: leave it out with --all-cranelift",
            build.display()
        )
        .into()),
        _ => Ok(Some(target)),
    }
}

/// The compiler `toolchain` names, or the one rustup (or `$RUSTC`) picks in this directory.
fn probe(toolchain: Option<&str>) -> Result<Rustc, Fail> {
    let mut command = match toolchain {
        Some(t) => {
            let mut c = Command::new("rustup");
            c.args(["run", t, "rustc"]);
            c
        }
        None => Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())),
    };
    let out = command.arg("-vV").output().map_err(|e| format!("can't run rustc -vV: {e}"))?;
    if !out.status.success() {
        return Err(format!("rustc -vV failed: {}", String::from_utf8_lossy(&out.stderr).trim()).into());
    }
    Ok(Rustc::parse(&String::from_utf8_lossy(&out.stdout))?)
}

/// `$BRRRLIFT_HOME`, else `$XDG_CACHE_HOME/brrrlift`, else `~/.cache/brrrlift`.
fn home() -> Result<PathBuf, Fail> {
    if let Some(h) = env::var_os("BRRRLIFT_HOME") {
        return Ok(h.into());
    }
    if let Some(c) = env::var_os("XDG_CACHE_HOME") {
        return Ok(Path::new(&c).join("brrrlift"));
    }
    let user = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).ok_or("no HOME: set BRRRLIFT_HOME")?;
    Ok(Path::new(&user).join(".cache").join("brrrlift"))
}

/// The compiler, and its installed backend: the release `tag` names, else the newest build installed, else the one
/// `brrrlift build` made here; exit 2 when it has none.
fn installed(toolchain: Option<&str>, tag: Option<&str>) -> Result<(Rustc, PathBuf), Fail> {
    let rustc = probe(toolchain)?;
    let home = home()?;
    let path = match tag {
        Some(tag) => {
            check_tag(&rustc, tag)?;
            rustc.build_path(&home, tag)
        }
        None => newest_installed(&rustc, &home).unwrap_or_else(|| rustc.backend_path(&home)),
    };
    if !path.is_file() {
        let how = if rustc.is_stable() { "`brrrlift install` or `brrrlift build`" } else { "`brrrlift build`" };
        let which = tag.map_or_else(String::new, |t| format!(" from {t}"));
        return Err(Fail(NO_BACKEND, format!("no backend{which} for rustc {} ({}): run {how}", rustc.release, rustc.host)));
    }
    Ok((rustc, path))
}

/// `tag` must be a release of this compiler's backends.
fn check_tag(rustc: &Rustc, tag: &str) -> Result<(), Fail> {
    if rustc.tag_build(tag).is_none() {
        let shape = rustc.build_tag(2).map_or_else(|| "a stable release".into(), |t| format!("{} or {t}", t.trim_end_matches("-2")));
        return Err(format!("{tag} is not a release of rustc {}'s backend: expected {shape}, ...", rustc.release).into());
    }
    Ok(())
}

/// The installed backend of the highest build of `rustc`, if any release was installed.
fn newest_installed(rustc: &Rustc, home: &Path) -> Option<PathBuf> {
    let dir = rustc.backend_path(home).parent()?.to_owned();
    fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let build = rustc.tag_build(&name)?;
            let path = rustc.build_path(home, &name);
            path.is_file().then_some((build, path))
        })
        .max()
        .map(|(_, path)| path)
}

fn install(toolchain: Option<&str>, tag: Option<&str>, releases: &str) -> Result<(), Fail> {
    let rustc = probe(toolchain)?;
    if rustc.release_tag().is_none() {
        return Err(Fail(
            NO_BACKEND,
            format!("rustc {} is not a stable release, so no release has its backend: run `brrrlift build`", rustc.release),
        ));
    }
    let home = home()?;
    let base = releases.trim_end_matches('/');
    let tag = match tag {
        Some(tag) => {
            check_tag(&rustc, tag)?;
            tag.to_owned()
        }
        None => newest_published(&rustc, base, &home)?,
    };
    let dest = rustc.build_path(&home, &tag);
    let dir = dest.parent().ok_or("backend path has no parent")?;
    fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let asset = rustc.asset_name();
    let sums = fetch_opt(&format!("{base}/{tag}/SHA256SUMS"), &dir.join("SHA256SUMS.part"))?
        .ok_or_else(|| Fail(NO_BACKEND, format!("no release {tag} with a backend for {}", rustc.host)))?;
    let sums = String::from_utf8_lossy(&sums).into_owned();
    let want = plan::sum_for(&sums, &asset).ok_or_else(|| Fail(NO_BACKEND, format!("release {tag} has no {asset}")))?;
    let part = dir.join(format!("{asset}.part"));
    let bytes = fetch(&format!("{base}/{tag}/{asset}"), &part)?;
    let got = sha256(&bytes);
    if got != want {
        let _ = fs::remove_file(&part);
        return Err(format!("{asset}: SHA-256 is {got}, SHA256SUMS says {want}").into());
    }
    fs::rename(&part, &dest).map_err(|e| format!("can't install {}: {e}", dest.display()))?;
    println!("{}", dest.display());
    Ok(())
}

/// The tag of the newest published build for `rustc`: releases are published in order, each one's `SHA256SUMS` only
/// there once all its files are (a release starts as a draft), so a build exists when its `SHA256SUMS` does.
fn newest_published(rustc: &Rustc, base: &str, home: &Path) -> Result<String, Fail> {
    let scratch = home.join(format!("probe-{}", std::process::id()));
    fs::create_dir_all(&scratch).map_err(|e| format!("can't create {}: {e}", scratch.display()))?;
    let part = scratch.join("SHA256SUMS");
    let newest = plan::newest_build(|n| {
        let tag = rustc.build_tag(n).unwrap_or_default();
        exists(&format!("{base}/{tag}/SHA256SUMS"), &part)
    });
    let _ = fs::remove_dir_all(&scratch);
    let tag = newest?.and_then(|n| rustc.build_tag(n));
    tag.ok_or_else(|| Fail(NO_BACKEND, format!("no release has a backend for rustc {} ({})", rustc.release, rustc.host)))
}

/// Whether `url` exists: a 404 (or a missing `file://`) is `Ok(false)`, and says nothing. Any other failure, such as a
/// 503, is an error, so an outage never passes for "that build isn't there" and installs an older one.
fn exists(url: &str, part: &Path) -> Result<bool, String> {
    let found = get(url, part)?;
    let _ = fs::remove_file(part);
    Ok(found)
}

/// Downloads `url` to `part` with curl; `Ok(false)` for a 404, and `part` is left for the caller when found. A server
/// that goes quiet fails after the connect timeout or 30 seconds under 1 kB/s, rather than hanging.
fn get(url: &str, part: &Path) -> Result<bool, String> {
    let out = Command::new("curl")
        .args(["-sL", "--retry", "3", "--connect-timeout", "10", "--speed-limit", "1000", "--speed-time", "30", "-o"])
        .arg(part)
        .args(["-w", "%{http_code}"])
        .arg(url)
        .output()
        .map_err(|e| format!("can't run curl: {e}"))?;
    let code = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let found = match (out.status.code(), code.as_str()) {
        (Some(0), "404") | (Some(37), _) => Ok(false),
        // 000 is what curl reports for a `file://` it read.
        (Some(0), c) if c == "000" || c.starts_with('2') => Ok(true),
        (Some(0), c) => Err(format!("{url}: HTTP {c}")),
        (status, _) => Err(format!("{url}: curl {status:?}: {}", String::from_utf8_lossy(&out.stderr).trim())),
    };
    if found != Ok(true) {
        let _ = fs::remove_file(part);
    }
    found
}

/// Downloads `url` to `part` and returns its bytes, `None` for a 404; `part` is left for the caller to rename.
fn fetch_opt(url: &str, part: &Path) -> Result<Option<Vec<u8>>, String> {
    if !get(url, part)? {
        return Ok(None);
    }
    let bytes = fs::read(part).map_err(|e| format!("{}: {e}", part.display()))?;
    if part.file_name().is_some_and(|n| n == "SHA256SUMS.part") {
        let _ = fs::remove_file(part);
    }
    Ok(Some(bytes))
}

fn fetch(url: &str, part: &Path) -> Result<Vec<u8>, String> {
    fetch_opt(url, part)?.ok_or_else(|| format!("{url}: not found"))
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn build(toolchain: Option<&str>, out: Option<&Path>) -> Result<(), Fail> {
    let rustc = probe(toolchain)?;
    let toolchain = match toolchain {
        Some(t) => t.to_owned(),
        None => active_toolchain()?,
    };
    let home = home()?;
    // rustc-dev to link against rustc_driver, llvm-tools for the libLLVM it links.
    step("rustup", Command::new("rustup").args(["component", "add", "rustc-dev", "llvm-tools", "--toolchain", &toolchain]))?;

    let patches = patch_list()?;
    let key = format!("{}-{}", rustc.commit, patches::hash_of(&patches));
    let src = patched_source(&home.join("src"), &key, &rustc.commit, &patches)?;

    // cg_clif's own rust-toolchain.toml names a nightly; the toolchain asked for wins. Which of its features are on is
    // `plan::features`. One target directory per source, so two builds at once of different patches never take each
    // other's backend.
    let target = home.join("target").join(&key);
    let mut cargo = Command::new("cargo");
    cargo.args(["build", "--release", "--locked", "--features", plan::features(&rustc.host)]);
    step(
        "cargo build",
        cargo
            .arg("--manifest-path")
            .arg(src.join(CG_CLIF).join("Cargo.toml"))
            .env("RUSTUP_TOOLCHAIN", &toolchain)
            .env("RUSTC_BOOTSTRAP", "1")
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTFLAGS"),
    )?;
    let built = target.join("release").join(plan::dylib_name(&rustc.host));

    // It must compile and run a program before it is installed.
    let smoke = target.join(format!("smoke-{}", std::process::id()));
    fs::create_dir_all(&smoke).map_err(|e| format!("{}: {e}", smoke.display()))?;
    let hello = smoke.join("hello.rs");
    fs::write(&hello, plan::smoke_program(plan::unwinds(&rustc.host))).map_err(|e| format!("{}: {e}", hello.display()))?;
    let exe = smoke.join(if rustc.host.contains("-windows") { "hello.exe" } else { "hello" });
    let mut flag = OsString::from("-Zcodegen-backend=");
    flag.push(&built);
    step(
        "smoke compile",
        Command::new("rustc").arg(flag).arg(&hello).arg("-o").arg(&exe).env("RUSTUP_TOOLCHAIN", &toolchain).env("RUSTC_BOOTSTRAP", "1"),
    )?;
    let ran = Command::new(&exe).output().map_err(|e| format!("can't run the smoke program: {e}"));
    let _ = fs::remove_dir_all(&smoke);
    let ran = ran?;
    if String::from_utf8_lossy(&ran.stdout).trim() != plan::SMOKE_OUTPUT {
        return Err(format!("the smoke program printed {:?}", String::from_utf8_lossy(&ran.stdout)).into());
    }

    let dest = rustc.backend_path(&home);
    let dir = dest.parent().ok_or("backend path has no parent")?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Copied beside it, then renamed over it: a stop halfway never leaves a backend that is only part of one.
    let part = dir.join(format!(".{}.{}", plan::dylib_name(&rustc.host), std::process::id()));
    let copied = fs::copy(&built, &part).and_then(|_| fs::rename(&part, &dest));
    if let Err(e) = copied {
        let _ = fs::remove_file(&part);
        return Err(format!("can't install {}: {e}", dest.display()).into());
    }
    if let Some(out) = out {
        let bytes = fs::read(&built).map_err(|e| format!("{}: {e}", built.display()))?;
        fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
        let asset = rustc.asset_name();
        fs::write(out.join(&asset), &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
        let sums = out.join("SHA256SUMS");
        let text = fs::read_to_string(&sums).unwrap_or_default();
        let mut lines: Vec<String> = text.lines().filter(|l| !l.ends_with(&format!(" {asset}"))).map(str::to_owned).collect();
        lines.push(format!("{}  {asset}", sha256(&bytes)));
        lines.sort_by(|a, b| a.get(66..).cmp(&b.get(66..)));
        fs::write(&sums, lines.join("\n") + "\n").map_err(|e| format!("{}: {e}", sums.display()))?;
    }
    println!("{}", dest.display());
    Ok(())
}

/// `cg_clif`'s source at `commit` with `patches/` applied, in `<srcs>/<key>`: the key names the commit and the patches'
/// hash, so a changed patch is a new directory, fetched again, and never applied over a source an older one patched.
/// Only `cg_clif`'s directory is fetched: about 10 MB and a second, not the whole tree. It is fetched and patched in a
/// scratch directory and renamed into place only once complete, so a directory under its key is always a whole one:
/// a stop halfway (or a full disk) leaves no source that looks right, and of two builds at once, the first rename wins
/// and the other uses it.
fn patched_source(srcs: &Path, key: &str, commit: &str, patches: &[(String, String)]) -> Result<PathBuf, Fail> {
    let src = srcs.join(key);
    if src.is_dir() {
        return Ok(src);
    }
    let scratch = srcs.join(format!(".{key}.{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let made = fetch_and_patch(&scratch, commit, patches).and_then(|()| match fs::rename(&scratch, &src) {
        Ok(()) => Ok(()),
        Err(_) if src.is_dir() => Ok(()),
        Err(e) => Err(format!("can't move the source to {}: {e}", src.display()).into()),
    });
    let _ = fs::remove_dir_all(&scratch);
    made.map(|()| src)
}

fn fetch_and_patch(dir: &Path, commit: &str, patches: &[(String, String)]) -> Result<(), Fail> {
    fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        c
    };
    step("git", &mut git(&["init", "-q"]))?;
    step("git", &mut git(&["sparse-checkout", "set", "--no-cone", &format!("/{CG_CLIF}/")]))?;
    step("git", &mut git(&["fetch", "-q", "--depth", "1", "--filter=blob:none", RUST_REPO, commit]))?;
    step("git", &mut git(&["checkout", "-q", "FETCH_HEAD"]))?;
    if !dir.join(CG_CLIF).join("Cargo.toml").is_file() {
        return Err(format!("the source fetched at {commit} has no {CG_CLIF}/Cargo.toml").into());
    }
    for (name, patch) in patches {
        apply(dir, name, patch)?;
    }
    Ok(())
}

/// The patches `build` applies, as (name, text) in order: `patches/`, compiled in; or, for tests, the `*.patch` files
/// of the directory `BRRRLIFT_TEST_PATCHES` names, in name order.
fn patch_list() -> Result<Vec<(String, String)>, Fail> {
    let Some(dir) = env::var_os("BRRRLIFT_TEST_PATCHES").filter(|d| !d.is_empty()) else {
        return Ok(patches::PATCHES.iter().map(|(n, p)| ((*n).to_owned(), (*p).to_owned())).collect());
    };
    let read = |e: std::io::Error| format!("{}: {e}", Path::new(&dir).display());
    let mut list = Vec::new();
    for entry in fs::read_dir(&dir).map_err(read)? {
        let path = entry.map_err(read)?.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".patch")) {
            list.push((name.to_owned(), fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?));
        }
    }
    list.sort();
    Ok(list)
}

/// Applies `patch` to the freshly fetched source at `src`, unless upstream has it already. A patch that neither
/// applies nor is there fails the build: upstream changed under it.
fn apply(src: &Path, name: &str, patch: &str) -> Result<(), Fail> {
    let git = |args: &[&str]| -> Result<bool, Fail> {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(src)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("can't run git apply: {e}"))?;
        child.stdin.take().ok_or("git apply has no stdin")?.write_all(patch.as_bytes()).map_err(|e| format!("git apply: {e}"))?;
        Ok(child.wait().map_err(|e| format!("git apply: {e}"))?.success())
    };
    if git(&["apply", "--check", "--reverse", "-"])? {
        return Ok(());
    }
    if git(&["apply", "-"])? {
        eprintln!("brrrlift: applied {name}");
        return Ok(());
    }
    Err(format!("patch {name} neither applies to this source nor is in it: update patches/").into())
}

/// The toolchain rustup picks in this directory, by its full name.
fn active_toolchain() -> Result<String, Fail> {
    let out = Command::new("rustup").args(["show", "active-toolchain"]).output().map_err(|e| format!("can't run rustup: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .filter(|_| out.status.success())
        .map(str::to_owned)
        .ok_or_else(|| "rustup names no active toolchain here: pass --toolchain".into())
}

fn step(what: &str, command: &mut Command) -> Result<(), Fail> {
    let status = command.status().map_err(|e| format!("can't run {what}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{what} failed: {status}").into()) }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{fs, io};

    use super::{MODE_FILE, claim_target_dir, limits, pass_on, plan::Mode};

    fn passed(text: &[u8]) -> String {
        let mut to = Vec::new();
        pass_on(text, &mut to);
        String::from_utf8(to).unwrap()
    }

    #[test]
    fn a_second_runs_stderr_is_passed_on_as_it_is_but_for_the_metadata_notice() {
        let long = "x".repeat(200_000);
        let same = [
            // Colors, no JSON, an empty line, a last line without an end.
            "{\"$message_type\":\"diagnostic\",\"rendered\":\"\\u001b[33mwarning\\u001b[0m \\\"artifact\\\":\\\"a.rmeta\\\"\"}\nplain\n\nhalf",
            "{\"$message_type\":\"artifact\",\"artifact\":\"/t/libx.rlib\",\"emit\":\"link\"}\n",
            "{\"$message_type\":\"artifact\",\"artifact\":\"/t/x.d\",\"emit\":\"dep-info\"}\n",
            // In the middle of a line it is no notice to cargo either.
            "note {\"$message_type\":\"artifact\",\"artifact\":\"/t/libx.rmeta\",\"emit\":\"metadata\"}\n",
            &format!("{long}\n{long}"),
            // A line's later parts aren't lines.
            &format!("{}{{\"artifact\":\"/t/libx.rmeta\"}}\nnext\n", "x".repeat(64 << 10)),
            "",
        ];
        for text in same {
            assert_eq!(passed(text.as_bytes()), text);
        }
        for notice in [
            "{\"$message_type\":\"artifact\",\"artifact\":\"/t/libx.rmeta\",\"emit\":\"metadata\"}",
            // As long as a path can make it.
            &format!("{{\"$message_type\":\"artifact\",\"artifact\":\"/{}/libx.rmeta\",\"emit\":\"metadata\"}}", "\\u0001".repeat(4096)),
            // cargo goes by the file's name.
            "{\"$message_type\":\"artifact\",\"artifact\":\"/a \\\"b\\\"/libx.rmeta\",\"emit\":\"link\"}",
            // Rust 1.72 and older.
            "{\"artifact\":\"/t/libx.rmeta\",\"emit\":\"metadata\"}",
        ] {
            assert_eq!(passed(format!("a\n{notice}\nb\n").as_bytes()), "a\nb\n");
            assert_eq!(passed(notice.as_bytes()), "");
        }
    }

    #[test]
    fn a_target_directory_is_marked_where_there_are_no_hard_links() {
        // What macOS says on exFAT.
        let none = |_: &Path, _: &Path| Err(io::Error::from_raw_os_error(45));
        let empty = |name: &str| -> PathBuf {
            let dir = limits::tests::tmpdir().join(name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        };
        let dir = empty("no_hard_links");
        assert!(claim_target_dir(&dir, Mode::Llvm, none).is_ok());
        assert_eq!(fs::read_to_string(dir.join(MODE_FILE)).unwrap(), "llvm\n");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing else left");
        assert!(claim_target_dir(&dir, Mode::Llvm, none).is_ok());
        assert!(claim_target_dir(&dir, Mode::AllCranelift, none).is_err());
        // Another run marks it between the look and the link: its mode counts.
        let dir = empty("no_hard_links_race");
        let raced = |_: &Path, file: &Path| {
            fs::write(file, "all-cranelift\n")?;
            Err(io::Error::from_raw_os_error(45))
        };
        assert!(claim_target_dir(&dir, Mode::Llvm, raced).is_err());
        assert_eq!(fs::read_to_string(dir.join(MODE_FILE)).unwrap(), "all-cranelift\n");
    }

    #[test]
    fn a_second_runs_stderr_is_read_to_its_end_when_nobody_takes_it() {
        struct Gone;
        impl std::io::Write for Gone {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let text = "line\n".repeat(50_000);
        let mut from = text.as_bytes();
        pass_on(&mut from, Gone);
        assert_eq!(from.len(), 0);
    }
}
