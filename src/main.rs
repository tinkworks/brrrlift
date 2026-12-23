//! Builds and installs upstream's Cranelift codegen backend for each pinned Rust toolchain, and runs cargo with it.
//!
//! The decisions are in `plan.rs`; this file runs rustc, rustup, git, cargo and curl.

mod patches;
mod plan;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

use clap::{Parser, Subcommand};
use sha2::{Digest, Sha256};

use crate::plan::Rustc;

/// Where releases are downloaded from: `<base>/<tag>/<asset>`.
const RELEASES: &str = "https://github.com/tinkworks/brrrlift/releases/download";
/// The rust-lang/rust repository a backend's source is fetched from, at the compiler's own commit.
const RUST_REPO: &str = "https://github.com/rust-lang/rust";
const CG_CLIF: &str = "compiler/rustc_codegen_cranelift";

/// Exit code when there is no backend for this compiler: not installed, or no release has one.
const NO_BACKEND: u8 = 2;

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
    /// Prints the environment that makes cargo build as `brrrlift cargo` does, as `NAME=value` lines: by default none.
    Env {
        #[arg(long)]
        toolchain: Option<String>,
        /// The installed release to use (default: the newest build installed).
        #[arg(long)]
        tag: Option<String>,
        #[command(flatten)]
        setting: Setting,
    },
    /// Runs cargo: by default as it is, every crate on LLVM; with --all-cranelift on the backend, in its own target
    /// directory (`target/brrrlift` unless one is set).
    Cargo {
        #[arg(long)]
        toolchain: Option<String>,
        /// The installed release to use (default: the newest build installed).
        #[arg(long)]
        tag: Option<String>,
        #[command(flatten)]
        setting: Setting,
        /// cargo's arguments.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<OsString>,
    },
}

/// Which crates go to Cranelift.
#[derive(clap::Args)]
struct Setting {
    /// Every crate on Cranelift, except one whose bitcode LTO reads: the fastest cold build, for builds whose tests are
    /// short or run elsewhere (output in target/brrrlift). Without it, every crate stays on LLVM: no project measured
    /// built and tested faster on Cranelift for sure (docs/ci-jobs.md).
    #[arg(long, env = "BRRRLIFT_ALL_CRANELIFT", value_parser = clap::builder::BoolishValueParser::new(), action = clap::ArgAction::SetTrue)]
    all_cranelift: bool,
}

impl Setting {
    fn get(&self) -> plan::Mode {
        if self.all_cranelift { plan::Mode::AllCranelift } else { plan::Mode::Llvm }
    }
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
        Cmd::Env { toolchain, tag, setting } => {
            for (name, value) in mode_env(toolchain.as_deref(), tag.as_deref(), setting.get())? {
                println!("{name}={}", value.to_string_lossy());
            }
            Ok(())
        }
        Cmd::Cargo { toolchain, tag, setting, args } => {
            let vars = mode_env(toolchain.as_deref(), tag.as_deref(), setting.get())?;
            claim_target_dir(&vars, &args, setting.get())?;
            let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
                .args(&args)
                .envs(vars)
                .status()
                .map_err(|e| format!("can't run cargo: {e}"))?;
            match status.code() {
                Some(0) => Ok(()),
                code => Err(Fail(code.and_then(|c| u8::try_from(c).ok()).unwrap_or(1), format!("cargo exited with {status}"))),
            }
        }
    }
}

/// Runs rustc (or the wrapper that was set before brrrlift's, such as sccache) with the backend.
fn wrap(backend: &Path, rustc: &OsString, args: &[OsString]) -> ExitCode {
    let args = match wrap_args(args, backend) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("brrrlift: {message}");
            return ExitCode::FAILURE;
        }
    };
    let mut command = match env::var_os("BRRRLIFT_INNER_WRAPPER").filter(|w| !w.is_empty()) {
        Some(inner) => {
            let mut c = Command::new(inner);
            c.arg(rustc);
            c
        }
        None => Command::new(rustc),
    };
    // `-Z` needs it, and only rustc gets it: cargo and build scripts still see a stable compiler.
    command.args(&args).env("RUSTC_BOOTSTRAP", "1");
    match command.status() {
        Ok(status) => ExitCode::from(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)),
        Err(e) => {
            eprintln!("brrrlift: can't run {}: {e}", rustc.to_string_lossy());
            ExitCode::FAILURE
        }
    }
}

/// `plan::wrap_args` with the mode `brrrlift cargo` passes in `BRRRLIFT_ALL_CRANELIFT`, reading `@file` arguments.
/// Unset, every crate goes to Cranelift: that is what an older `brrrlift env`'s output, which lacks it, asked for.
fn wrap_args(args: &[OsString], backend: &Path) -> Result<Vec<OsString>, String> {
    let mode = match env::var_os("BRRRLIFT_ALL_CRANELIFT") {
        None => plan::Mode::AllCranelift,
        Some(value) => value
            .to_str()
            .and_then(plan::Mode::from_flag)
            .ok_or_else(|| format!("BRRRLIFT_ALL_CRANELIFT is {}: 1 or 0", value.display()))?,
    };
    Ok(plan::wrap_args(args, backend, mode, |path| fs::read_to_string(path).ok()))
}

/// What says on stderr that the default left every crate on LLVM, and why.
const ON_LLVM: &str = "brrrlift: every crate on LLVM, as plain cargo builds it: no project measured built and tested faster \
                       on Cranelift for sure, and one took up to 84% longer (docs/ci-jobs.md). --all-cranelift for the fastest \
                       cold build";

/// The environment `brrrlift cargo` runs cargo with in `mode`. By default only the toolchain: cargo builds as it
/// does without brrrlift, in its own target directory, and needs no backend; this says so on stderr. With
/// `--all-cranelift`, `cargo_env`'s, and the mode for the wrapper.
fn mode_env(toolchain: Option<&str>, tag: Option<&str>, mode: plan::Mode) -> Result<Vec<(&'static str, OsString)>, Fail> {
    if mode == plan::Mode::Llvm {
        eprintln!("{ON_LLVM}");
        return Ok(toolchain.map(|t| ("RUSTUP_TOOLCHAIN", t.into())).into_iter().collect());
    }
    let mut vars = cargo_env(toolchain, tag)?;
    vars.push(("BRRRLIFT_ALL_CRANELIFT", "1".into()));
    Ok(vars)
}

/// The name of the file in a target directory that says which mode built it.
const MODE_FILE: &str = "brrrlift-mode";

/// Marks the target directory cargo will use with the mode, or fails if another mode built there: cargo would take
/// that build's crates as up to date. By default that is a `CARGO_TARGET_DIR` or `--target-dir` of your own (cargo's
/// own `target` is left alone); with `--all-cranelift`, also brrrlift's `target/brrrlift`.
fn claim_target_dir(vars: &[(&'static str, OsString)], args: &[OsString], mode: plan::Mode) -> Result<(), Fail> {
    let flag = args.iter().enumerate().find_map(|(i, a)| {
        if a == "--" {
            return Some(None);
        }
        let a = a.to_str()?;
        if a == "--target-dir" {
            return Some(args.get(i + 1).cloned());
        }
        a.strip_prefix("--target-dir=").map(|d| Some(d.into()))
    });
    let dir = match flag.flatten() {
        Some(dir) => PathBuf::from(dir),
        None => match vars.iter().find(|(name, _)| *name == "CARGO_TARGET_DIR") {
            Some((_, dir)) => PathBuf::from(dir),
            None => match env::var_os("CARGO_TARGET_DIR") {
                Some(dir) => PathBuf::from(dir),
                // cargo's config or its default: no directory of brrrlift's or the caller's to check.
                None => return Ok(()),
            },
        },
    };
    let file = dir.join(MODE_FILE);
    match fs::read_to_string(&file) {
        Ok(had) if had.trim() == mode.name() => return Ok(()),
        Ok(had) if had.trim().is_empty() => {
            return Err(format!("{} is empty: remove it, or give this build another target directory", file.display()).into());
        }
        Ok(had) => {
            return Err(format!(
                "{} holds a {} build, not {}: give each mode its own target directory, or `cargo clean` it",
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
    fs::create_dir_all(&dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
    let part = dir.join(format!("{MODE_FILE}.{}", std::process::id()));
    fs::write(&part, format!("{}\n", mode.name())).map_err(|e| format!("{}: {e}", part.display()))?;
    let linked = fs::hard_link(&part, &file);
    let _ = fs::remove_file(&part);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => claim_target_dir(vars, args, mode),
        Err(e) => Err(format!("{}: {e}", file.display()).into()),
    }
}

/// The environment `brrrlift cargo` runs cargo with.
fn cargo_env(toolchain: Option<&str>, tag: Option<&str>) -> Result<Vec<(&'static str, OsString)>, Fail> {
    let (_, backend) = installed(toolchain, tag)?;
    let me = env::current_exe().map_err(|e| format!("can't find brrrlift's own path: {e}"))?;
    let mut vars = vec![
        ("BRRRLIFT_BACKEND", backend.into_os_string()),
        ("RUSTC_WRAPPER", me.into_os_string()),
        ("BRRRLIFT_INNER_WRAPPER", env::var_os("RUSTC_WRAPPER").unwrap_or_default()),
    ];
    // An LLVM build and a Cranelift build never share a target directory: switching would rebuild everything.
    if env::var_os("CARGO_TARGET_DIR").is_none() {
        vars.push(("CARGO_TARGET_DIR", OsString::from("target/brrrlift")));
    }
    if let Some(t) = toolchain {
        vars.push(("RUSTUP_TOOLCHAIN", t.into()));
    }
    Ok(vars)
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

    let key = format!("{}-{}", rustc.commit, patches::hash());
    let src = patched_source(&home.join("src"), &key, &rustc.commit)?;

    // cg_clif's own rust-toolchain.toml names a nightly; the toolchain asked for wins. `unwinding` is upstream's
    // experimental panic=unwind support (off upstream only for its compile time, which simee's build didn't show);
    // without it, code that catches a panic aborts. Linux only (`plan::unwinds`). One target directory per source,
    // so two builds at once of different patches never take each other's backend.
    let target = home.join("target").join(&key);
    let unwinding = plan::unwinds(&rustc.host);
    let mut cargo = Command::new("cargo");
    cargo.args(["build", "--release", "--locked"]);
    if unwinding {
        cargo.args(["--features", "unwinding"]);
    }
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
    fs::write(&hello, plan::smoke_program(unwinding)).map_err(|e| format!("{}: {e}", hello.display()))?;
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
fn patched_source(srcs: &Path, key: &str, commit: &str) -> Result<PathBuf, Fail> {
    let src = srcs.join(key);
    if src.is_dir() {
        return Ok(src);
    }
    let scratch = srcs.join(format!(".{key}.{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let made = fetch_and_patch(&scratch, commit).and_then(|()| match fs::rename(&scratch, &src) {
        Ok(()) => Ok(()),
        Err(_) if src.is_dir() => Ok(()),
        Err(e) => Err(format!("can't move the source to {}: {e}", src.display()).into()),
    });
    let _ = fs::remove_dir_all(&scratch);
    made.map(|()| src)
}

fn fetch_and_patch(dir: &Path, commit: &str) -> Result<(), Fail> {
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
    for (name, patch) in patches::PATCHES {
        apply(dir, name, patch)?;
    }
    Ok(())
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
