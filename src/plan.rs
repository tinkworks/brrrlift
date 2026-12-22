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

/// Whether the backend for `host` is built with upstream's `unwinding` feature: on Linux. Not on Windows, whose SEH
/// unwinding `cg_clif` can't do, nor on macOS, where 1.99.1's and 1.100.1's `cg_clif` names the LSDA section
/// `.gcc_except_table`, longer than Mach-O's 16 bytes, so every object fails to write (backends run 50568557492).
pub(crate) fn unwinds(host: &str) -> bool {
    !host.contains("-windows") && !host.contains("-apple-")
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

/// Which crates `brrrlift cargo` sends to Cranelift, passed to the wrapper as `BRRRLIFT_ALL_CRANELIFT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The default: a crate the profile optimizes stays on LLVM, and so does one whose bitcode is wanted (LTO); the
    /// rest go to Cranelift.
    Mixed,
    /// `--all-cranelift`: every crate, as brrrlift did before the default existed. The fastest cold build.
    AllCranelift,
}

impl Mode {
    /// `BRRRLIFT_ALL_CRANELIFT`'s value, read as the `--all-cranelift` flag reads it: `1`, `true`, `yes`, `on` (or
    /// `t`, `y`), else `0`, `false`, `no`, `off` (`f`, `n`) or empty.
    pub(crate) fn from_flag(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "t" | "yes" | "y" | "on" => Some(Self::AllCranelift),
            "0" | "false" | "f" | "no" | "n" | "off" | "" => Some(Self::Mixed),
            _ => None,
        }
    }

    /// The value `brrrlift env` and `cargo` give `BRRRLIFT_ALL_CRANELIFT`.
    pub(crate) fn flag(self) -> &'static str {
        match self {
            Self::Mixed => "0",
            Self::AllCranelift => "1",
        }
    }

    /// What a target directory's `brrrlift-mode` file says.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::AllCranelift => "all-cranelift",
        }
    }

    /// The target directory `brrrlift cargo` uses when none is set. cargo doesn't know which back end built a crate,
    /// so each mode has its own: switching never reuses the other's artifacts. `target/brrrlift` keeps holding what
    /// it always held, every crate on Cranelift.
    pub(crate) fn target_dir(self) -> &'static str {
        match self {
            Self::Mixed => "target/brrrlift-mixed",
            Self::AllCranelift => "target/brrrlift",
        }
    }
}

/// The rustc arguments a wrapper passes on: the same, plus `-Zcodegen-backend=<backend>`. A version query is left
/// alone, and so is a command line that already names a backend; in `Mode::Mixed`, so is one that optimizes or wants
/// bitcode (`needs_llvm`). The choice reads the command line alone, which cargo's fingerprint covers, with each
/// `@file` argument read by `argfile` (`None` when it can't be read: rustc then fails on it itself).
pub(crate) fn wrap_args(args: &[OsString], backend: &Path, mode: Mode, argfile: impl Fn(&Path) -> Option<String>) -> Vec<OsString> {
    let asks_version = args.iter().any(|a| a == "-vV" || a == "-V" || a == "--version");
    let mut out = args.to_vec();
    if asks_version {
        return out;
    }
    let seen = expand_argfiles(args, argfile);
    if names_backend(&seen) || (mode == Mode::Mixed && needs_llvm(&seen)) {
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

/// The `-C` options in order, as `(name with -, value)`: `-C k=v`, `-Ck=v`, `--codegen k=v`, `--codegen=k=v`, and
/// `-O`, which is `opt-level=3`. A later one overrides an earlier one, as in rustc.
fn codegen_options(args: &[String]) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let option = if a == "-O" {
            Some("opt-level=3")
        } else if a == "-C" || a == "--codegen" {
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

/// Whether a rustc call stays on LLVM in `Mode::Mixed`: its `opt-level` optimizes (1, 2, 3, `s` or `z`),
/// or its bitcode is wanted, which Cranelift doesn't write: `-C lto`, `-C linker-plugin-lto`, or a compile without
/// `-C embed-bitcode=no` (cargo leaves that out for a crate that LTO reads as well as links). A `--print` query
/// without LTO flags compiles nothing, and is answered as before, by Cranelift.
fn needs_llvm(args: &[String]) -> bool {
    let options = codegen_options(args);
    let last = |name: &str| options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.as_deref());
    // rustc's yes and no for a flag; a bare flag (`-C lto`) is yes, and `linker-plugin-lto` also takes a path.
    let on = |value: Option<&str>| !matches!(value, Some("n" | "no" | "off" | "false"));
    let optimizes = matches!(last("opt-level"), Some(Some("1" | "2" | "3" | "s" | "z")));
    let lto = last("lto").is_some_and(on) || last("linker-plugin-lto").is_some_and(on);
    let query = args.iter().any(|a| a.starts_with("--print"));
    let bitcode = !query && last("embed-bitcode").is_none_or(on);
    optimizes || lto || bitcode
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
    bytes.starts_with(b"-") || matches!(bytes, b"build" | b"install" | b"path" | b"env" | b"cargo" | b"help")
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

    /// Whether the call goes to Cranelift in the default mode.
    fn on_cranelift(args: &[OsString]) -> bool {
        let wrapped = wrap_args(args, Path::new("/b/lib.so"), Mode::Mixed, no_files);
        wrapped.len() == args.len() + 1
    }

    #[test]
    fn the_wrapper_adds_the_backend_once_and_not_to_version_queries() {
        let backend = Path::new("/b/lib.so");
        for mode in [Mode::Mixed, Mode::AllCranelift] {
            let args = compile(&[]);
            let wrapped = wrap_args(&args, backend, mode, no_files);
            assert_eq!(wrapped.last().unwrap(), "-Zcodegen-backend=/b/lib.so");
            assert_eq!(wrapped.len(), 6);
            assert_eq!(wrap_args(&wrapped, backend, mode, no_files), wrapped);
            let version = os(&["-vV"]);
            assert_eq!(wrap_args(&version, backend, mode, no_files), version);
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
    fn an_optimizing_opt_level_in_any_form_stays_on_llvm() {
        for optimizing in [
            &["-C", "opt-level=2"][..],
            &["-Copt-level=3"],
            &["--codegen", "opt-level=1"],
            &["--codegen=opt-level=s"],
            &["-C", "opt_level=z"],
            &["-O"],
            &["-C", "opt-level=0", "-O"],
            &["-C", "opt-level=0", "-C", "opt-level=2"],
        ] {
            assert!(!on_cranelift(&compile(optimizing)), "{optimizing:?}");
        }
        for unoptimizing in [
            &[][..],
            &["-C", "opt-level=0"],
            &["-Copt-level=0"],
            &["-O", "-C", "opt-level=0"],
            &["-C", "opt-level=2", "--codegen=opt-level=0"],
            // `-C` takes the next argument, whatever it looks like; an `opt-level` that isn't one is rustc's error.
            &["-C", "debuginfo=2", "--cfg", "opt-level=2"],
            &["-C", "opt-level=4"],
        ] {
            assert!(on_cranelift(&compile(unoptimizing)), "{unoptimizing:?}");
        }
    }

    #[test]
    fn with_all_cranelift_opt_level_and_bitcode_change_nothing() {
        for args in [compile(&["-C", "opt-level=3"]), compile(&["-C", "lto=fat"]), os(&["--crate-name", "x", "src/lib.rs"])] {
            let wrapped = wrap_args(&args, Path::new("/b/lib.so"), Mode::AllCranelift, no_files);
            assert_eq!(wrapped.len(), args.len() + 1, "{args:?}");
        }
    }

    #[test]
    fn a_crate_whose_bitcode_is_wanted_stays_on_llvm() {
        // What cargo passes under `lto = "fat"` or `"thin"`: the final crate `-C lto=...`, a library LTO reads
        // `-C linker-plugin-lto`, and one it also links neither flag, so rustc embeds bitcode by default.
        for lto in [
            os(&["--crate-name", "bin", "src/main.rs", "-C", "lto=fat"]),
            os(&["--crate-name", "bin", "src/main.rs", "-C", "lto"]),
            compile(&["-C", "lto=thin"]),
            os(&["--crate-name", "dep", "src/lib.rs", "-C", "linker-plugin-lto"]),
            os(&["--crate-name", "dep", "src/lib.rs"]),
            compile(&["-C", "embed-bitcode=yes"]),
        ] {
            assert!(!on_cranelift(&lto), "{lto:?}");
        }
        for no_lto in [
            compile(&["-C", "lto=off"]),
            compile(&["-C", "lto=no", "-C", "linker-plugin-lto=n"]),
            compile(&["-C", "lto=fat", "-C", "lto=false"]),
            // cargo's target query: nothing is compiled.
            os(&["-", "--crate-name", "___", "--print=file-names", "--crate-type", "bin", "--print=cfg"]),
        ] {
            assert!(on_cranelift(&no_lto), "{no_lto:?}");
        }
    }

    #[test]
    fn argument_files_are_read_as_rustc_reads_them() {
        let files = |path: &Path| match path.to_str()? {
            "opt" => Some("--crate-name\nx\n-C\nopt-level=2\n".to_owned()),
            "o0" => Some("-C\r\nopt-level=0\r\n".to_owned()),
            "backend" => Some("-Z\ncodegen-backend=llvm\n".to_owned()),
            "nested" => Some("@opt\n".to_owned()),
            _ => None,
        };
        let wrap = |args: &[&str]| {
            let args = compile(args);
            wrap_args(&args, Path::new("/b/lib.so"), Mode::Mixed, files).len() == args.len() + 1
        };
        assert!(!wrap(&["@opt"]));
        assert!(wrap(&["@opt", "@o0"]), "the last one counts, also across files");
        assert!(!wrap(&["@o0", "-O"]));
        assert!(!wrap(&["@backend"]), "a backend named in a file");
        assert!(wrap(&["@nested"]), "rustc doesn't expand an @ inside a file");
        assert!(wrap(&["@missing"]), "rustc fails on it; nothing to read");
        assert!(wrap(&["@shell:opt"]), "a shell-quoted file is not read");
    }

    #[test]
    fn each_mode_has_its_own_target_directory_and_flag() {
        for m in [Mode::Mixed, Mode::AllCranelift] {
            assert_eq!(Mode::from_flag(m.flag()), Some(m));
        }
        for (value, mode) in [("1", Mode::AllCranelift), ("TRUE", Mode::AllCranelift), ("off", Mode::Mixed), ("", Mode::Mixed)] {
            assert_eq!(Mode::from_flag(value), Some(mode), "{value}");
        }
        assert_eq!(Mode::from_flag("2"), None);
        assert_ne!(Mode::Mixed.target_dir(), Mode::AllCranelift.target_dir());
        assert_eq!(Mode::AllCranelift.target_dir(), "target/brrrlift", "what brrrlift always used for every crate on Cranelift");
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
    fn the_smoke_program_catches_a_panic_where_it_unwinds() {
        assert!(unwinds("x86_64-unknown-linux-gnu") && unwinds("aarch64-unknown-linux-gnu"));
        assert!(!unwinds("x86_64-pc-windows-msvc") && !unwinds("aarch64-apple-darwin"));
        assert!(smoke_program(true).contains("catch_unwind"));
        assert!(!smoke_program(false).contains("catch_unwind"));
        assert!(smoke_program(false).contains("println!(\"brrr {}\", 6 * 7)"));
    }

    #[test]
    fn own_arguments_are_told_from_a_rustc_path() {
        assert!(is_own_argument(OsStr::new("cargo")));
        assert!(is_own_argument(OsStr::new("--version")));
        assert!(!is_own_argument(OsStr::new("/home/u/.rustup/toolchains/1.99.1/bin/rustc")));
        assert!(!is_own_argument(OsStr::new("rustc")));
        assert!(!is_own_argument(OsStr::new("clippy-driver")));
    }
}
