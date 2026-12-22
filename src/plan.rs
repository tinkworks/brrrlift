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

/// The rustc arguments a wrapper passes on: the same, plus `-Zcodegen-backend=<backend>`. A version query
/// is left alone, and so is a command line that already names a backend.
pub(crate) fn wrap_args(args: &[OsString], backend: &Path) -> Vec<OsString> {
    let names_backend = args.iter().any(|a| a.as_encoded_bytes().starts_with(b"-Zcodegen-backend"));
    let asks_version = args.iter().any(|a| a == "-vV" || a == "-V" || a == "--version");
    let mut out = args.to_vec();
    if !names_backend && !asks_version {
        let mut flag = OsString::from("-Zcodegen-backend=");
        flag.push(backend.as_os_str());
        out.push(flag);
    }
    out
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

    #[test]
    fn the_wrapper_adds_the_backend_once_and_not_to_version_queries() {
        let backend = Path::new("/b/lib.so");
        let args: Vec<OsString> = ["--crate-name", "x", "src/lib.rs"].map(OsString::from).to_vec();
        let wrapped = wrap_args(&args, backend);
        assert_eq!(wrapped.last().unwrap(), "-Zcodegen-backend=/b/lib.so");
        assert_eq!(wrapped.len(), 4);
        assert_eq!(wrap_args(&wrapped, backend), wrapped);
        let version = vec![OsString::from("-vV")];
        assert_eq!(wrap_args(&version, backend), version);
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
