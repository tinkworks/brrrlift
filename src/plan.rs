//! The decisions, with no I/O: which compiler this is, where its backend lives, what a release calls it,
//! and how a rustc command line changes to use it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// What `rustc -vV` says about one compiler. A backend is built from, and only loads into, the compiler
/// with this exact `commit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rustc {
    /// `1.99.1`, `1.103.0-nightly`.
    pub(crate) release: String,
    /// The full rust-lang/rust commit the compiler was built from.
    pub(crate) commit: String,
    /// The host triple, which is also the backend's target.
    pub(crate) host: String,
}

impl Rustc {
    /// Reads `rustc -vV`'s output.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let field = |name: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
                .map(str::trim)
                .filter(|value| !value.is_empty() && *value != "unknown")
                .map(str::to_owned)
        };
        let release = field("release").ok_or("`rustc -vV` names no release")?;
        let commit = field("commit-hash").ok_or("`rustc -vV` names no commit-hash (a compiler built from a local tree?)")?;
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("`rustc -vV`'s commit-hash is not a full commit: {commit}"));
        }
        let host = field("host").ok_or("`rustc -vV` names no host")?;
        Ok(Self { release, commit, host })
    }

    /// A stable release (`1.99.1`) has a GitHub release of prebuilt backends; a nightly or beta has none.
    pub(crate) fn is_stable(&self) -> bool {
        self.release.split('.').count() == 3 && self.release.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    }

    /// The tag of the GitHub release that holds this compiler's backends.
    pub(crate) fn release_tag(&self) -> Option<String> {
        self.is_stable().then(|| format!("rustc-{}", self.release))
    }

    /// The tag of build `build` of this compiler's backends. A rebuild is a new release and never replaces a file in
    /// an old one: build 1 is `rustc-1.99.1` (what every brrrlift before the rebuilds knows), build 2 `rustc-1.99.1-2`.
    pub(crate) fn build_tag(&self, build: u32) -> Option<String> {
        let base = self.release_tag()?;
        Some(if build <= 1 { base } else { format!("{base}-{build}") })
    }

    /// The build number a tag names for this compiler, or `None` when it is some other compiler's tag.
    pub(crate) fn tag_build(&self, tag: &str) -> Option<u32> {
        let rest = tag.strip_prefix(self.release_tag()?.as_str())?;
        if rest.is_empty() {
            return Some(1);
        }
        let n: u32 = rest.strip_prefix('-')?.parse().ok().filter(|n| *n >= 2)?;
        (self.build_tag(n)? == tag).then_some(n)
    }

    /// Where the backend for this compiler is installed under `home`. The commit is in the name, so two
    /// nightlies of the same release never share a file.
    pub(crate) fn backend_path(&self, home: &Path) -> PathBuf {
        home.join(format!("{}-{}", self.release, &self.commit[..9])).join(&self.host).join(dylib_name(&self.host))
    }

    /// Where the backend of release `tag` is installed under `home`: beside `backend_path`, in a directory of its
    /// own, so builds of one compiler never overwrite each other.
    pub(crate) fn build_path(&self, home: &Path, tag: &str) -> PathBuf {
        home.join(format!("{}-{}", self.release, &self.commit[..9])).join(&self.host).join(tag).join(dylib_name(&self.host))
    }

    /// The backend's file name in a release: one file per host.
    pub(crate) fn asset_name(&self) -> String {
        let name = dylib_name(&self.host);
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        format!("{stem}-{}.{ext}", self.host)
    }
}

/// The newest build in a run of builds 1, 2, 3, ... that exist (`exists(n)`), found by doubling and then halving, so
/// a long history costs a few requests. Builds are published in order with no gap (the publish script numbers
/// them as the newest plus one); `Ok(None)` when not even build 1 is, and the first error from `exists` is the error.
pub(crate) fn newest_build<E>(mut exists: impl FnMut(u32) -> Result<bool, E>) -> Result<Option<u32>, E> {
    if !exists(1)? {
        return Ok(None);
    }
    let (mut have, mut missing) = (1u32, 2u32);
    while exists(missing)? {
        have = missing;
        match missing.checked_mul(2) {
            Some(m) => missing = m,
            None => return Ok(Some(have)),
        }
    }
    while missing - have > 1 {
        let mid = have + (missing - have) / 2;
        if exists(mid)? { have = mid } else { missing = mid }
    }
    Ok(Some(have))
}

/// The file `cg_clif`'s build produces on `host`.
pub(crate) fn dylib_name(host: &str) -> &'static str {
    if host.contains("-windows") {
        "rustc_codegen_cranelift.dll"
    } else if host.contains("-apple-") {
        "librustc_codegen_cranelift.dylib"
    } else {
        "librustc_codegen_cranelift.so"
    }
}

/// Whether the backend for `host` is built with upstream's `unwinding` feature: on Linux, and on Apple silicon, where
/// it needs `patches/0004-macos-arm64-unwinding.patch`. Not on Windows, whose SEH unwinding `cg_clif` can't do, nor on
/// Intel Macs, where `cg_clif` writes no unwind tables.
pub(crate) fn unwinds(host: &str) -> bool {
    !host.contains("-windows") && host != "x86_64-apple-darwin"
}

/// The Cargo features `cg_clif` is built with for `host`, both off upstream: `unwinding`, its experimental
/// `panic = "unwind"` (off for its compile time, which simee's build didn't show; without it, code that catches a panic
/// aborts), where the host `unwinds`; and `inline_asm_sym`, `sym` operands in inline assembly, on every host.
pub(crate) fn features(host: &str) -> &'static str {
    if unwinds(host) { "unwinding,inline_asm_sym" } else { "inline_asm_sym" }
}

/// What the smoke program prints when the backend works.
pub(crate) const SMOKE_OUTPUT: &str = "brrr 42";

/// The program a new backend must compile and run before it is installed: arithmetic, and where it unwinds, a panic
/// caught. Without unwinding, the catch would abort the program.
pub(crate) fn smoke_program(unwinding: bool) -> String {
    let catch = if unwinding {
        "std::panic::set_hook(Box::new(|_| {}));\n    assert!(std::panic::catch_unwind(|| panic!(\"caught\")).is_err());\n    "
    } else {
        ""
    };
    format!("fn main() {{\n    {catch}println!(\"brrr {{}}\", 6 * 7);\n}}\n")
}

/// Which crates `brrrlift cargo` sends to Cranelift. The default is the owner's decision of 2026-12-22 (AGENTS.md):
/// never slower than LLVM. Measured, neither every crate on Cranelift nor only the unoptimized ones met that
/// (`docs/ci-jobs.md`), so by default none goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The default: every crate on LLVM. `brrrlift cargo` runs cargo as it is.
    Llvm,
    /// `--all-cranelift` (`BRRRLIFT_ALL_CRANELIFT=1`): the fastest cold build. Every crate on Cranelift, except one
    /// whose bitcode LTO reads (`wants_bitcode`), which Cranelift can't write.
    AllCranelift,
}

impl Mode {
    /// `BRRRLIFT_ALL_CRANELIFT`'s value, read as the `--all-cranelift` flag reads it: `1`, `true`, `yes`, `on` (or
    /// `t`, `y`), else `0`, `false`, `no`, `off` (`f`, `n`) or empty.
    pub(crate) fn from_flag(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => Some(Self::AllCranelift),
            "0" | "false" | "f" | "no" | "n" | "off" | "" => Some(Self::Llvm),
            _ => None,
        }
    }

    /// What a target directory's `brrrlift-mode` file says.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Llvm => "llvm",
            Self::AllCranelift => "all-cranelift",
        }
    }
}

/// The rustc arguments a wrapper passes on: the same, plus `-Zcodegen-backend=<backend>` in `Mode::AllCranelift`. A
/// version query is left alone, and so is a command line that already names a backend or whose bitcode is wanted
/// (`wants_bitcode`). The choice reads the command line alone, which cargo's fingerprint covers, with each `@file`
/// argument read by `argfile` (`None` when it can't be read: rustc then fails on it itself).
pub(crate) fn wrap_args(args: &[OsString], backend: &Path, mode: Mode, argfile: impl Fn(&Path) -> Option<String>) -> Vec<OsString> {
    let asks_version = args.iter().any(|a| a == "-vV" || a == "-V" || a == "--version");
    let mut out = args.to_vec();
    if mode == Mode::Llvm || asks_version {
        return out;
    }
    let seen = expand_argfiles(args, argfile);
    if names_backend(&seen) || wants_bitcode(&seen) {
        return out;
    }
    let mut flag = OsString::from("-Zcodegen-backend=");
    flag.push(backend.as_os_str());
    out.push(flag);
    out
}

/// The arguments as rustc reads them: each `@path` replaced by the file's lines (rustc doesn't expand an `@` inside a
/// file). Only for reading: what rustc gets is the command line as it was.
fn expand_argfiles(args: &[OsString], argfile: impl Fn(&Path) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for arg in args {
        let arg = arg.to_string_lossy();
        match arg.strip_prefix('@') {
            Some(path) if !path.starts_with("shell:") => {
                out.extend(argfile(Path::new(path)).unwrap_or_default().lines().map(str::to_owned));
            }
            _ => out.push(arg.into_owned()),
        }
    }
    out
}

/// `-Zcodegen-backend=...`, `-Z codegen-backend=...`, with `-` or `_`.
fn names_backend(args: &[String]) -> bool {
    let is_backend = |opt: &str| opt.replace('_', "-").starts_with("codegen-backend");
    args.iter().enumerate().any(|(i, a)| match a.strip_prefix("-Z") {
        Some("") => args.get(i + 1).is_some_and(|next| is_backend(next)),
        Some(opt) => is_backend(opt),
        None => false,
    })
}

/// The `-C` options in order, as `(name with -, value)`: `-C k=v`, `-Ck=v`, `--codegen k=v` and `--codegen=k=v`. A
/// later one overrides an earlier one, as in rustc.
fn codegen_options(args: &[String]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let option = if a == "-C" || a == "--codegen" {
            i += 1;
            args.get(i).map(String::as_str)
        } else {
            a.strip_prefix("--codegen=").or_else(|| a.strip_prefix("-C").filter(|rest| !rest.is_empty()))
        };
        if let Some(option) = option {
            let (name, value) = option.split_once('=').map_or((option, None), |(n, v)| (n, Some(v.to_owned())));
            out.push((name.replace('_', "-"), value));
        }
        i += 1;
    }
    out
}

/// Whether LTO wants this rustc call's bitcode, which Cranelift doesn't write (`LTO is not supported`, or LLVM's
/// `failed to get bitcode` in the crate that reads it): `-C lto`, `-C linker-plugin-lto`, or a compile without
/// `-C embed-bitcode=no` (cargo leaves that out for a crate that LTO reads as well as links). Without LTO, cargo
/// passes `embed-bitcode=no` to every crate. A `--print` query compiles nothing, and is answered by Cranelift.
fn wants_bitcode(args: &[String]) -> bool {
    let options = codegen_options(args);
    let last = |name: &str| options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_deref());
    // rustc's yes and no for a flag; a bare flag (`-C lto`) is yes, and `linker-plugin-lto` also takes a path.
    let on = |value: Option<&str>| !matches!(value, Some("n" | "no" | "off" | "false"));
    let lto = last("lto").is_some_and(on) || last("linker-plugin-lto").is_some_and(on);
    let query = args.iter().any(|a| a.starts_with("--print"));
    lto || (!query && last("embed-bitcode").is_none_or(on))
}

/// cargo's commands that never compile. An alias can't replace one of cargo's own; one named `fmt` does replace it, and
/// what that compiles is neither counted nor made to wait.
const COMPILES_NOTHING: &[&str] = &[
    "add",
    "clean",
    "config",
    "fetch",
    "fmt",
    "generate-lockfile",
    "help",
    "info",
    "init",
    "locate-project",
    "login",
    "logout",
    "metadata",
    "new",
    "owner",
    "pkgid",
    "read-manifest",
    "remove",
    "report",
    "search",
    "tree",
    "uninstall",
    "update",
    "vendor",
    "verify-project",
    "version",
    "yank",
];

/// Whether cargo may compile something for `args`: not for a command in `COMPILES_NOTHING`, nor where an option before the
/// command asks for text (`--version`). An option that isn't known here counts as a build, as its value may look like a
/// command.
pub(crate) fn compiles(args: &[OsString]) -> bool {
    let mut args = args.iter().map(|a| a.to_str().unwrap_or_default()).skip_while(|a| a.starts_with('+'));
    while let Some(arg) = args.next() {
        match arg {
            "--version" | "--help" | "--list" | "--explain" => return false,
            "--verbose" | "--quiet" | "--locked" | "--offline" | "--frozen" => {}
            "--color" | "--config" | "-Z" | "-C" => {
                args.next();
            }
            _ if ["--color=", "--config=", "-Z", "-C"].iter().any(|option| arg.starts_with(option)) => {}
            _ if arg.starts_with("--explain=") => return false,
            // Short ones may be written together: `-vV`.
            _ => match arg.strip_prefix('-') {
                Some(short) if !short.is_empty() && short.chars().all(|c| "vqVh".contains(c)) => {
                    if short.contains(['V', 'h']) {
                        return false;
                    }
                }
                Some(_) => return true,
                None => return !COMPILES_NOTHING.contains(&arg),
            },
        }
    }
    true
}

/// cargo's options `name` in `args`, as (value, the arguments that say it): `--name value` and `--name=value`, up to a
/// `--`, after which they are the program's.
fn cargo_options<'a>(args: &'a [OsString], name: &str) -> Vec<(OsString, &'a [OsString])> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate().take_while(|(_, a)| *a != "--") {
        if a == name {
            if let Some(value) = args.get(i + 1) {
                out.push((value.clone(), &args[i..i + 2]));
            }
        } else if let Some(value) = a.to_str().and_then(|a| a.strip_prefix(name)?.strip_prefix('=')) {
            out.push((value.into(), &args[i..=i]));
        }
    }
    out
}

/// The directory `--target-dir` names.
pub(crate) fn target_dir_flag(args: &[OsString]) -> Option<OsString> {
    cargo_options(args, "--target-dir").into_iter().next().map(|(dir, _)| dir)
}

/// Whose quoting a command to paste follows.
#[derive(Clone, Copy)]
pub(crate) enum Shell {
    Posix,
    /// `cmd.exe`, to which `'` is no quote.
    Cmd,
}

impl Shell {
    pub(crate) const HOST: Self = if cfg!(windows) { Self::Cmd } else { Self::Posix };

    /// `value` as one word: as it is when the shell reads nothing in it, else in quotes. No quotes keep `cmd.exe` from
    /// putting a variable's value for `%NAME%`.
    fn word(self, value: &str) -> String {
        let plain = |c: char| {
            c.is_ascii_alphanumeric()
                || match self {
                    Self::Posix => "/._-+=:,@%".contains(c),
                    // Not `\`: in double quotes, Git Bash reads a path as `cmd.exe` does.
                    Self::Cmd => "/._-+:".contains(c),
                }
        };
        if !value.is_empty() && value.chars().all(plain) {
            return value.into();
        }
        match self {
            Self::Posix => format!("'{}'", value.replace('\'', r"'\''")),
            // The program reads `\"` as a quote of the value, so the backslashes before the closing one are doubled.
            Self::Cmd => format!("\"{value}{}\"", &value[value.trim_end_matches('\\').len()..]),
        }
    }
}

/// The command that empties the target directory a `--all-cranelift` build with `toolchain` and `args` used. It finds the
/// compiler, its backend and the workspace as that build did, so it repeats what named them. For a directory that is not
/// `tagged` with a `CACHEDIR.TAG`, `CARGO_TARGET_DIR` names it: cargo refuses to clean one that `--target-dir` names.
/// It can be pasted into `shell`: its values are quoted where they need it. The one with `CARGO_TARGET_DIR` is always a
/// POSIX shell's: only there does `NAME=value` before a command set a variable.
pub(crate) fn clean_command(toolchain: Option<&str>, args: &[OsString], tagged: bool, shell: Shell) -> String {
    let (shell, mut out) = match target_dir_flag(args) {
        Some(dir) if !tagged => (Shell::Posix, format!("CARGO_TARGET_DIR={} brrrlift cargo", Shell::Posix.word(&dir.to_string_lossy()))),
        _ => (shell, String::from("brrrlift cargo")),
    };
    if let Some(t) = toolchain {
        out += &format!(" --toolchain {}", shell.word(t));
    }
    out += " --all-cranelift clean";
    for name in ["--manifest-path", "--target-dir"].into_iter().filter(|name| tagged || *name != "--target-dir") {
        if let Some((value, _)) = cargo_options(args, name).first() {
            out += &format!(" {name} {}", shell.word(&value.to_string_lossy()));
        }
    }
    out
}

/// `cargo metadata`'s arguments for the workspace and the config that `args` use.
pub(crate) fn metadata_args(args: &[OsString]) -> Vec<OsString> {
    let mut out: Vec<OsString> = args.first().filter(|a| a.as_encoded_bytes().starts_with(b"+")).cloned().into_iter().collect();
    out.extend(["metadata", "--no-deps", "--format-version", "1"].map(OsString::from));
    for name in ["--manifest-path", "--config"] {
        out.extend(cargo_options(args, name).into_iter().flat_map(|(_, said)| said.iter().cloned()));
    }
    out
}

/// The string `key` has in the object `json` is, as `cargo metadata` writes it: not one of the same name further in
/// (a package's `metadata` table holds anything).
pub(crate) fn top_level_string(json: &str, key: &str) -> Option<String> {
    let (mut chars, mut depth, mut named) = (json.chars().peekable(), 0_usize, false);
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let text = json_string(&mut chars)?;
                if named {
                    return Some(text);
                }
                named = depth == 1 && text == key && chars.peek() == Some(&':');
            }
            ':' => {}
            _ => {
                named = false;
                match c {
                    '{' | '[' => depth += 1,
                    '}' | ']' => depth = depth.checked_sub(1)?,
                    _ => {}
                }
            }
        }
    }
    None
}

/// The rest of a JSON string whose opening quote is read.
fn json_string(chars: &mut impl Iterator<Item = char>) -> Option<String> {
    let mut out = String::new();
    loop {
        out.push(match chars.next()? {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                }
                c => c,
            },
            c => c,
        });
    }
}

/// The SHA-256 a `SHA256SUMS` file (`sha256sum`'s format) gives `name`.
pub(crate) fn sum_for<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sum)
    })
}

/// True when `arg`, the first argument brrrlift got, is a subcommand or a flag of its own and not a
/// rustc that cargo handed to it as `RUSTC_WRAPPER`.
pub(crate) fn is_own_argument(arg: &OsStr) -> bool {
    let bytes = arg.as_encoded_bytes();
    bytes.starts_with(b"-") || matches!(bytes, b"build" | b"install" | b"path" | b"env" | b"cargo" | b"limits" | b"help")
}

#[cfg(test)]
mod tests {
    use super::*;

    const STABLE: &str = "rustc 1.99.1 (58cf8f9c3 2026-10-13)\nbinary: rustc\ncommit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67\ncommit-date: 2026-10-13\nhost: x86_64-unknown-linux-gnu\nrelease: 1.99.1\nLLVM version: 23.1.1\n";

    fn stable() -> Rustc {
        Rustc::parse(STABLE).unwrap()
    }

    #[test]
    fn reads_rustc_vv() {
        let r = stable();
        assert_eq!(r.release, "1.99.1");
        assert_eq!(r.commit, "58cf8f9c35b355199727627d07ae34a4e2846d67");
        assert_eq!(r.host, "x86_64-unknown-linux-gnu");
    }

    #[test]
    fn a_compiler_with_no_commit_is_refused() {
        let local = STABLE.replace("58cf8f9c35b355199727627d07ae34a4e2846d67", "unknown");
        assert!(Rustc::parse(&local).unwrap_err().contains("commit-hash"));
        let short = STABLE.replace("58cf8f9c35b355199727627d07ae34a4e2846d67", "58cf8f9c3");
        assert!(Rustc::parse(&short).unwrap_err().contains("not a full commit"));
        assert!(Rustc::parse("").is_err());
    }

    #[test]
    fn only_a_stable_release_has_a_release_tag() {
        assert_eq!(stable().release_tag().as_deref(), Some("rustc-1.99.1"));
        let nightly = Rustc { release: "1.103.0-nightly".into(), ..stable() };
        assert_eq!(nightly.release_tag(), None);
        let beta = Rustc { release: "1.101.0-beta.3".into(), ..stable() };
        assert_eq!(beta.release_tag(), None);
    }

    #[test]
    fn the_backend_path_names_release_commit_and_host() {
        assert_eq!(
            stable().backend_path(Path::new("/c")),
            Path::new("/c/1.99.1-58cf8f9c3/x86_64-unknown-linux-gnu/librustc_codegen_cranelift.so")
        );
    }

    #[test]
    fn each_build_installs_to_its_own_file() {
        assert_eq!(
            stable().build_path(Path::new("/c"), "rustc-1.99.1-2"),
            Path::new("/c/1.99.1-58cf8f9c3/x86_64-unknown-linux-gnu/rustc-1.99.1-2/librustc_codegen_cranelift.so")
        );
    }

    #[test]
    fn a_rebuild_has_its_own_tag_and_the_first_build_keeps_the_old_one() {
        let r = stable();
        assert_eq!(r.build_tag(1).as_deref(), Some("rustc-1.99.1"));
        assert_eq!(r.build_tag(2).as_deref(), Some("rustc-1.99.1-2"));
        assert_eq!(r.tag_build("rustc-1.99.1"), Some(1));
        assert_eq!(r.tag_build("rustc-1.99.1-12"), Some(12));
        for other in
            ["rustc-1.99.10", "rustc-1.99.1-", "rustc-1.99.1-0", "rustc-1.99.1-1", "rustc-1.99.1-02", "rustc-1.99.1-x", "rustc-1.100.1-2"]
        {
            assert_eq!(r.tag_build(other), None, "{other}");
        }
        assert_eq!(Rustc { release: "1.103.0-nightly".into(), ..r }.build_tag(2), None);
    }

    #[test]
    fn the_newest_build_is_found_in_few_requests() {
        assert_eq!(newest_build(|_| Ok::<_, String>(false)), Ok(None));
        for newest in [1, 2, 3, 4, 5, 8, 9, 100] {
            let mut asked = 0;
            assert_eq!(
                newest_build(|n| {
                    asked += 1;
                    Ok::<_, String>(n <= newest)
                }),
                Ok(Some(newest))
            );
            assert!(asked <= 16, "{asked} requests for {newest}");
        }
    }

    #[test]
    fn the_newest_build_stops_at_an_error_and_at_the_top_of_the_range() {
        assert_eq!(newest_build(|n| if n >= 3 { Err("503") } else { Ok(true) }), Err("503"));
        // Everything exists: it stops at u32's limit instead of overflowing.
        assert_eq!(newest_build(|_| Ok::<_, ()>(true)), Ok(Some(1 << 31)));
    }

    #[test]
    fn asset_and_dylib_names_follow_the_host() {
        assert_eq!(stable().asset_name(), "librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so");
        let mac = Rustc { host: "aarch64-apple-darwin".into(), ..stable() };
        assert_eq!(mac.asset_name(), "librustc_codegen_cranelift-aarch64-apple-darwin.dylib");
        let win = Rustc { host: "x86_64-pc-windows-msvc".into(), ..stable() };
        assert_eq!(win.asset_name(), "rustc_codegen_cranelift-x86_64-pc-windows-msvc.dll");
    }

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// A compile as cargo starts one outside LTO, plus `extra`.
    fn compile(extra: &[&str]) -> Vec<OsString> {
        os(&[&["--crate-name", "x", "src/lib.rs", "-C", "embed-bitcode=no"], extra].concat())
    }

    fn no_files(_: &Path) -> Option<String> {
        None
    }

    /// Whether the call goes to Cranelift with `--all-cranelift`.
    fn on_cranelift(args: &[OsString]) -> bool {
        let wrapped = wrap_args(args, Path::new("/b/lib.so"), Mode::AllCranelift, no_files);
        wrapped.len() == args.len() + 1
    }

    #[test]
    fn the_wrapper_adds_the_backend_once_and_not_to_version_queries() {
        let backend = Path::new("/b/lib.so");
        let args = compile(&["-C", "opt-level=3"]);
        let wrapped = wrap_args(&args, backend, Mode::AllCranelift, no_files);
        assert_eq!(wrapped.last().unwrap(), "-Zcodegen-backend=/b/lib.so", "optimized or not");
        assert_eq!(wrapped.len(), args.len() + 1);
        assert_eq!(wrap_args(&wrapped, backend, Mode::AllCranelift, no_files), wrapped);
        let version = os(&["-vV"]);
        assert_eq!(wrap_args(&version, backend, Mode::AllCranelift, no_files), version);
    }

    #[test]
    fn by_default_the_wrapper_adds_nothing() {
        for args in [compile(&[]), compile(&["-C", "opt-level=2"]), os(&["-", "--crate-name", "___", "--print=cfg"])] {
            assert_eq!(wrap_args(&args, Path::new("/b/lib.so"), Mode::Llvm, no_files), args);
        }
    }

    #[test]
    fn a_command_line_that_names_a_backend_stays_as_it_is() {
        for named in [&["-Zcodegen-backend=llvm"][..], &["-Z", "codegen-backend=llvm"], &["-Zcodegen_backend=/x.so"]] {
            let args = compile(named);
            assert_eq!(wrap_args(&args, Path::new("/b/lib.so"), Mode::AllCranelift, no_files), args, "{named:?}");
        }
        // Not a backend: another -Z option, and `codegen-backend` as the value of something else.
        assert!(on_cranelift(&compile(&["-Z", "time-passes", "--cfg", "codegen-backend"])));
    }

    #[test]
    fn a_crate_whose_bitcode_is_wanted_stays_on_llvm() {
        // What cargo passes under `lto = "fat"` or `"thin"`: the final crate `-C lto=...`, a library LTO reads
        // `-C linker-plugin-lto`, and one it also links neither flag, so rustc embeds bitcode by default.
        for lto in [
            os(&["--crate-name", "bin", "src/main.rs", "-C", "lto=fat"]),
            os(&["--crate-name", "bin", "src/main.rs", "-C", "lto"]),
            compile(&["-C", "lto=thin"]),
            compile(&["-Clto=thin"]),
            compile(&["--codegen", "lto=fat"]),
            compile(&["--codegen=linker_plugin_lto"]),
            os(&["--crate-name", "dep", "src/lib.rs", "-C", "linker-plugin-lto"]),
            os(&["--crate-name", "dep", "src/lib.rs"]),
            compile(&["-C", "embed-bitcode=yes"]),
            compile(&["-C", "lto=off", "-C", "lto=fat"]),
        ] {
            assert!(!on_cranelift(&lto), "{lto:?}");
        }
        for no_lto in [
            compile(&[]),
            compile(&["-C", "lto=off"]),
            compile(&["-C", "lto=no", "-C", "linker-plugin-lto=n"]),
            compile(&["-C", "lto=fat", "-C", "lto=false"]),
            // `-C` takes the next argument, whatever it looks like.
            compile(&["-C", "debuginfo=2", "--cfg", "lto=fat"]),
            // cargo's target query: nothing is compiled.
            os(&["-", "--crate-name", "___", "--print=file-names", "--crate-type", "bin", "--print=cfg"]),
        ] {
            assert!(on_cranelift(&no_lto), "{no_lto:?}");
        }
    }

    #[test]
    fn argument_files_are_read_as_rustc_reads_them() {
        let files = |path: &Path| match path.to_str()? {
            "lto" => Some("--crate-name\nx\n-C\nlto=fat\n".to_owned()),
            "off" => Some("-C\r\nlto=off\r\n".to_owned()),
            "backend" => Some("-Z\ncodegen-backend=llvm\n".to_owned()),
            "nested" => Some("@lto\n".to_owned()),
            _ => None,
        };
        let wrap = |args: &[&str]| {
            let args = compile(args);
            wrap_args(&args, Path::new("/b/lib.so"), Mode::AllCranelift, files).len() == args.len() + 1
        };
        assert!(!wrap(&["@lto"]));
        assert!(wrap(&["@lto", "@off"]), "the last one counts, also across files");
        assert!(!wrap(&["@off", "-C", "lto"]));
        assert!(!wrap(&["@backend"]), "a backend named in a file");
        assert!(wrap(&["@nested"]), "rustc doesn't expand an @ inside a file");
        assert!(wrap(&["@missing"]), "rustc fails on it; nothing to read");
        assert!(wrap(&["@shell:lto"]), "a shell-quoted file is not read");
    }

    #[test]
    fn the_flag_reads_as_clap_reads_it() {
        for m in [Mode::Llvm, Mode::AllCranelift] {
            assert_eq!(Mode::from_flag(if m == Mode::Llvm { "0" } else { "1" }), Some(m));
        }
        for (value, mode) in [("1", Mode::AllCranelift), ("TRUE", Mode::AllCranelift), ("off", Mode::Llvm), ("", Mode::Llvm)] {
            assert_eq!(Mode::from_flag(value), Some(mode), "{value}");
        }
        assert_eq!(Mode::from_flag("2"), None);
        assert_ne!(Mode::Llvm.name(), Mode::AllCranelift.name());
    }

    #[test]
    fn a_command_that_never_compiles_is_told_from_a_build() {
        for no in [
            &["--version"][..],
            &["-vV"],
            &["-v", "--help"],
            &["--explain", "E0001"],
            &["+1.99.1", "clean", "--target-dir", "x"],
            &["metadata"],
            &["fmt", "--check"],
            &["pkgid"],
            &["locate-project"],
            &["-q", "clean"],
            &["-vv", "--locked", "clean"],
            &["--color", "always", "--config", "build", "-Zunstable-options", "-C", "test", "clean"],
            &["--color=always", "--config=a=1", "pkgid"],
        ] {
            assert!(!compiles(&os(no)), "{no:?}");
        }
        for yes in [
            &[][..],
            &["build"],
            &["nextest", "run"],
            &["test", "clean"],
            &["-v", "test", "clean"],
            &["--config", "clean", "build"],
            &["--new-option", "clean"],
            &["-", "clean"],
            &["run", "fmt", "--help"],
            &["+1.99.1"],
        ] {
            assert!(compiles(&os(yes)), "{yes:?}");
        }
    }

    #[test]
    fn cargos_directories_are_asked_for_with_the_same_workspace_and_config() {
        let args = os(&[
            "+1.99.1",
            "build",
            "--config=a=1",
            "-p",
            "x",
            "--manifest-path",
            "d/Cargo.toml",
            "--config",
            "b.toml",
            "--",
            "--config=c",
        ]);
        let want = os(&[
            "+1.99.1",
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            "d/Cargo.toml",
            "--config=a=1",
            "--config",
            "b.toml",
        ]);
        assert_eq!(metadata_args(&args), want);
        assert_eq!(target_dir_flag(&args), None);
        assert_eq!(target_dir_flag(&os(&["build", "--target-dir=a"])), Some("a".into()));
        assert_eq!(target_dir_flag(&os(&["run", "--", "--target-dir", "a"])), None);
        assert_eq!(target_dir_flag(&os(&["build", "--target-dir"])), None, "cargo says what is missing");
    }

    #[test]
    fn the_clean_command_names_the_builds_toolchain_workspace_and_directory() {
        assert_eq!(clean_command(None, &os(&["build"]), true, Shell::Posix), "brrrlift cargo --all-cranelift clean");
        assert_eq!(
            clean_command(Some("1.99.1"), &os(&["build"]), true, Shell::Posix),
            "brrrlift cargo --toolchain 1.99.1 --all-cranelift clean"
        );
        let args = os(&["test", "--target-dir=mine", "--manifest-path", "d/Cargo.toml", "--", "--manifest-path", "no"]);
        let tagged = "brrrlift cargo --all-cranelift clean --manifest-path d/Cargo.toml --target-dir mine";
        assert_eq!(clean_command(None, &args, true, Shell::Posix), tagged);
        let untagged = "CARGO_TARGET_DIR=mine brrrlift cargo --all-cranelift clean --manifest-path d/Cargo.toml";
        assert_eq!(clean_command(None, &args, false, Shell::Posix), untagged);
        assert_eq!(clean_command(None, &os(&["build"]), false, Shell::Posix), "brrrlift cargo --all-cranelift clean", "no flag to replace");
    }

    #[test]
    fn the_clean_command_is_quoted_for_a_shell_where_it_needs_it() {
        let args = os(&["build", "--target-dir", "my dir", "--manifest-path=it's/Cargo.toml"]);
        let tagged = r"brrrlift cargo --all-cranelift clean --manifest-path 'it'\''s/Cargo.toml' --target-dir 'my dir'";
        assert_eq!(clean_command(None, &args, true, Shell::Posix), tagged);
        let untagged = r"CARGO_TARGET_DIR='my dir' brrrlift cargo --all-cranelift clean --manifest-path 'it'\''s/Cargo.toml'";
        assert_eq!(clean_command(None, &args, false, Shell::Posix), untagged);
        for plain in ["/a/b-c_d.e", "1.99.1", "a+b=c:d,e@f%g"] {
            assert_eq!(Shell::Posix.word(plain), plain);
        }
        for quoted in ["", "~/a", "$HOME", "a;b", "a*", "a\\b", "a\nb", "`a`", "#a", "\u{e9}"] {
            assert_eq!(Shell::Posix.word(quoted), format!("'{quoted}'"));
        }
    }

    #[test]
    fn the_clean_command_is_quoted_for_cmd_on_windows() {
        let args = os(&["build", "--target-dir", r"C:\out", "--manifest-path", r"C:\my ws\Cargo.toml"]);
        let tagged = r#"brrrlift cargo --all-cranelift clean --manifest-path "C:\my ws\Cargo.toml" --target-dir "C:\out""#;
        assert_eq!(clean_command(None, &args, true, Shell::Cmd), tagged);
        // `NAME=value` before a command is for a POSIX shell only, so all of that one is quoted for it.
        let untagged = r"CARGO_TARGET_DIR='C:\out' brrrlift cargo --all-cranelift clean --manifest-path 'C:\my ws\Cargo.toml'";
        assert_eq!(clean_command(None, &args, false, Shell::Cmd), untagged);
        for plain in ["C:/a/b-c_d.e", "1.99.1", "a/b+c"] {
            assert_eq!(Shell::Cmd.word(plain), plain);
        }
        for quoted in ["", "my dir", "it's", "a&b", "a^b", "a,b", "a%b", r"a b\c", r"C:\a\b-c_d.e", "\u{e9}"] {
            assert_eq!(Shell::Cmd.word(quoted), format!("\"{quoted}\""));
        }
        for (ends_in_backslash, quoted) in [(r"C:\my dir\", r#""C:\my dir\\""#), (r"C:\out\", r#""C:\out\\""#)] {
            assert_eq!(Shell::Cmd.word(ends_in_backslash), quoted, "the closing quote stays one");
        }
    }

    #[test]
    fn only_the_outermost_objects_string_is_read() {
        let json = r#"{"packages":[{"metadata":{"target_directory":"no"},"name":"target_directory"}],"x":"target_directory","n":[1,{}],"target_directory":"/a \"b\"\\c\u0001\té","build_directory":null,"y":"z"}"#;
        assert_eq!(top_level_string(json, "target_directory").as_deref(), Some("/a \"b\"\\c\u{1}\té"));
        assert_eq!(top_level_string(json, "y").as_deref(), Some("z"));
        assert_eq!(top_level_string(json, "build_directory"), None, "null, not the next string");
        for bad in ["", "}", "{\"a\":\"b", "{\"a\":\"\\ud800\"}", "[\"a\"]"] {
            assert_eq!(top_level_string(bad, "a"), None, "{bad}");
        }
    }

    #[test]
    fn sums_are_read_in_sha256sums_format() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let sums = format!("{a}  one.so\n{b} *two.so\nnot a line\n");
        assert_eq!(sum_for(&sums, "one.so"), Some(a.as_str()));
        assert_eq!(sum_for(&sums, "two.so"), Some(b.as_str()));
        assert_eq!(sum_for(&sums, "three.so"), None);
        assert_eq!(sum_for("xyz  one.so", "one.so"), None);
    }

    #[test]
    fn sym_operands_are_on_everywhere_and_unwinding_where_the_host_unwinds() {
        for host in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin"] {
            assert_eq!(features(host), "unwinding,inline_asm_sym", "{host}");
        }
        assert_eq!(features("x86_64-apple-darwin"), "inline_asm_sym");
        assert_eq!(features("x86_64-pc-windows-msvc"), "inline_asm_sym");
    }

    #[test]
    fn the_smoke_program_catches_a_panic_where_it_unwinds() {
        assert!(unwinds("x86_64-unknown-linux-gnu") && unwinds("aarch64-unknown-linux-gnu"));
        assert!(unwinds("aarch64-apple-darwin"));
        assert!(!unwinds("x86_64-pc-windows-msvc") && !unwinds("x86_64-apple-darwin"));
        assert!(smoke_program(true).contains("catch_unwind"));
        assert!(!smoke_program(false).contains("catch_unwind"));
        assert!(smoke_program(false).contains("println!(\"brrr {}\", 6 * 7)"));
    }

    #[test]
    fn own_arguments_are_told_from_a_rustc_path() {
        assert!(is_own_argument(OsStr::new("cargo")));
        assert!(is_own_argument(OsStr::new("limits")));
        assert!(is_own_argument(OsStr::new("--version")));
        assert!(!is_own_argument(OsStr::new("/home/u/.rustup/toolchains/1.99.1/bin/rustc")));
        assert!(!is_own_argument(OsStr::new("rustc")));
        assert!(!is_own_argument(OsStr::new("clippy-driver")));
    }
}
