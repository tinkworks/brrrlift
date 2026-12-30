//! Runs the built binary the way CI does. Unix only past `--version`: a fake rustc and cargo are shell
//! scripts, and releases are served from `file://` URLs through curl.

use std::process::Command;

#[test]
fn prints_its_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_brrrlift")).arg("--version").output().expect("run brrrlift");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), concat!("brrrlift ", env!("CARGO_PKG_VERSION")));
}

#[cfg(unix)]
mod unix {
    use std::fmt::Write as _;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};

    use sha2::{Digest, Sha256};

    const COMMIT: &str = "58cf8f9c35b355199727627d07ae34a4e2846d67";
    const HOST: &str = "x86_64-unknown-linux-gnu";
    const ASSET: &str = "librustc_codegen_cranelift-x86_64-unknown-linux-gnu.so";

    /// A scratch directory with a fake rustc for `release`, and a home for brrrlift.
    struct World {
        dir: PathBuf,
    }

    impl World {
        fn new(name: &str, release: &str) -> Self {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("home")).unwrap();
            let rustc = format!(
                "#!/bin/sh\n[ \"$1\" = -vV ] && printf 'rustc {release}\\ncommit-hash: {COMMIT}\\nhost: {HOST}\\nrelease: {release}\\n' && exit 0\n\
                 echo \"BOOTSTRAP=$RUSTC_BOOTSTRAP ARGS=$*\"\n"
            );
            script(&dir.join("rustc"), &rustc);
            script(
                &dir.join("cargo"),
                "#!/bin/sh\necho \"JOBS=${CARGO_BUILD_JOBS-unset} WRAPPER=$RUSTC_WRAPPER BACKEND=$BRRRLIFT_BACKEND TARGET=$CARGO_TARGET_DIR ALL=$BRRRLIFT_ALL_CRANELIFT ARGS=$*\"\nexit 3\n",
            );
            fake_cgroup(&dir.join("sys"), 3 << 30);
            fs::create_dir_all(dir.join("cargo-home")).unwrap();
            Self { dir }
        }

        fn run(&self, args: &[&str]) -> Output {
            self.run_with_path(args, &std::env::var("PATH").unwrap())
        }

        fn run_with_path(&self, args: &[&str], path: &str) -> Output {
            self.command(args, path).output().unwrap()
        }

        fn command(&self, args: &[&str], path: &str) -> Command {
            let mut c = Command::new(env!("CARGO_BIN_EXE_brrrlift"));
            c.args(args)
                .env("PATH", path)
                .env("RUSTC", self.dir.join("rustc"))
                .env("CARGO", self.dir.join("cargo"))
                .env("BRRRLIFT_HOME", self.dir.join("home"))
                .env("BRRRLIFT_RELEASES", format!("file://{}", self.dir.join("releases").display()))
                .env("BRRRLIFT_TEST_SYSROOT", self.dir.join("sys"))
                .env("CARGO_HOME", self.dir.join("cargo-home"))
                .current_dir(&self.dir)
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("CARGO_BUILD_JOBS")
                .env_remove("BRRRLIFT_MEMORY_BUDGET")
                .env_remove("RUSTC_WRAPPER")
                .env_remove("BRRRLIFT_BACKEND")
                .env_remove("BRRRLIFT_ALL_CRANELIFT");
            c
        }

        /// A release `rustc-1.99.1` holding `bytes`, with `sum` as its SHA-256 line.
        fn release(&self, bytes: &[u8], sum: &str) {
            self.release_as("rustc-1.99.1", bytes, sum);
        }

        fn release_as(&self, name: &str, bytes: &[u8], sum: &str) {
            let tag = self.dir.join("releases").join(name);
            fs::create_dir_all(&tag).unwrap();
            fs::write(tag.join(ASSET), bytes).unwrap();
            fs::write(tag.join("SHA256SUMS"), format!("{sum}  {ASSET}\n")).unwrap();
        }

        /// Where `brrrlift install` puts the backend of release `tag`.
        fn installed_from(&self, tag: &str) -> PathBuf {
            self.dir.join("home").join(format!("1.99.1-{}", &COMMIT[..9])).join(HOST).join(tag).join("librustc_codegen_cranelift.so")
        }

        fn installed(&self) -> PathBuf {
            self.installed_from("rustc-1.99.1")
        }
    }

    /// Pretend `/proc` and `/sys` under `root`: a cgroup v2 `job` under a parent `ci` whose memory.max is `limit`,
    /// nothing in use, a machine with 64 GiB available.
    fn fake_cgroup(root: &Path, limit: u64) {
        let files = [
            ("proc/self/cgroup", "0::/ci/job\n".to_owned()),
            ("proc/self/mountinfo", "30 23 0:26 / /sys/fs/cgroup rw - cgroup2 cgroup2 rw\n".to_owned()),
            ("proc/meminfo", "MemTotal: 134217728 kB\nMemAvailable: 67108864 kB\n".to_owned()),
            ("sys/fs/cgroup/ci/memory.max", format!("{limit}\n")),
            ("sys/fs/cgroup/ci/memory.current", "0\n".to_owned()),
            ("sys/fs/cgroup/ci/memory.stat", "anon 0\ninactive_file 0\n".to_owned()),
            ("sys/fs/cgroup/ci/job/memory.max", "max\n".to_owned()),
            ("sys/fs/cgroup/ci/job/memory.events", "oom 0\noom_kill 0\n".to_owned()),
        ];
        for (path, text) in files {
            let p = root.join(path);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
    }

    fn script(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().fold(String::new(), |mut s, b| {
            write!(s, "{b:02x}").unwrap();
            s
        })
    }

    fn text(out: &[u8]) -> String {
        String::from_utf8_lossy(out).into_owned()
    }

    #[test]
    fn no_backend_is_exit_2() {
        let w = World::new("no_backend", "1.99.1");
        for args in [&["path"][..], &["env", "--all-cranelift"], &["cargo", "--all-cranelift", "build"]] {
            let out = w.run(args);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(text(&out.stderr).contains("no backend for rustc 1.99.1"), "{}", text(&out.stderr));
        }
    }

    #[test]
    fn install_checks_the_sum_then_path_env_and_cargo_use_it() {
        let w = World::new("install", "1.99.1");
        let bytes = b"not really a backend";
        w.release(bytes, &sha256(bytes));
        let out = w.run(&["install"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(fs::read(w.installed()).unwrap(), bytes);

        let out = w.run(&["path"]);
        assert_eq!(text(&out.stdout).trim(), w.installed().display().to_string());

        let env = text(&w.run(&["env", "--all-cranelift"]).stdout);
        assert!(env.contains(&format!("BRRRLIFT_BACKEND={}", w.installed().display())), "{env}");
        assert!(env.contains("CARGO_TARGET_DIR=target/brrrlift\n"), "{env}");
        assert!(env.contains("BRRRLIFT_ALL_CRANELIFT=1\n"), "{env}");
        assert!(env.contains(&format!("BRRRLIFT_LEDGER={}", w.dir.join("target/brrrlift/.brrrlift-ledger").display())), "{env}");

        // cargo's own exit code comes back.
        let out = w.run(&["cargo", "--all-cranelift", "build", "--release"]);
        assert_eq!(out.status.code(), Some(3));
        let said = text(&out.stdout);
        assert!(said.contains(&format!("WRAPPER={}", env!("CARGO_BIN_EXE_brrrlift"))), "{said}");
        assert!(said.contains("TARGET=target/brrrlift ALL=1 ARGS=build --release"), "{said}");
    }

    /// Builds 1 to `n` of 1.99.1, each with its own bytes.
    fn builds(w: &World, n: u32) {
        for build in 1..=n {
            let bytes = format!("build {build}").into_bytes();
            let tag = if build == 1 { "rustc-1.99.1".to_owned() } else { format!("rustc-1.99.1-{build}") };
            w.release_as(&tag, &bytes, &sha256(&bytes));
        }
    }

    #[test]
    fn install_picks_the_newest_build_unless_told_which() {
        let w = World::new("newest_build", "1.99.1");
        builds(&w, 3);
        let out = w.run(&["install"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(fs::read(w.installed_from("rustc-1.99.1-3")).unwrap(), b"build 3");
        assert!(!w.installed_from("rustc-1.99.1-2").exists());
        // `path` takes the newest installed, or the one named.
        assert_eq!(text(&w.run(&["path"]).stdout).trim(), w.installed_from("rustc-1.99.1-3").display().to_string());

        let out = w.run(&["install", "--tag", "rustc-1.99.1"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(fs::read(w.installed()).unwrap(), b"build 1");
        // Installing an old build does not make it the default, and the newer file is untouched.
        assert_eq!(text(&w.run(&["path"]).stdout).trim(), w.installed_from("rustc-1.99.1-3").display().to_string());
        assert_eq!(fs::read(w.installed_from("rustc-1.99.1-3")).unwrap(), b"build 3");
        let pinned = w.run(&["path", "--tag", "rustc-1.99.1"]);
        assert_eq!(text(&pinned.stdout).trim(), w.installed().display().to_string());
        let env = text(&w.run(&["env", "--all-cranelift", "--tag", "rustc-1.99.1"]).stdout);
        assert!(env.contains(&format!("BRRRLIFT_BACKEND={}", w.installed().display())), "{env}");
        // A build that is not installed is exit 2.
        assert_eq!(w.run(&["path", "--tag", "rustc-1.99.1-2"]).status.code(), Some(2));
    }

    #[test]
    fn a_tag_of_another_compiler_is_refused() {
        let w = World::new("foreign_tag", "1.99.1");
        builds(&w, 2);
        for tag in ["rustc-1.100.1", "rustc-1.99.1-1", "../rustc-1.99.1", "latest"] {
            let out = w.run(&["install", "--tag", tag]);
            assert_eq!(out.status.code(), Some(1), "{tag}");
            assert!(text(&out.stderr).contains("not a release of rustc 1.99.1's backend"), "{}", text(&out.stderr));
        }
    }

    #[test]
    fn a_release_that_is_still_a_draft_is_not_offered() {
        // A draft has no download URL: build 3 is half up and shows no SHA256SUMS yet, so build 2 is the newest.
        let w = World::new("draft", "1.99.1");
        builds(&w, 2);
        let half = w.dir.join("releases").join("rustc-1.99.1-3");
        fs::create_dir_all(&half).unwrap();
        fs::write(half.join(ASSET), b"half").unwrap();
        let out = w.run(&["install"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(fs::read(w.installed_from("rustc-1.99.1-2")).unwrap(), b"build 2");
    }

    #[test]
    fn a_failed_request_is_an_error_not_a_missing_build() {
        // A curl that answers 503 for build 3's SHA256SUMS: build 2 must not be installed in its place.
        let w = World::new("outage", "1.99.1");
        builds(&w, 3);
        fs::create_dir_all(w.dir.join("bin")).unwrap();
        script(
            &w.dir.join("bin/curl"),
            "#!/bin/sh\ncase \"$*\" in *-3/SHA256SUMS*) printf 503; exit 0 ;; esac\nexec /usr/bin/curl \"$@\"\n",
        );
        let path = format!("{}:{}", w.dir.join("bin").display(), std::env::var("PATH").unwrap());
        let out = w.run_with_path(&["install"], &path);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("HTTP 503"), "{}", text(&out.stderr));
        assert!(!w.installed_from("rustc-1.99.1-2").exists() && !w.installed_from("rustc-1.99.1-3").exists());
    }

    #[test]
    fn a_503_on_a_named_tag_is_exit_1_not_a_missing_release() {
        let w = World::new("outage_tag", "1.99.1");
        builds(&w, 1);
        fs::create_dir_all(w.dir.join("bin")).unwrap();
        script(&w.dir.join("bin/curl"), "#!/bin/sh\nprintf 503\nexit 0\n");
        let path = format!("{}:{}", w.dir.join("bin").display(), std::env::var("PATH").unwrap());
        let out = w.run_with_path(&["install", "--tag", "rustc-1.99.1"], &path);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("HTTP 503"), "{}", text(&out.stderr));
        // A tag that is not there is still exit 2.
        assert_eq!(w.run(&["install", "--tag", "rustc-1.99.1-9"]).status.code(), Some(2));
    }

    #[test]
    fn a_normal_install_prints_nothing_about_the_build_it_did_not_find() {
        let w = World::new("quiet", "1.99.1");
        builds(&w, 2);
        let out = w.run(&["install"]);
        assert!(out.status.success());
        assert_eq!(text(&out.stderr), "", "the probe past the newest build is not a failure");
    }

    #[test]
    fn a_wrong_sum_installs_nothing() {
        let w = World::new("wrong_sum", "1.99.1");
        w.release(b"tampered", &"0".repeat(64));
        let out = w.run(&["install"]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("SHA-256 is"), "{}", text(&out.stderr));
        assert!(!w.installed().exists());
    }

    #[test]
    fn a_missing_release_or_a_nightly_is_exit_2() {
        let w = World::new("missing_release", "1.99.1");
        assert_eq!(w.run(&["install"]).status.code(), Some(2));
        let n = World::new("nightly", "1.103.0-nightly");
        let out = n.run(&["install"]);
        assert_eq!(out.status.code(), Some(2));
        assert!(text(&out.stderr).contains("run `brrrlift build`"), "{}", text(&out.stderr));
    }

    /// brrrlift as `brrrlift cargo` or `env` runs, with the fake cargo and rustc, `all` in `BRRRLIFT_ALL_CRANELIFT`
    /// (`None`: unset) and `target` in `CARGO_TARGET_DIR`.
    fn as_cargo(w: &World, args: &[&str], all: Option<&str>, target: Option<&str>) -> Output {
        let mut c = w.command(args, &std::env::var("PATH").unwrap());
        if let Some(a) = all {
            c.env("BRRRLIFT_ALL_CRANELIFT", a);
        }
        if let Some(t) = target {
            c.env("CARGO_TARGET_DIR", t);
        }
        c.output().unwrap()
    }

    #[test]
    fn by_default_every_crate_stays_on_llvm_and_brrrlift_says_so() {
        // No backend installed: the default needs none.
        let w = World::new("default_llvm", "1.99.1");
        let me = env!("CARGO_BIN_EXE_brrrlift");
        // Empty is what a workflow's `${{ ... }}` without a value sets.
        for all in [None, Some("0"), Some("false"), Some("")] {
            let out = as_cargo(&w, &["cargo", "build"], all, None);
            assert_eq!(out.status.code(), Some(3), "cargo's own code: {}", text(&out.stderr));
            // The wrapper is brrrlift's, for the memory waits, with no backend; cargo's own target directory.
            assert!(text(&out.stdout).contains(&format!("WRAPPER={me} BACKEND= TARGET= ALL=0 ARGS=build")), "{}", text(&out.stdout));
            assert!(text(&out.stderr).contains("every crate on LLVM"), "{}", text(&out.stderr));
        }
        assert!(!w.dir.join("target/brrrlift").exists(), "brrrlift's Cranelift directory is not used");
        let mut c = w.command(&["env"], &std::env::var("PATH").unwrap());
        let out = c.env("RUSTC_WRAPPER", "sccache").output().unwrap();
        let env = text(&out.stdout);
        assert!(out.status.success(), "{}", text(&out.stderr));
        for want in
            ["BRRRLIFT_BACKEND=\n", "BRRRLIFT_ALL_CRANELIFT=0\n", "BRRRLIFT_INNER_WRAPPER=sccache\n", &format!("RUSTC_WRAPPER={me}\n")]
        {
            assert!(env.contains(want), "{want} in {env}");
        }
        assert!(!env.contains("CARGO_TARGET_DIR"), "{env}");
        assert!(text(&out.stderr).contains("every crate on LLVM"), "{}", text(&out.stderr));
    }

    #[test]
    fn all_cranelift_builds_in_its_own_target_directory_and_tells_the_wrapper() {
        let w = World::new("all_cranelift", "1.99.1");
        let bytes = b"not really a backend";
        w.release(bytes, &sha256(bytes));
        assert!(w.run(&["install"]).status.success());
        for (args, all) in
            [(&["cargo", "--all-cranelift", "build"][..], None), (&["cargo", "build"], Some("1")), (&["cargo", "build"], Some("true"))]
        {
            let said = text(&as_cargo(&w, args, all, None).stdout);
            assert!(said.contains("TARGET=target/brrrlift ALL=1 ARGS=build"), "{args:?} {all:?}: {said}");
        }
        assert_eq!(fs::read_to_string(w.dir.join("target/brrrlift/brrrlift-mode")).unwrap(), "all-cranelift\n");
        // A value that is neither: an error, and cargo never runs.
        let out = as_cargo(&w, &["cargo", "build"], Some("fast"), None);
        assert!(!out.status.success() && text(&out.stdout).is_empty(), "cargo never ran: {}", text(&out.stdout));
        assert!(text(&out.stderr).contains("fast"), "{}", text(&out.stderr));
    }

    #[test]
    fn a_target_directory_of_your_own_holds_one_mode() {
        let w = World::new("own_target", "1.99.1");
        let bytes = b"not really a backend";
        w.release(bytes, &sha256(bytes));
        assert!(w.run(&["install"]).status.success());
        let cargo = |args: &[&str], target: Option<&str>| as_cargo(&w, args, None, target);
        // The fake cargo exits 3: the claim comes first, and a refusal is brrrlift's 1 before cargo runs.
        assert_eq!(cargo(&["cargo", "build"], Some("mine")).status.code(), Some(3));
        let out = cargo(&["cargo", "--all-cranelift", "build"], Some("mine"));
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("mine holds a build in mode llvm, not all-cranelift"), "{}", text(&out.stderr));
        assert!(text(&out.stdout).is_empty(), "cargo never ran: {}", text(&out.stdout));
        assert_eq!(cargo(&["cargo", "build"], Some("mine")).status.code(), Some(3), "the same mode again is fine");
        // The other way round.
        assert_eq!(cargo(&["cargo", "--all-cranelift", "build"], Some("clif")).status.code(), Some(3));
        let out = cargo(&["cargo", "build"], Some("clif"));
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("clif holds a build in mode all-cranelift, not llvm"), "{}", text(&out.stderr));
        // `--target-dir` is the directory cargo uses, over the variable; after `--`, it is the program's.
        assert_eq!(cargo(&["cargo", "--all-cranelift", "build", "--target-dir", "theirs"], Some("mine")).status.code(), Some(3));
        assert_eq!(cargo(&["cargo", "build", "--target-dir=theirs"], None).status.code(), Some(1));
        assert_eq!(cargo(&["cargo", "--all-cranelift", "run", "--", "--target-dir", "mine"], Some("theirs")).status.code(), Some(3));
        // What compiles nothing neither marks a directory nor is refused: `cargo clean` is what the refusal advises.
        assert_eq!(cargo(&["cargo", "--version"], Some("untouched")).status.code(), Some(3));
        assert!(!w.dir.join("untouched").exists());
        assert_eq!(cargo(&["cargo", "clean"], Some("clif")).status.code(), Some(3));
        // An empty name is cargo's to refuse; nothing is written here.
        assert_eq!(cargo(&["cargo", "build"], Some("")).status.code(), Some(3));
        assert!(!w.dir.join("brrrlift-mode").exists());
        // A file left half written by a stop is no claim of either mode.
        fs::create_dir_all(w.dir.join("half")).unwrap();
        fs::write(w.dir.join("half/brrrlift-mode"), "").unwrap();
        let out = cargo(&["cargo", "build"], Some("half"));
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    }

    #[test]
    fn a_tag_without_all_cranelift_is_an_error() {
        let w = World::new("tag_llvm", "1.99.1");
        for args in [&["cargo", "--tag", "rustc-1.99.1-2", "build"][..], &["env", "--tag", "rustc-1.99.1-2"]] {
            let out = w.run(args);
            assert_eq!(out.status.code(), Some(1), "{args:?}");
            assert!(text(&out.stderr).contains("--all-cranelift"), "{}", text(&out.stderr));
            assert!(text(&out.stdout).is_empty(), "cargo never ran: {}", text(&out.stdout));
        }
    }

    /// Inside `brrrlift env`'s environment, brrrlift as its own inner wrapper would start itself without end.
    #[test]
    fn brrrlift_is_never_its_own_inner_wrapper() {
        let w = World::new("inner", "1.99.1");
        let me = env!("CARGO_BIN_EXE_brrrlift");
        for (wrapper, inner, want) in [
            (me, "sccache", "sccache"),
            ("/another/copy/of/brrrlift", "sccache", "sccache"),
            (me, me, ""),
            (me, "", ""),
            // The caller's own, set after brrrlift's: what brrrlift ran inside before doesn't count.
            ("sccache", "old", "sccache"),
            ("", "old", ""),
        ] {
            let mut c = w.command(&["env"], &std::env::var("PATH").unwrap());
            let out = c.env("RUSTC_WRAPPER", wrapper).env("BRRRLIFT_INNER_WRAPPER", inner).output().unwrap();
            let env = text(&out.stdout);
            assert!(env.contains(&format!("BRRRLIFT_INNER_WRAPPER={want}\n")), "{wrapper} {inner}: {env}");
        }
    }

    /// A workspace `ws` of `root` and its member `dep`, with nothing else in them, under a fresh `name`.
    fn small_workspace(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        let package = |name| format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n");
        for (path, contents) in [
            ("ws/Cargo.toml", package("root") + "[workspace]\nmembers = [\"dep\"]\n"),
            ("ws/src/lib.rs", String::new()),
            ("ws/dep/Cargo.toml", package("dep")),
            ("ws/dep/src/lib.rs", String::new()),
        ] {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        dir
    }

    /// `program` in `cwd` with none of cargo's or brrrlift's directories and settings from outside.
    fn clean_command(program: &str, args: &[&str], cwd: &Path) -> Command {
        let mut c = Command::new(program);
        c.args(args).current_dir(cwd);
        for name in [
            "BRRRLIFT_ALL_CRANELIFT",
            "BRRRLIFT_BACKEND",
            "BRRRLIFT_INNER_WRAPPER",
            "BRRRLIFT_LEDGER",
            "BRRRLIFT_MEMORY_BUDGET",
            "CARGO_BUILD_BUILD_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "CARGO_TARGET_DIR",
            "RUSTC_WRAPPER",
        ] {
            c.env_remove(name);
        }
        c
    }

    /// cargo deletes a directory named to it only with the `CACHEDIR.TAG` it writes when it makes the directory itself:
    /// brrrlift, which makes it first, must write it too.
    #[test]
    fn cargo_cleans_a_target_directory_that_brrrlift_made() {
        let dir = small_workspace("cachedir_tag");
        let ws = dir.join("ws");
        let out = clean_command(env!("CARGO_BIN_EXE_brrrlift"), &["cargo", "build"], &ws)
            .env("CARGO_TARGET_DIR", "a/own")
            .env("BRRRLIFT_HOME", dir.join("home"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(fs::read_to_string(ws.join("a/own/brrrlift-mode")).unwrap(), "llvm\n");
        assert_eq!(fs::read_dir(ws.join("a")).unwrap().count(), 1, "no scratch directory left");
        if cfg!(target_os = "macos") {
            let out = Command::new("/usr/bin/xattr").arg(ws.join("a/own")).output().unwrap();
            assert!(text(&out.stdout).contains("com_apple_backup_excludeItem"), "Time Machine leaves it out, as cargo's own");
        }
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = clean_command(&cargo, &["clean", "--target-dir", "a/own"], &ws).output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(!ws.join("a/own").exists());
    }

    /// The ledger is where the build is, from any folder of the workspace, so a peak recorded once is found again.
    #[test]
    fn the_ledger_is_in_the_target_directory_cargo_uses() {
        let dir = small_workspace("ledger_place");
        let ws = dir.join("ws");
        let said = |args: &[&str], cwd: &Path, var: Option<(&str, &Path)>| -> String {
            let mut c = clean_command(env!("CARGO_BIN_EXE_brrrlift"), args, cwd);
            c.env("BRRRLIFT_HOME", dir.join("home")).env("BRRRLIFT_MEMORY_BUDGET", "4GiB");
            let out = c.envs(var).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
            text(&out.stdout)
        };
        said(&["cargo", "build"], &ws.join("dep"), None);
        assert!(ws.join("target/.brrrlift-ledger").is_dir());
        assert!(!ws.join("dep/target").exists(), "none in the member's folder");
        let env = said(&["env"], &ws.join("dep"), Some(("CARGO_BUILD_TARGET_DIR", &dir.join("configured"))));
        assert!(env.contains(&format!("BRRRLIFT_LEDGER={}\n", dir.join("configured/.brrrlift-ledger").display())), "{env}");
        // The flag, and a workspace named from outside it, where `cargo metadata` needs the same argument.
        said(&["cargo", "build", "--target-dir", "flag"], &ws, None);
        assert!(ws.join("flag/.brrrlift-ledger").is_dir());
        fs::create_dir_all(dir.join("elsewhere")).unwrap();
        fs::remove_dir_all(ws.join("target")).unwrap();
        said(&["cargo", "build", "--manifest-path", "../ws/Cargo.toml"], &dir.join("elsewhere"), None);
        assert!(ws.join("target/.brrrlift-ledger").is_dir());
        assert_eq!(fs::read_dir(dir.join("elsewhere")).unwrap().count(), 0);
    }

    #[test]
    fn without_a_workspace_the_ledger_is_under_brrrlifts_home() {
        // The fake cargo knows no `metadata`.
        let w = World::new("ledger_home", "1.99.1");
        let mut c = w.command(&["env"], &std::env::var("PATH").unwrap());
        let env = text(&c.env("BRRRLIFT_MEMORY_BUDGET", "4GiB").output().unwrap().stdout);
        assert!(env.contains(&format!("BRRRLIFT_LEDGER={}\n", w.dir.join("home/ledger").display())), "{env}");
    }

    /// Runs brrrlift as cargo runs a `RUSTC_WRAPPER`, around the fake rustc, with `all` in `BRRRLIFT_ALL_CRANELIFT`
    /// (`None`: unset) and `args` after the rustc; returns the arguments the rustc got.
    fn as_wrapper(w: &World, all: Option<&str>, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_brrrlift"));
        c.arg(w.dir.join("rustc"))
            .args(args)
            .current_dir(&w.dir)
            .env("BRRRLIFT_BACKEND", "/b/lib.so")
            .env_remove("BRRRLIFT_INNER_WRAPPER")
            .env_remove("RUSTC_BOOTSTRAP");
        match all {
            Some(a) => c.env("BRRRLIFT_ALL_CRANELIFT", a),
            None => c.env_remove("BRRRLIFT_ALL_CRANELIFT"),
        };
        c.output().unwrap()
    }

    #[test]
    fn as_rustc_wrapper_it_keeps_lto_crates_on_llvm() {
        let w = World::new("wrapper_mode", "1.99.1");
        let clif = "-Zcodegen-backend=/b/lib.so";
        let o2 = ["--crate-name", "x", "lib.rs", "-C", "opt-level=2", "-C", "embed-bitcode=no"];
        let lto = ["--crate-name", "x", "main.rs", "-C", "lto=fat"];
        let said = |all, args: &[&str]| {
            let out = as_wrapper(&w, all, args);
            assert!(out.status.success(), "{}", text(&out.stderr));
            text(&out.stdout)
        };
        assert!(said(Some("1"), &o2).contains(clif), "optimized or not");
        assert!(said(None, &o2).contains(clif), "unset is what an older `brrrlift env` meant: every crate");
        assert!(!said(Some("1"), &lto).contains(clif));
        assert!(said(Some("0"), &o2).starts_with("BOOTSTRAP= ARGS="), "no backend, so no `-Z` and no bootstrap");
        assert!(said(Some("1"), &lto).starts_with("BOOTSTRAP= ARGS="), "the same for a crate LTO reads");
        assert!(said(Some("1"), &o2).starts_with("BOOTSTRAP=1 ARGS="));
        // What cargo writes to a file when the command line is too long.
        fs::write(w.dir.join("args"), "--crate-name\nx\n-Clto=thin\n").unwrap();
        let out = said(Some("1"), &["@args", "main.rs"]);
        assert!(!out.contains(clif) && out.contains("ARGS=@args main.rs"), "the file is read, and passed on as it was: {out}");
        let out = as_wrapper(&w, Some("fast"), &o2);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("BRRRLIFT_ALL_CRANELIFT is fast"), "{}", text(&out.stderr));
        assert!(text(&out.stdout).is_empty(), "rustc never ran");
    }

    #[test]
    fn as_rustc_wrapper_it_names_the_backend_in_rustcs_version() {
        let w = World::new("wrapper_version", "1.99.1");
        fs::write(w.dir.join("lib.so"), "a backend").unwrap();
        let ask = |all: &str, backend: &str, args: &[&str]| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_brrrlift"));
            c.args(args).current_dir(&w.dir).env("BRRRLIFT_BACKEND", backend).env("BRRRLIFT_ALL_CRANELIFT", all);
            c.env_remove("BRRRLIFT_INNER_WRAPPER").output().unwrap()
        };
        let plain = text(&Command::new(w.dir.join("rustc")).arg("-vV").output().unwrap().stdout);
        let named = format!("{plain}brrrlift-backend: {}\n", sha256(b"a backend"));
        assert_eq!(text(&ask("1", "lib.so", &["./rustc", "-vV"]).stdout), named);
        // As `cargo clippy` asks, through clippy-driver.
        script(&w.dir.join("driver"), "#!/bin/sh\nexec \"$@\"\n");
        assert_eq!(text(&ask("1", "lib.so", &["./driver", "./rustc", "-vV"]).stdout), named);
        assert_eq!(text(&ask("0", "", &["./rustc", "-vV"]).stdout), plain, "LLVM's is rustc's own");
        // Without a backend to read cargo must not go on as if nothing changed.
        let out = ask("1", "gone.so", &["./rustc", "-vV"]);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(text(&out.stderr).contains("can't read the backend gone.so"), "{}", text(&out.stderr));
        // rustc's own failure comes back.
        script(&w.dir.join("rustc"), "#!/bin/sh\nexit 7\n");
        assert_eq!(ask("1", "lib.so", &["./rustc", "-vV"]).status.code(), Some(7));
    }

    /// A nightly cargo keeps a crate's file names from one nightly to the next unless told, and with them rustc's
    /// incremental files, which a new backend at the old path would reuse.
    #[test]
    fn a_nightly_cargo_is_told_to_keep_backends_apart() {
        for (release, apart) in [("1.99.1", false), ("1.103.0-nightly", true)] {
            let w = World::new(&format!("apart_{apart}"), release);
            let dir = w.dir.join("home").join(format!("{release}-{}", &COMMIT[..9])).join(HOST);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("librustc_codegen_cranelift.so"), "a backend").unwrap();
            let env = text(&w.run(&["env", "--all-cranelift"]).stdout);
            assert!(env.contains("CARGO_CACHE_RUSTC_INFO=0\n"), "{env}");
            assert_eq!(env.contains("CARGO_UNSTABLE_SEPARATE_NIGHTLIES=true\n"), apart, "{env}");
            assert!(!text(&w.run(&["env"]).stdout).contains("CARGO_CACHE_RUSTC_INFO"), "the default is plain cargo's");
        }
    }

    #[test]
    fn as_rustc_wrapper_it_adds_the_backend_and_bootstrap() {
        let w = World::new("wrapper", "1.99.1");
        let out = Command::new(env!("CARGO_BIN_EXE_brrrlift"))
            .arg(w.dir.join("rustc"))
            // A compile as cargo starts one outside LTO.
            .args(["--crate-name", "x", "lib.rs", "-C", "embed-bitcode=no"])
            .env("BRRRLIFT_BACKEND", "/b/lib.so")
            .env_remove("BRRRLIFT_INNER_WRAPPER")
            .env_remove("BRRRLIFT_ALL_CRANELIFT")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout).trim(), "BOOTSTRAP=1 ARGS=--crate-name x lib.rs -C embed-bitcode=no -Zcodegen-backend=/b/lib.so");
    }

    /// `tests/mixed-backends` copied to a fresh `name` under the scratch directory, so cargo's lock file and output
    /// stay there.
    fn mixed_workspace(name: &str) -> PathBuf {
        fn copy(from: &Path, to: &Path) {
            fs::create_dir_all(to).unwrap();
            for entry in fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &to.join(entry.file_name()));
                } else {
                    fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
                }
            }
        }
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mixed-backends"), &dir.join("ws"));
        dir
    }

    /// The real rustc's `release-commit9/host` directory under a brrrlift home, as `rustc -vV` in `dir` names it.
    fn real_rustc_dir(dir: &Path) -> PathBuf {
        let out = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())).arg("-vV").current_dir(dir).output().unwrap();
        let vv = text(&out.stdout);
        let field = |name: &str| vv.lines().find_map(|l| l.strip_prefix(name)).unwrap().trim().to_owned();
        let (release, commit, host) = (field("release: "), field("commit-hash: "), field("host: "));
        PathBuf::from(format!("{release}-{}", &commit[..9])).join(host)
    }

    /// Real cargo and rustc in `ws`, through a brrrlift with a pretend backend, and an inner wrapper that logs whether
    /// each crate got the backend flag, then drops it, so LLVM builds everything and no backend is needed.
    struct Switch {
        dir: PathBuf,
        ws: PathBuf,
    }

    impl Switch {
        fn new(dir: PathBuf) -> Self {
            let ws = dir.join("ws");
            let backend = dir
                .join("home")
                .join(real_rustc_dir(&ws))
                .join(format!("librustc_codegen_cranelift.{}", if cfg!(target_os = "macos") { "dylib" } else { "so" }));
            fs::create_dir_all(backend.parent().unwrap()).unwrap();
            fs::write(&backend, "never loaded").unwrap();
            script(
                &dir.join("log-and-drop"),
                "#!/bin/sh\nrustc=$1; shift\ncrate=; flag=llvm; prev=\n\
             for a in \"$@\"; do [ \"$prev\" = --crate-name ] && crate=$a; case $a in -Zcodegen-backend=*) flag=cranelift ;; esac; prev=$a; done\n\
             [ -n \"$crate\" ] && [ \"$crate\" != ___ ] && echo \"$crate $flag\" >>\"$LOG\"\n\
             for a in \"$@\"; do shift; case $a in -Zcodegen-backend=*) ;; *) set -- \"$@\" \"$a\" ;; esac; done\n\
             exec \"$rustc\" \"$@\"\n",
            );
            Self { dir, ws }
        }

        /// Puts another file in the place of the backend, as `brrrlift build` does.
        fn replace_backend(&self, bytes: &str) {
            let name = format!("librustc_codegen_cranelift.{}", if cfg!(target_os = "macos") { "dylib" } else { "so" });
            fs::write(self.dir.join("home").join(real_rustc_dir(&self.ws)).join(name), bytes).unwrap();
        }

        /// The default builds in cargo's configured directory (here `llvm`), `--all-cranelift` in `ws/target/brrrlift`.
        fn run(&self, args: &[&str]) -> Output {
            self.command(args).output().unwrap()
        }

        fn command(&self, args: &[&str]) -> Command {
            let mut c = clean_command(env!("CARGO_BIN_EXE_brrrlift"), args, &self.ws);
            c.env("BRRRLIFT_HOME", self.dir.join("home"))
                .env("RUSTC_WRAPPER", self.dir.join("log-and-drop"))
                .env("CARGO_BUILD_TARGET_DIR", self.dir.join("llvm"))
                .env("LOG", self.dir.join("log"));
            c
        }

        /// Which crates rustc compiled, and on which back end, sorted.
        fn build(&self, args: &[&str]) -> Vec<String> {
            let log = self.dir.join("log");
            let _ = fs::remove_file(&log);
            let out = self.run(&[&["cargo"], args, &["build", "--quiet"]].concat());
            assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
            let mut lines: Vec<String> = fs::read_to_string(&log).unwrap_or_default().lines().map(String::from).collect();
            lines.sort();
            lines
        }
    }

    /// Switching the mode must never reuse the other one's crates, nor compile its own again.
    #[test]
    fn switching_the_mode_rebuilds_what_it_must() {
        let s = Switch::new(mixed_workspace("switching"));
        let crates = ["build_script_build", "build_script_build", "opt", "plain", "pm_opt", "pm_plain", "run_o0", "run_o2"];
        let on = |backend: &str| crates.iter().map(|c| format!("{c} {backend}")).collect::<Vec<_>>();
        assert_eq!(s.build(&[]), on("llvm"), "the default");
        assert_eq!(s.build(&[]), [""; 0], "nothing to do");
        assert_eq!(s.build(&["--all-cranelift"]), on("cranelift"), "every crate again, none taken from the LLVM build");
        assert_eq!(s.build(&[]), [""; 0], "back: the LLVM build is still there, and still right");
        assert_eq!(s.build(&["--all-cranelift"]), [""; 0], "and so is the Cranelift one");
        // A command-line change is one cargo sees: `plain` (and its build script) and what depends on it are built
        // again; the proc macros and `opt`'s build script are not.
        let o2 = s.build(&["--all-cranelift", "--config", "profile.dev.package.plain.opt-level=2"]);
        assert_eq!(o2, ["build_script_build cranelift", "opt cranelift", "plain cranelift", "run_o0 cranelift", "run_o2 cranelift"]);
    }

    /// cargo can't see the backend: brrrlift must make it build again what another one compiled, and only then.
    #[test]
    fn another_backend_compiles_every_crate_again() {
        let s = Switch::new(small_workspace("new_backend"));
        let clif = || s.build(&["--all-cranelift"]);
        let every = ["root cranelift"];
        assert_eq!(clif(), every);
        assert_eq!(clif(), [""; 0], "the same backend: fresh");
        // At the same path, as a rebuild with `brrrlift build` is.
        s.replace_backend("rebuilt");
        assert_eq!(clif(), every);
        assert_eq!(clif(), [""; 0]);
        // The bytes count, not when they were written: a CI job installs the same backend anew beside its cached target.
        s.replace_backend("rebuilt");
        assert_eq!(clif(), [""; 0]);
        // At a path of its own, as `brrrlift install` puts a release's.
        let old = PathBuf::from(text(&s.run(&["path"]).stdout).trim());
        let release = real_rustc_dir(&s.ws).display().to_string();
        let tag = format!("rustc-{}", release.split('-').next().unwrap());
        let new = old.parent().unwrap().join(&tag).join(old.file_name().unwrap());
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        fs::write(&new, "installed").unwrap();
        assert_eq!(clif(), every);
        assert_eq!(clif(), [""; 0]);
        // The default loads no backend: nothing about one reaches its build.
        assert_eq!(s.build(&[]), ["root llvm"]);
        fs::write(&new, "installed again").unwrap();
        assert_eq!(s.build(&[]), [""; 0]);
    }

    /// cargo gives its locks up before it runs the tests, so nothing tells brrrlift that the programs of an older backend
    /// are in use: a new one must leave them.
    #[test]
    fn new_backends_remove_nothing_under_running_tests() {
        use std::io::{BufRead, BufReader, Read};

        let s = Switch::new(small_workspace("running_tests"));
        fs::create_dir_all(s.ws.join("tests")).unwrap();
        // The first program says that it runs, and runs until its stdin is closed; the second starts after it.
        let waits = "#[test]\nfn waits() {\n    println!(\"a runs\");\n    std::io::stdin().read_line(&mut String::new()).unwrap();\n}\n";
        fs::write(s.ws.join("tests/a.rs"), waits).unwrap();
        fs::write(s.ws.join("tests/b.rs"), "#[test]\nfn runs() {}\n").unwrap();
        let mut tests = s
            .command(&["cargo", "--all-cranelift", "test", "--quiet", "--tests", "--", "--nocapture"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(tests.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("a runs") {
            line.clear();
            assert!(out.read_line(&mut line).unwrap() > 0, "it ended first: {}", text(&tests.wait_with_output().unwrap().stderr));
        }
        let checks = ["2", "3", "4", "5"].map(|backend| {
            s.replace_backend(backend);
            s.run(&["cargo", "--all-cranelift", "check", "--quiet"])
        });
        drop(tests.stdin.take());
        out.read_to_string(&mut line).unwrap();
        let ended = tests.wait_with_output().unwrap();
        assert!(ended.status.success(), "{line}{}", text(&ended.stderr));
        for (n, out) in (2..).zip(checks) {
            assert!(out.status.success(), "{}", text(&out.stderr));
            assert!(text(&out.stderr).contains(&format!("may hold the crates of {n} backends")), "{}", text(&out.stderr));
        }
        // They don't pile up without a limit: a sixth is refused, each time, and compiles nothing.
        s.replace_backend("6");
        for _ in 0..2 {
            let out = s.run(&["cargo", "--all-cranelift", "check"]);
            let err = text(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{err}");
            assert!(err.contains("of 5 backends, and this one is new there") && !err.contains("Checking"), "{err}");
            assert!(err.contains("`brrrlift cargo --all-cranelift clean`"), "{err}");
        }
        // What compiles nothing still runs there, options before the command or not.
        for args in [&["pkgid"][..], &["-v", "locate-project"], &["fmt", "--version"]] {
            let out = s.run(&[&["cargo", "--all-cranelift"], args].concat());
            assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        }
        assert!(s.run(&["cargo", "--all-cranelift", "check", "--quiet", "--target-dir", "other"]).status.success());
        // Every backend's are there still, and nothing is said about one that built here before.
        s.replace_backend("2");
        let out = s.run(&["cargo", "--all-cranelift", "check"]);
        let err = text(&out.stderr);
        assert!(out.status.success() && !err.contains("Checking") && !err.contains("brrrlift:"), "{err}");
        // What it says to run does remove them, and the count starts again, for the refused one too.
        s.replace_backend("6");
        assert!(s.run(&["cargo", "--all-cranelift", "clean", "--quiet"]).status.success());
        assert!(!s.ws.join("target/brrrlift").exists());
        let out = s.run(&["cargo", "--all-cranelift", "check", "--quiet"]);
        let err = text(&out.stderr);
        assert!(out.status.success() && !err.contains("may hold"), "{err}");
    }

    #[test]
    fn old_backends_in_a_directory_of_your_own_are_said_with_the_command_that_removes_them() {
        let s = Switch::new(small_workspace("own_directory"));
        let check = || s.run(&["cargo", "--all-cranelift", "check", "--quiet", "--target-dir", "mine"]);
        assert!(!text(&check().stderr).contains("brrrlift:"), "a first backend has nothing to say");
        s.replace_backend("2");
        let err = text(&check().stderr);
        assert!(err.contains("mine may hold the crates of 2 backends: `brrrlift cargo --all-cranelift clean --target-dir mine`"), "{err}");
        assert!(s.run(&["cargo", "--all-cranelift", "clean", "--quiet", "--target-dir", "mine"]).status.success());
        assert!(!s.ws.join("mine").exists());
        // A list that can't be read is said, and the build goes on.
        fs::create_dir_all(s.ws.join("mine/brrrlift-backends")).unwrap();
        let out = check();
        assert!(out.status.success() && text(&out.stderr).contains("can't note the backend in mine"), "{}", text(&out.stderr));
    }

    /// cargo cleans no directory that `--target-dir` names and that it didn't make: the command that is named must work there,
    /// and say what else it removes.
    #[test]
    fn a_full_directory_that_was_there_before_can_be_cleaned_as_the_refusal_says() {
        let s = Switch::new(small_workspace("untagged_directory"));
        fs::create_dir_all(s.ws.join("mine")).unwrap();
        fs::write(s.ws.join("mine/notes"), "not cargo's").unwrap();
        let check = || s.run(&["cargo", "--all-cranelift", "check", "--quiet", "--target-dir", "mine"]);
        for n in 1..=6 {
            s.replace_backend(&n.to_string());
            let out = check();
            let err = text(&out.stderr);
            assert_eq!(out.status.code(), Some(i32::from(n == 6)), "{n}: {err}");
            let named =
                "`CARGO_TARGET_DIR=mine brrrlift cargo --all-cranelift clean` removes them all, and every other file in that directory";
            assert_eq!(err.contains(named), n > 1, "{n}: {err}");
        }
        let out = s.command(&["cargo", "--all-cranelift", "clean"]).env("CARGO_TARGET_DIR", "mine").output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(!s.ws.join("mine").exists());
        let out = check();
        assert!(out.status.success(), "{}", text(&out.stderr));
    }

    /// Pasted into a shell, the command cleans the directory that was built in: one with a space and a quote in its name, and
    /// one whose `CACHEDIR.TAG` is a symlink, which cargo takes for no tag.
    #[test]
    fn the_command_that_removes_old_backends_works_in_a_shell() {
        let s = Switch::new(small_workspace("pasted_command"));
        let mine = "it's my dir";
        let bin = Path::new(env!("CARGO_BIN_EXE_brrrlift")).parent().unwrap();
        let path = std::env::join_paths(
            std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
        )
        .unwrap();
        for (linked, start) in [(false, "brrrlift cargo "), (true, "CARGO_TARGET_DIR=")] {
            let check = |backend: &str| {
                s.replace_backend(backend);
                let out = s.run(&["cargo", "--all-cranelift", "check", "--quiet", "--target-dir", mine]);
                assert!(out.status.success(), "{}", text(&out.stderr));
                text(&out.stderr)
            };
            assert!(!check("1").contains("may hold"), "nothing is left from before");
            if linked {
                let tag = s.ws.join(mine).join("CACHEDIR.TAG");
                fs::rename(&tag, s.dir.join("tag")).unwrap();
                std::os::unix::fs::symlink(s.dir.join("tag"), &tag).unwrap();
            }
            let err = check("2");
            let named = err.split('`').nth(1).unwrap_or_default();
            assert!(named.starts_with(start), "{err}");
            let out =
                clean_command("sh", &["-c", named], &s.ws).env("BRRRLIFT_HOME", s.dir.join("home")).env("PATH", &path).output().unwrap();
            assert!(out.status.success(), "{named}: {}", text(&out.stderr));
            assert!(!s.ws.join(mine).exists(), "{named}");
        }
    }

    /// The command must find the compiler, its backend and the workspace that the build found.
    #[test]
    fn the_command_that_removes_old_backends_repeats_the_toolchain_and_the_manifest() {
        let s = Switch::new(small_workspace("named_command"));
        fs::create_dir_all(s.dir.join("bin")).unwrap();
        // `rustup run pinned rustc` is the real rustc, and cargo is told to use the same one.
        script(&s.dir.join("bin/rustup"), "#!/bin/sh\n[ \"$1 $2\" = 'run pinned' ] || exit 1\nshift 3\nexec \"$RUSTC\" \"$@\"\n");
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let sysroot = Command::new(rustc).args(["--print", "sysroot"]).current_dir(&s.ws).output().unwrap();
        let rustc = Path::new(text(&sysroot.stdout).trim()).join("bin/rustc");
        let path = std::env::join_paths(
            std::iter::once(s.dir.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
        )
        .unwrap();
        // From outside the workspace.
        let run = |args: &[&str]| s.command(args).current_dir(&s.dir).env("PATH", &path).env("RUSTC", &rustc).output().unwrap();
        let check = || run(&["cargo", "--toolchain", "pinned", "--all-cranelift", "check", "--quiet", "--manifest-path", "ws/Cargo.toml"]);
        let named = "brrrlift cargo --toolchain pinned --all-cranelift clean --manifest-path ws/Cargo.toml";
        for n in 1..=6 {
            s.replace_backend(&n.to_string());
            let out = check();
            let err = text(&out.stderr);
            assert_eq!(out.status.code(), Some(i32::from(n == 6)), "{n}: {err}");
            assert_eq!(err.contains(&format!("`{named}`")), n > 1, "{n}: {err}");
        }
        // As it is printed, it works, and the refused build goes on.
        let out = run(&named.split(' ').skip(1).collect::<Vec<_>>());
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(!s.dir.join("target/brrrlift").exists());
        let out = check();
        assert!(out.status.success(), "{}", text(&out.stderr));
    }

    /// The same through `brrrlift env`, whose output is often kept: the file that is there when cargo runs counts.
    #[test]
    fn another_backend_compiles_every_crate_again_with_an_env_printed_before() {
        let s = Switch::new(small_workspace("new_backend_env"));
        let env = text(&s.run(&["env", "--all-cranelift"]).stdout);
        let build = || {
            let log = s.dir.join("log");
            let _ = fs::remove_file(&log);
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let out = clean_command(&cargo, &["build", "--quiet"], &s.ws)
                .envs(env.lines().filter_map(|l| l.split_once('=')))
                .env("LOG", &log)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", text(&out.stderr));
            fs::read_to_string(&log).unwrap_or_default()
        };
        assert_eq!(build(), "root cranelift\n");
        assert_eq!(build(), "");
        s.replace_backend("rebuilt");
        assert_eq!(build(), "root cranelift\n");
        assert_eq!(build(), "");
    }

    /// With one build directory in cargo's config, the compiled crates of both modes would be in it.
    #[test]
    fn a_configured_build_directory_is_not_shared_between_the_modes() {
        let s = Switch::new(small_workspace("build_dir"));
        let ws = &s.ws;
        let on = |backend: &str| vec![format!("root {backend}")];
        // Without a configured build directory brrrlift sets none: a build script that runs cargo with a target
        // directory of its own would inherit it, and wait for the outer build's lock.
        let env = text(&s.run(&["env", "--all-cranelift"]).stdout);
        assert!(env.contains("CARGO_TARGET_DIR=") && !env.contains("CARGO_BUILD_BUILD_DIR"), "{env}");
        fs::create_dir_all(ws.join(".cargo")).unwrap();
        fs::write(ws.join(".cargo/config.toml"), "[build]\nbuild-dir = \"one-build-dir\"\n").unwrap();
        assert_eq!(s.build(&["--all-cranelift"]), on("cranelift"));
        assert!(!ws.join("one-build-dir").exists(), "the configured one is the LLVM build's");
        assert_eq!(s.build(&[]), on("llvm"), "none taken from the Cranelift build");
        assert!(ws.join("one-build-dir").is_dir());
        assert_eq!(s.build(&["--all-cranelift"]), [""; 0]);
        assert_eq!(s.build(&[]), [""; 0]);
        // Beside the configured one, at a path that isn't in its shortest form.
        let out = s.run(&["cargo", "--all-cranelift", "build", "--quiet", "--target-dir", "../ws/flag"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(ws.join("flag/debug/build").is_dir(), "the compiled crates are there too");
        assert!(s.run(&["cargo", "--all-cranelift", "clean", "--quiet"]).status.success());
        assert!(!ws.join("target/brrrlift").exists());
        assert_eq!(s.build(&[]), [""; 0], "the LLVM build is still there");
        // One on the command line wins over what brrrlift sets: refused.
        let out = s.run(&["cargo", "--all-cranelift", "build", "--config", "build.build-dir='mine'"]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("--config sets the build directory"), "{}", text(&out.stderr));
        assert!(!ws.join("mine").exists());
    }

    /// `brrrlift env` printed outside a workspace can't know of a configured build directory. It sets none, so that no
    /// build script waits for the build it is part of, and says so; one in the environment it does know.
    #[test]
    fn env_outside_a_workspace_sets_no_build_directory_and_says_so() {
        let w = World::new("env_outside", "1.99.1");
        let bytes = b"not really a backend";
        w.release(bytes, &sha256(bytes));
        assert!(w.run(&["install"]).status.success());
        // The fake cargo's `metadata` fails, as the real one's does without a workspace.
        let env = |build: Option<&str>| {
            let mut c = w.command(&["env", "--all-cranelift"], &std::env::var("PATH").unwrap());
            c.env_remove("CARGO_BUILD_BUILD_DIR").envs(build.map(|b| ("CARGO_BUILD_BUILD_DIR", b)));
            let out = c.output().unwrap();
            assert!(out.status.success(), "{}", text(&out.stderr));
            (text(&out.stdout), text(&out.stderr))
        };
        let (out, err) = env(None);
        assert!(!out.contains("CARGO_BUILD_BUILD_DIR"), "{out}");
        assert!(err.contains("no workspace here"), "{err}");
        let (out, err) = env(Some("shared"));
        assert!(out.contains("CARGO_BUILD_BUILD_DIR=target/brrrlift\n"), "{out}");
        assert!(!err.contains("no workspace here"), "{err}");
    }

    /// Crates of the two back ends in one program: generics, inlining, statics, thread-locals, `i128`, SIMD vectors
    /// and `Vec` by value, panics caught across the border, proc macros and build scripts of each kind, and LTO. Each
    /// build must print what LLVM's prints: `--all-cranelift`, and a mixed build, where an inner wrapper takes the
    /// backend off every crate at `opt-level = 2` (the workspace's `opt`, `pm-opt` and `run-o2`). Needs the real
    /// backend for the toolchain in `BRRRLIFT_TOOLCHAIN` (default: the one rustup picks) installed under
    /// `BRRRLIFT_HOME`; the Backends workflow runs it after it builds one.
    #[test]
    #[ignore = "needs an installed backend: the Backends workflow runs it"]
    fn the_two_back_ends_fit_together_in_one_program() {
        let dir = mixed_workspace("fit");
        let ws = dir.join("ws");
        script(
            &dir.join("o2-on-llvm"),
            "#!/bin/sh\nrustc=$1; shift\ncase \" $* \" in *\" opt-level=2 \"*)\n\
             for a in \"$@\"; do shift; case $a in -Zcodegen-backend=*) ;; *) set -- \"$@\" \"$a\" ;; esac; done ;;\nesac\n\
             exec \"$rustc\" \"$@\"\n",
        );
        let toolchain = std::env::var("BRRRLIFT_TOOLCHAIN").ok();
        // `llvm`: plain cargo; `cranelift`: `brrrlift cargo --all-cranelift`; `mixed`: the same with `o2-on-llvm`.
        let cargo = |setup: &str, args: &[&str]| -> Output {
            let mut c;
            if setup == "llvm" {
                c = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
                c.env_remove("RUSTC_WRAPPER");
            } else {
                c = Command::new(env!("CARGO_BIN_EXE_brrrlift"));
                c.arg("cargo");
                if let Some(t) = &toolchain {
                    c.args(["--toolchain", t]);
                }
                c.arg("--all-cranelift");
                if setup == "mixed" {
                    c.env("RUSTC_WRAPPER", dir.join("o2-on-llvm"));
                } else {
                    c.env_remove("RUSTC_WRAPPER");
                }
            }
            if let Some(t) = &toolchain {
                c.env("RUSTUP_TOOLCHAIN", t);
            }
            c.env("CARGO_TARGET_DIR", dir.join(format!("target-{setup}")));
            c.args(args).current_dir(&ws).env_remove("BRRRLIFT_ALL_CRANELIFT").output().unwrap()
        };
        for profile in ["dev", "fat", "thin"] {
            for bin in ["run-o0", "run-o2"] {
                let args = ["run", "--quiet", "--profile", profile, "--bin", bin];
                let llvm = cargo("llvm", &args);
                assert!(llvm.status.success(), "LLVM {profile} {bin}: {}", text(&llvm.stderr));
                let lines = text(&llvm.stdout);
                assert!(lines.lines().count() > 40 && lines.ends_with("ok\n"), "{lines}");
                for setup in ["cranelift", "mixed"] {
                    let out = cargo(setup, &args);
                    assert!(out.status.success(), "{setup} {profile} {bin}: {}", text(&out.stderr));
                    assert_eq!(text(&out.stdout), lines, "{setup} {profile} {bin}");
                }
            }
        }
        // Which back end built each library, by the compiler's note in its objects (ELF hosts only).
        if cfg!(target_os = "linux") {
            // Wherever this cargo keeps a library it didn't copy out (`run` doesn't), `lib<crate>-<hash>.rlib`.
            fn rlibs(dir: &Path, krate: &str, found: &mut Vec<PathBuf>) {
                for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
                    let name = entry.file_name().into_string().unwrap();
                    if entry.file_type().unwrap().is_dir() {
                        rlibs(&entry.path(), krate, found);
                    } else if name.starts_with(&format!("lib{krate}-")) && entry.path().extension().is_some_and(|e| e == "rlib") {
                        found.push(entry.path());
                    }
                }
            }
            let comment = |setup: &str, profile: &str, krate: &str| {
                let mut found = Vec::new();
                rlibs(&dir.join(format!("target-{setup}/{profile}")), krate, &mut found);
                assert_eq!(found.len(), 1, "{setup} {profile} {krate}: {found:?}");
                let out = Command::new("readelf").args(["-p", ".comment"]).arg(&found[0]).output().unwrap();
                // Outside LTO, every object has the compiler's note; under LTO, LLVM's bitcode has none to read.
                assert!(profile != "debug" || text(&out.stdout).contains("rustc version"), "{}", text(&out.stderr));
                text(&out.stdout).contains("with cranelift")
            };
            assert!(!comment("llvm", "debug", "plain") && !comment("llvm", "debug", "opt"));
            assert!(comment("mixed", "debug", "plain") && !comment("mixed", "debug", "opt"));
            assert!(comment("cranelift", "debug", "plain") && comment("cranelift", "debug", "opt"));
            // Under LTO the libraries hold LLVM's bitcode, and its objects only: nothing names Cranelift.
            assert!(!comment("cranelift", "fat", "plain") && !comment("cranelift", "thin", "opt"));
        }
    }

    /// `brrrlift build` against fake rustup, rustc and cargo, and a git whose `fetch` does nothing and whose `checkout`
    /// copies `upstream/`, with the patches of `patches/` (`BRRRLIFT_TEST_PATCHES`). Everything else, `git apply`
    /// above all, is the real git. The fake cargo "builds" a backend whose bytes are the SHA-256 of the patched file.
    struct Builder {
        dir: PathBuf,
    }

    const LIB: &str = "compiler/rustc_codegen_cranelift/src/lib.rs";
    const UPSTREAM: &str = "fn a() {}\nfn b() {}\nfn c() {}\n";

    /// A patch that adds `line` after `fn b`.
    fn patch(line: &str) -> String {
        format!(
            "diff --git a/{LIB} b/{LIB}\n--- a/{LIB}\n+++ b/{LIB}\n@@ -1,3 +1,4 @@\n fn a() {{}}\n fn b() {{}}\n+{line}\n fn c() {{}}\n"
        )
    }

    /// What `patch(line)` makes of `UPSTREAM`.
    fn patched(line: &str) -> String {
        format!("fn a() {{}}\nfn b() {{}}\n{line}\nfn c() {{}}\n")
    }

    impl Builder {
        fn new(name: &str) -> Self {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = fs::remove_dir_all(&dir);
            for d in ["bin", "home", "patches", "upstream/compiler/rustc_codegen_cranelift/src"] {
                fs::create_dir_all(dir.join(d)).unwrap();
            }
            fs::write(dir.join("upstream/compiler/rustc_codegen_cranelift/Cargo.toml"), "[package]\n").unwrap();
            fs::write(dir.join("upstream").join(LIB), UPSTREAM).unwrap();
            fs::write(dir.join("patches/0001-b-and-a-half.patch"), patch("fn b_and_a_half() {}")).unwrap();
            let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                .map(|p| p.join("git"))
                .find(|p| p.is_file())
                .expect("git on PATH");
            script(
                &dir.join("bin/git"),
                &format!(
                    "#!/bin/sh\necho \"git $*\" >>{d}/log\n\
                     case \"$*\" in\n\
                     *' fetch '*) exit 0 ;;\n\
                     *' checkout '*)\n\
                       [ -n \"$FAKE_SLOW\" ] && sleep 1\n\
                       [ -n \"$FAKE_FULL\" ] && {{ echo 'error: No space left on device' >&2; exit 128; }}\n\
                       if [ -n \"$FAKE_STOP\" ]; then mkdir -p \"$2/compiler/rustc_codegen_cranelift\"; \
                         cp {d}/upstream/compiler/rustc_codegen_cranelift/Cargo.toml \"$2/compiler/rustc_codegen_cranelift/\"; kill -9 $PPID; exit 1; fi\n\
                       cp -R {d}/upstream/. \"$2/\"; exit 0 ;;\n\
                     esac\nexec {git} \"$@\"\n",
                    d = dir.display(),
                    git = real_git.display()
                ),
            );
            script(&dir.join("bin/rustup"), "#!/bin/sh\n[ \"$1 $2\" = 'show active-toolchain' ] && echo 'fake (default)'\nexit 0\n");
            script(
                &dir.join("bin/rustc"),
                &format!(
                    "#!/bin/sh\n[ \"$1\" = -vV ] && printf 'rustc 1.99.1\\ncommit-hash: {COMMIT}\\nhost: {HOST}\\nrelease: 1.99.1\\n' && exit 0\n\
                     while [ $# -gt 0 ]; do [ \"$1\" = -o ] && printf '#!/bin/sh\\necho brrr 42\\n' >\"$2\" && chmod +x \"$2\"; shift; done\n"
                ),
            );
            script(
                &dir.join("bin/cargo"),
                &format!(
                    "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --manifest-path ] && src=$(dirname \"$2\"); shift; done\n\
                     echo \"cargo $src\" >>{d}/log\nmkdir -p \"$CARGO_TARGET_DIR/release\"\n\
                     sha256sum <\"$src/src/lib.rs\" | cut -c1-64 >\"$CARGO_TARGET_DIR/release/librustc_codegen_cranelift.so\"\n",
                    d = dir.display()
                ),
            );
            Self { dir }
        }

        fn command(&self, env: &[(&str, &str)]) -> Command {
            let path = format!("{}:{}", self.dir.join("bin").display(), std::env::var("PATH").unwrap());
            let mut c = Command::new(env!("CARGO_BIN_EXE_brrrlift"));
            c.arg("build")
                .current_dir(&self.dir)
                .env("PATH", path)
                .env("RUSTC", self.dir.join("bin/rustc"))
                .env("BRRRLIFT_HOME", self.dir.join("home"))
                .env("BRRRLIFT_TEST_PATCHES", self.dir.join("patches"))
                .envs(env.iter().copied());
            c
        }

        fn build(&self, env: &[(&str, &str)]) -> Output {
            self.command(env).output().unwrap()
        }

        /// The sources under `home/src`, by name, scratch directories (`.`) too.
        fn sources(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.dir.join("home/src"))
                .map_or_else(|_| Vec::new(), |d| d.map(|e| e.unwrap().file_name().into_string().unwrap()).collect());
            names.sort();
            names
        }

        /// What the installed backend was built from: the SHA-256 of the patched file.
        fn built_from(&self) -> String {
            let backend = self.dir.join("home").join(format!("1.99.1-{}", &COMMIT[..9])).join(HOST).join("librustc_codegen_cranelift.so");
            fs::read_to_string(backend).unwrap_or_default().trim().to_owned()
        }

        fn fetches(&self) -> usize {
            fs::read_to_string(self.dir.join("log")).unwrap_or_default().matches(" fetch ").count()
        }
    }

    /// Issue 15's steps: `brrrlift build`, a patch file changes, `brrrlift build` again.
    #[test]
    fn a_changed_patch_applies_to_a_freshly_fetched_source() {
        let b = Builder::new("build_changed_patch");
        let out = b.build(&[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(b.built_from(), sha256(patched("fn b_and_a_half() {}").as_bytes()));

        fs::write(b.dir.join("patches/0001-b-and-a-half.patch"), patch("fn b_and_three_quarters() {}")).unwrap();
        let out = b.build(&[]);
        assert!(out.status.success(), "the old source, patched by the old patch, takes the new one nowhere: {}", text(&out.stderr));
        assert_eq!(b.built_from(), sha256(patched("fn b_and_three_quarters() {}").as_bytes()));
        let sources = b.sources();
        assert_eq!(sources.len(), 2, "one per set of patches, each whole: {sources:?}");
        assert!(sources.iter().all(|s| s.len() == 40 + 1 + 12 && s.starts_with(&format!("{COMMIT}-"))), "{sources:?}");
        assert_eq!(fs::read_to_string(b.dir.join("home/src").join(&sources[0]).join(LIB)).unwrap().lines().count(), 4);
        for source in &sources {
            assert!(b.dir.join("home/target").join(source).is_dir(), "and a cargo target directory each: {source}");
        }

        // The same patches again: the source is reused, not fetched.
        let fetches = b.fetches();
        assert!(b.build(&[]).status.success());
        assert_eq!(b.fetches(), fetches);
    }

    #[test]
    fn a_patch_upstream_has_is_skipped_and_one_that_fits_nowhere_fails() {
        let b = Builder::new("build_upstream_has_it");
        fs::write(b.dir.join("upstream").join(LIB), patched("fn b_and_a_half() {}")).unwrap();
        let out = b.build(&[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(b.built_from(), sha256(patched("fn b_and_a_half() {}").as_bytes()), "applied once, not twice");

        fs::write(b.dir.join("upstream").join(LIB), "fn x() {}\n").unwrap();
        fs::write(b.dir.join("patches/0002-other.patch"), patch("fn other() {}")).unwrap();
        let out = b.build(&[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stderr).contains("neither applies to this source nor is in it"), "{}", text(&out.stderr));
        assert_eq!(b.sources().len(), 1, "no source is left for the patches that failed: {:?}", b.sources());
    }

    #[test]
    fn a_build_stopped_halfway_leaves_no_source_that_looks_right() {
        use std::os::unix::process::ExitStatusExt;

        let b = Builder::new("build_stopped");
        // Killed while git writes the tree, after cg_clif's Cargo.toml was there.
        let out = b.build(&[("FAKE_STOP", "1")]);
        assert_eq!(out.status.signal(), Some(9), "{}", text(&out.stderr));
        assert!(b.sources().iter().all(|s| s.starts_with('.')), "only a scratch directory: {:?}", b.sources());
        assert_eq!(b.built_from(), "", "nothing installed");
        // A full disk: an error, and nothing left.
        let out = b.build(&[("FAKE_FULL", "1")]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(b.sources().iter().all(|s| s.starts_with('.')), "{:?}", b.sources());
        // The next build fetches again and builds the whole source.
        let out = b.build(&[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(b.built_from(), sha256(patched("fn b_and_a_half() {}").as_bytes()));
    }

    #[test]
    fn two_builds_at_once_both_install_the_whole_backend() {
        let b = Builder::new("build_twice");
        let children: Vec<_> =
            (0..2).map(|_| b.command(&[("FAKE_SLOW", "1")]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
        for child in children {
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{}", text(&out.stderr));
        }
        assert_eq!(b.sources().iter().filter(|s| !s.starts_with('.')).count(), 1, "{:?}", b.sources());
        assert_eq!(b.built_from(), sha256(patched("fn b_and_a_half() {}").as_bytes()));
    }

    /// The publish script against a fake `gh` that lists `existing` releases (`tag draft`) and logs every call.
    struct Publisher {
        dir: PathBuf,
    }

    impl Publisher {
        fn new(name: &str, existing: &str) -> Self {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("bin")).unwrap();
            fs::create_dir_all(dir.join("dist")).unwrap();
            fs::write(dir.join("listing"), existing).unwrap();
            fs::write(dir.join("tags"), "").unwrap();
            fs::write(dir.join("draft_ids"), "").unwrap();
            fs::write(dir.join("is_draft"), "true\n").unwrap();
            for file in ["a.so", "b.dylib", "SHA256SUMS"] {
                fs::write(dir.join("dist").join(file), file).unwrap();
            }
            script(
                &dir.join("bin/gh"),
                &format!(
                    "#!/bin/sh\necho \"$*\" >>{d}/calls\n\
                     case \"$1 $2\" in\n\
                     'release list') cat {d}/listing ;;\n\
                     'release view') echo {n} ;;\n\
                     'api repos/o/n/git/matching-refs/tags/'*) cat {d}/tags ;;\n\
                     'api repos/o/n/releases') cat {d}/draft_ids ;;\n\
                     'api repos/o/n/releases/'*) cat {d}/is_draft ;;\n\
                     esac\n",
                    d = dir.display(),
                    n = 3,
                ),
            );
            Self { dir }
        }

        fn run(&self, toolchain: &str, extra: &[(&str, &str)]) -> Output {
            let path = format!("{}:{}", self.dir.join("bin").display(), std::env::var("PATH").unwrap());
            Command::new("bash")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/publish-backends.sh"))
                .args([toolchain, &self.dir.join("dist").display().to_string()])
                .env("PATH", path)
                .env("GH_REPO", "o/n")
                .envs(extra.iter().copied())
                .output()
                .unwrap()
        }

        fn calls(&self) -> String {
            fs::read_to_string(self.dir.join("calls")).unwrap_or_default()
        }
    }

    const LISTING: &str = "rustc-1.100.1 false\nrustc-1.100.1-2 false\nrustc-1.99.1 false\nrustc-1.100.10 false\n";

    #[test]
    fn a_rebuild_is_a_new_draft_that_is_published_last_and_never_uploaded_over() {
        let p = Publisher::new("publish_next", LISTING);
        let out = p.run("1.100.1", &[]);
        assert!(out.status.success(), "{}{}", text(&out.stderr), text(&out.stdout));
        let calls = p.calls();
        let lines: Vec<&str> = calls.lines().filter(|l| !l.starts_with("release list") && !l.starts_with("api repos/o/n/git")).collect();
        assert!(lines[0].starts_with("release create rustc-1.100.1-3 --draft"), "{calls}");
        assert!(lines[1].starts_with("release upload rustc-1.100.1-3 ") && lines[1].contains("SHA256SUMS"), "{calls}");
        assert_eq!(lines.last().copied(), Some("release edit rustc-1.100.1-3 --draft=false"), "{calls}");
        assert!(!calls.contains("--clobber") && !calls.contains("delete"), "{calls}");
    }

    #[test]
    fn the_first_build_of_a_toolchain_is_the_plain_tag() {
        let p = Publisher::new("publish_first", "rustc-1.99.1 false\n");
        assert!(p.run("1.100.1", &[]).status.success());
        assert!(p.calls().contains("release create rustc-1.100.1 --draft"), "{}", p.calls());
    }

    #[test]
    fn there_is_no_way_to_name_a_build() {
        // BUILD is ignored: the number is always the newest plus one, so no published release is ever the target.
        let p = Publisher::new("publish_again", LISTING);
        assert!(p.run("1.100.1", &[("BUILD", "1")]).status.success());
        assert!(p.calls().contains("release create rustc-1.100.1-3 --draft"), "{}", p.calls());
        assert!(!p.calls().contains("release create rustc-1.100.1 "), "{}", p.calls());
    }

    #[test]
    fn a_gap_is_refused_and_a_huge_number_is_not_a_build() {
        // Builds 1 and 5 are published: the next would be 6, but build 2 is missing, so nothing is made.
        let p = Publisher::new("publish_gap", "rustc-1.100.1 false\nrustc-1.100.1-5 false\n");
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stdout).contains("build 2 of"), "{}", text(&out.stdout));
        assert!(!p.calls().contains("release create"), "{}", p.calls());
        // A 20-digit tag is not a build of this toolchain, so it does not make the next number overflow.
        let p = Publisher::new("publish_huge", "rustc-1.100.1 false\nrustc-1.100.1-99999999999999999999 false\n");
        assert!(p.run("1.100.1", &[]).status.success());
        assert!(p.calls().contains("release create rustc-1.100.1-2 --draft"), "{}", p.calls());
    }

    #[test]
    fn a_number_is_not_free_again_after_its_release_is_deleted() {
        let p = Publisher::new("publish_tags", "rustc-1.100.1 false\n");
        fs::write(p.dir.join("tags"), "rustc-1.100.1-2 tag\n").unwrap();
        // The tag has no published release: that is a gap, and nothing is created.
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stdout).contains("build 2 of rustc-1.100.1 has no published release"), "{}", text(&out.stdout));
        assert!(!p.calls().contains("release create"), "{}", p.calls());
    }

    #[test]
    fn a_deleted_release_is_a_gap_and_nothing_is_published_over_it() {
        // Middle deleted: builds 1, 3, 4 and 5 are published, their tags too.
        let p = Publisher::new(
            "publish_deleted_middle",
            "rustc-1.100.1 false\nrustc-1.100.1-3 false\nrustc-1.100.1-4 false\nrustc-1.100.1-5 false\n",
        );
        fs::write(p.dir.join("tags"), "rustc-1.100.1-2 tag\n").unwrap();
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stdout).contains("build 2 of rustc-1.100.1 has no published release"), "{}", text(&out.stdout));
        // Newest deleted, its tag left: 3 is the newest number, and has no release.
        let p = Publisher::new("publish_deleted_newest", "rustc-1.100.1 false\nrustc-1.100.1-2 false\n");
        fs::write(p.dir.join("tags"), "rustc-1.100.1-3 tag\n").unwrap();
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stdout).contains("build 3 of"), "{}", text(&out.stdout));
        assert!(!p.calls().contains("release create"), "{}", p.calls());
    }

    #[test]
    fn a_draft_left_by_a_stopped_run_is_replaced_by_its_id_not_offered() {
        let p = Publisher::new("publish_stale_draft", "rustc-1.100.1 false\nrustc-1.100.1-2 true\n");
        fs::write(p.dir.join("draft_ids"), "77\n").unwrap();
        assert!(p.run("1.100.1", &[]).status.success());
        let calls = p.calls();
        let at = |what: &str| calls.find(what).unwrap_or_else(|| panic!("{what} in {calls}"));
        assert!(at("api repos/o/n/releases/77 --jq .draft") < at("api --method DELETE repos/o/n/releases/77"), "{calls}");
        assert!(at("api --method DELETE repos/o/n/releases/77") < at("release create rustc-1.100.1-2 --draft"), "{calls}");
        assert!(!calls.contains("release delete"), "{calls}");
    }

    #[test]
    fn a_release_that_turned_out_published_is_not_deleted() {
        let p = Publisher::new("publish_not_draft", "rustc-1.100.1 false\nrustc-1.100.1-2 true\n");
        fs::write(p.dir.join("draft_ids"), "77\n").unwrap();
        fs::write(p.dir.join("is_draft"), "false\n").unwrap();
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(!p.calls().contains("DELETE") && !p.calls().contains("release create"), "{}", p.calls());
    }

    #[test]
    fn a_release_missing_a_file_stays_a_draft() {
        let p = Publisher::new("publish_partial", LISTING);
        fs::write(p.dir.join("dist/c.so"), "c").unwrap(); // four files; the fake gh reports three uploaded
        let out = p.run("1.100.1", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert!(text(&out.stdout).contains("3 of 4 files: left as a draft"), "{}", text(&out.stdout));
        assert!(!p.calls().contains("edit"), "{}", p.calls());
    }

    #[test]
    fn a_dry_run_changes_nothing() {
        let p = Publisher::new("publish_dry", LISTING);
        let out = p.run("1.100.1", &[("DRY_RUN", "true")]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(text(&out.stdout).contains("release rustc-1.100.1-3"), "{}", text(&out.stdout));
        assert_eq!(p.calls().lines().count(), 2, "only the two listings: {}", p.calls());
    }

    #[test]
    fn the_workflow_has_no_way_to_replace_a_file() {
        let workflow = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows/backends.yml")).unwrap();
        let script = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/publish-backends.sh")).unwrap();
        for text in [workflow, script] {
            let code: String = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
            assert!(!code.contains("--clobber"), "a published file must never be uploaded over");
            assert!(!code.contains("delete-asset") && !code.contains("release delete"), "a release or a file is never deleted by name");
            // The one delete is a draft's, by id, right after the script checked it is a draft.
            for line in code.lines().filter(|l| l.to_lowercase().contains("delete")) {
                assert!(line.contains("--method DELETE") && line.contains("releases/$id"), "{line}");
            }
        }
    }

    /// A concurrency group holds one waiting run, and a newer one cancels it.
    #[test]
    fn a_dry_run_never_waits_in_the_publishing_runs_group() {
        let workflow = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows/backends.yml")).unwrap();
        let groups: Vec<_> = workflow.lines().filter_map(|l| l.trim_start().strip_prefix("group: ")).collect();
        assert_eq!(groups, ["${{ inputs.dry_run && format('backends-dry-run-{0}', github.run_id) || 'backends' }}"]);
    }

    /// `scripts/measure.sh` on a repository of one file, with a fake cargo, brrrlift and perf-report first on PATH.
    /// Each cargo call is a line of `calls`: which back end, what `lib.rs` holds beyond its first line, the arguments.
    struct BuildSteps {
        dir: PathBuf,
    }

    impl BuildSteps {
        fn new(name: &str) -> Self {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = fs::remove_dir_all(&dir);
            for d in ["bin", "tmp", "repo"] {
                fs::create_dir_all(dir.join(d)).unwrap();
            }
            let d = dir.display();
            script(
                &dir.join("bin/cargo"),
                &format!(
                    "#!/bin/sh\n\
                     [ \"$1\" = metadata ] && echo '{{\"target_directory\": \"/t\"}}' && exit\n\
                     echo \"${{SIDE:-llvm}}${{RUSTC_WRAPPER:+ inside ${{RUSTC_WRAPPER##*/}}}} edited=$(grep -c _MEASURE_EDIT lib.rs) $*\" >>{d}/calls\n\
                     [ -z \"$FAIL\" ] || [ \"$1\" != \"$FAIL\" ]\n"
                ),
            );
            script(&dir.join("bin/cargo-nextest"), "#!/bin/sh\n");
            script(&dir.join("bin/rustc"), "#!/bin/sh\necho rustc 1.99.1\n");
            script(
                &dir.join("bin/brrrlift"),
                "#!/bin/sh\n[ \"$1\" = path ] && echo /b/rustc-1.99.1-15/backend.so && exit\nshift 2\nSIDE=clif exec cargo \"$@\"\n",
            );
            script(&dir.join("bin/perf-report"), &format!("#!/bin/sh\necho \"$*\" >>{d}/compared\necho the verdicts\n"));
            fs::write(dir.join("repo/lib.rs"), "// one\n").unwrap();
            let git = "git init -q && git add . && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm one";
            assert!(Command::new("sh").args(["-c", git]).current_dir(dir.join("repo")).status().unwrap().success());
            Self { dir }
        }

        fn run(&self, options: &[&str], fail: &str) -> Output {
            Command::new("bash")
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/measure.sh"))
                .args(options)
                .args([&self.dir.join("repo").display().to_string(), "HEAD"])
                .current_dir(&self.dir)
                .env("PATH", format!("{}:{}", self.dir.join("bin").display(), std::env::var("PATH").unwrap()))
                .env("TMPDIR", self.dir.join("tmp"))
                .env("FAIL", fail)
                .env("CARGO_TERM_COLOR", "never")
                .env_remove("BRRRLIFT")
                .env_remove("PERF_REPORT")
                .env_remove("SIDE")
                .output()
                .unwrap()
        }

        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.dir.join(file)).unwrap_or_default()
        }
    }

    #[test]
    fn the_build_steps_run_on_each_back_end_and_perf_report_judges_them() {
        let b = BuildSteps::new("measure_steps");
        let out = b.run(&["--edit", "lib.rs", "--runs", "2", "--variants", "llvm,clif,mixed", "--out", "out"], "");
        assert!(out.status.success(), "{}{}", text(&out.stderr), text(&out.stdout));

        let calls = b.read("calls");
        for side in ["llvm", "clif", "clif inside o0-only-wrapper.sh"] {
            let mine: Vec<&str> = calls.lines().filter_map(|l| l.strip_prefix(side)?.strip_prefix(" edited=")).collect();
            let run = [
                "0 build --workspace --locked",
                "0 nextest run --workspace --no-run --locked",
                "0 build --workspace --locked",
                "1 build --workspace --locked",
                "0 check --workspace --all-targets --locked",
            ];
            // The fetch, once, then the check that doesn't count.
            let mine = mine.strip_prefix(&["0 fetch --locked"][..]).unwrap_or(&mine);
            assert_eq!(mine, [&["0 check --workspace --locked"][..], &run, &run].concat(), "{side}: {calls}");
        }

        let report = b.read("out/clif-2.json");
        for name in ["clean build", "first nextest --no-run", "rebuild, one line in lib.rs", "check"] {
            assert!(report.contains(&format!("\"name\": \"{name}\"")), "{name}: {report}");
        }
        assert_eq!(report.matches("\"unit\": \"s\"").count(), 4, "{report}");
        assert!(report.contains("backend rustc-1.99.1-15"), "{report}");

        let o = b.dir.join("out").canonicalize().unwrap().display().to_string();
        let compare = |v| format!("compare --main {o}/llvm-1.json {o}/llvm-2.json --change {o}/{v}-1.json {o}/{v}-2.json\n");
        assert_eq!(b.read("compared"), compare("clif") + &compare("mixed"));
        assert_eq!(b.read("out/compare-mixed.txt"), "the verdicts\n");
        assert_eq!(b.read("repo/lib.rs"), "// one\n");
        assert_eq!(fs::read_dir(b.dir.join("tmp")).unwrap().count(), 0, "the clone and the target directory are gone");

        // A second measurement never mixes with the first one's reports.
        let again = b.run(&["--edit", "lib.rs", "--out", "out"], "");
        assert_eq!(again.status.code(), Some(65), "{}", text(&again.stderr));
    }

    /// Real cargo, and a brrrlift that keeps the build directory in the target directory, as the real one does.
    #[test]
    fn a_build_directory_or_wrapper_in_cargos_config_does_not_reach_the_build_steps() {
        let b = BuildSteps::new("measure_config");
        fs::remove_file(b.dir.join("bin/cargo")).unwrap();
        fs::remove_file(b.dir.join("bin/rustc")).unwrap();
        script(
            &b.dir.join("bin/brrrlift"),
            "#!/bin/sh\n[ \"$1\" = path ] && echo /b/rustc-1.99.1-15/backend.so && exit\nshift 2\nCARGO_BUILD_BUILD_DIR=$CARGO_TARGET_DIR exec cargo \"$@\"\n",
        );
        let wrapper = b.dir.join("wrapper");
        script(&wrapper, &format!("#!/bin/sh\necho \"$*\" >>{}/wrapped\nexec \"$@\"\n", b.dir.display()));
        let config = format!("[build]\nbuild-dir = \"build-out\"\nrustc-wrapper = \"{}\"\n", wrapper.display());
        let package = "[package]\nname = \"one\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[lib]\npath = \"lib.rs\"\n[dependencies]\ntwo = { path = \"two\" }\n[workspace]\n";
        fs::create_dir_all(b.dir.join("repo/.cargo")).unwrap();
        fs::create_dir_all(b.dir.join("repo/two/src")).unwrap();
        for (file, contents) in [
            (".cargo/config.toml", config.as_str()),
            ("Cargo.toml", package),
            (
                "Cargo.lock",
                "version = 4\n\n[[package]]\nname = \"one\"\nversion = \"0.0.0\"\ndependencies = [\n \"two\",\n]\n\n[[package]]\nname = \"two\"\nversion = \"0.0.0\"\n",
            ),
            ("two/Cargo.toml", "[package]\nname = \"two\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"),
            ("two/src/lib.rs", ""),
            ("lib.rs", "pub use two;\n"),
        ] {
            fs::write(b.dir.join("repo").join(file), contents).unwrap();
        }
        let git = "git add . && git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -qm two";
        assert!(Command::new("sh").args(["-c", git]).current_dir(b.dir.join("repo")).status().unwrap().success());

        let out = b.run(&["--edit", "lib.rs", "--runs", "2", "--out", "out"], "");
        assert!(out.status.success(), "{}{}", text(&out.stderr), text(&out.stdout));
        for run in ["llvm-1", "llvm-2", "clif-1", "clif-2"] {
            let log = b.read(&format!("out/{run}.log"));
            let clean = log.split("== first nextest").next().unwrap();
            // `two` isn't edited: `one` is compiled again after each edit wherever its crates are.
            assert!(clean.contains("Compiling two "), "{run}'s clean build found it built: {log}");
        }
        assert_eq!(b.read("wrapped"), "", "the config's wrapper ran");
    }

    #[test]
    fn a_build_step_that_fails_leaves_no_report_and_no_verdict() {
        let b = BuildSteps::new("measure_step_fails");
        let out = b.run(&["--edit", "lib.rs", "--runs", "1", "--out", "out"], "nextest");
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
        assert!(text(&out.stderr).contains("run 1: cargo nextest run"), "{}", text(&out.stderr));
        assert!(!fs::read_dir(b.dir.join("out")).unwrap().any(|f| f.unwrap().path().extension().is_some_and(|e| e == "json")));
        assert_eq!(b.read("compared"), "");
    }

    #[test]
    fn the_build_steps_refuse_what_they_cannot_measure() {
        let b = BuildSteps::new("measure_refuses");
        for (options, code, why) in [
            (&["--runs", "1"][..], 64, "--edit"),
            (&["--edit", "lib.rs", "--runs", "21"], 64, "1 to 20"),
            (&["--edit", "lib.rs", "--variants", "clif,llvm"], 64, "starts with llvm"),
            (&["--edit", "lib.rs", "--variants", "llvm,gcc"], 64, "not gcc"),
            (&["--edit", "gone.rs"], 65, "gone.rs is not a file"),
            (&["--edit", "."], 65, ". is not a file"),
        ] {
            let out = b.run(options, "");
            assert_eq!(out.status.code(), Some(code), "{options:?}: {}", text(&out.stderr));
            assert!(text(&out.stderr).contains(why), "{options:?}: {}", text(&out.stderr));
        }
        assert_eq!(b.read("calls"), "", "nothing was built");
    }

    /// `scripts/measure-memory.py` in a scratch directory, with a fake rustc, linker (`cc`), cargo and brrrlift first
    /// on PATH. The fake cargo appends `TARGET=<its CARGO_TARGET_DIR> <its args>` to `calls`; with `FAKE_RUSTC` set
    /// it runs one rustc, of crate `foo`, through `RUSTC_WRAPPER` the way cargo does.
    struct Measure {
        dir: PathBuf,
    }

    const MEASURE_SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/measure-memory.py");

    /// runs.tsv's columns, in order, and the value a test row has unless it names another.
    const RUN_DEFAULTS: [(&str, &str); 26] = [
        ("backend", "llvm"),
        ("run", "1"),
        ("jobs", "default"),
        ("cgu", "256"),
        ("deps_opt", "profile"),
        ("memory_max", "-"),
        ("wall_s", "1.0"),
        ("exit", "0"),
        ("oom_kills", "0"),
        ("cgroup_peak_mib", "-"),
        ("build_peak_mib", "-"),
        ("build_peak_from", "cgroup anon"),
        ("rustc_peak_mib", "-"),
        ("rustc_peak_crate", "-"),
        ("link_peak_mib", "-"),
        ("link_peak_crate", "-"),
        ("rustcs", "1"),
        ("links", "1"),
        ("rustc_signaled", "-"),
        ("unfinished", "-"),
        ("load1", "0.00"),
        ("rustc", "1.100.1-012345678"),
        ("backend_build", "llvm"),
        ("finished_utc", "-"),
        ("procs", "p.procs.tsv"),
        ("command", "cargo build"),
    ];

    /// A line of runs.tsv: the defaults, with `fields` in their place.
    fn run_line(fields: &[(&str, &str)]) -> String {
        for (k, _) in fields {
            assert!(RUN_DEFAULTS.iter().any(|(d, _)| d == k), "no column {k}");
        }
        RUN_DEFAULTS.iter().map(|(k, v)| fields.iter().find(|(f, _)| f == k).map_or(*v, |(_, x)| *x)).collect::<Vec<_>>().join("\t")
    }

    /// A run that measured each peak (build, memory.peak, rustc, link), its largest rustc `a` and link `t`.
    fn peak_line(fields: &[(&str, &str)], wall: &str, peaks: [&str; 4]) -> String {
        let [build, cgroup, rustc, link] = peaks;
        let more = [
            ("wall_s", wall),
            ("build_peak_mib", build),
            ("cgroup_peak_mib", cgroup),
            ("rustc_peak_mib", rustc),
            ("rustc_peak_crate", "a"),
            ("link_peak_mib", link),
            ("link_peak_crate", "t"),
        ];
        run_line(&fields.iter().copied().chain(more).collect::<Vec<_>>())
    }

    const FAKE_RUSTC: &str = r#"#!/usr/bin/env python3
import os, subprocess, sys
a = sys.argv[1:]
if a == ["-vV"]:
    r = os.environ.get("FAKE_RELEASE", "1.100.1")
    print(f"rustc {r}\ncommit-hash: 0123456789abcdef\nhost: x86_64-unknown-linux-gnu\nrelease: {r}")
    sys.exit(0)
if a == ["-V"]:
    print("rustc fake")
    sys.exit(0)
b = bytearray(int(os.environ.get("FAKE_RUSTC_MIB", "1")) << 20)
for i in range(0, len(b), 4096):
    b[i] = 1
if os.environ.get("FAKE_RUSTC_KILL"):
    os.kill(os.getpid(), 9)
linker = [x[7:] for x in a if x.startswith("linker=")]
if linker:
    subprocess.check_call([linker[-1], "-o", "out/foo-1"])
"#;

    const FAKE_CC: &str = r#"#!/usr/bin/env python3
import os, time
b = bytearray(int(os.environ.get("FAKE_CC_MIB", "1")) << 20)
for i in range(0, len(b), 4096):
    b[i] = 1
time.sleep(float(os.environ.get("FAKE_CC_SECS", "0")))
"#;

    const FAKE_CARGO: &str = r#"#!/bin/sh
echo "TARGET=$CARGO_TARGET_DIR $*" >> "$FAKE_DIR/calls"
[ "$1" = fetch ] && exit 0
if [ -n "$FAKE_RUSTC" ]; then
  "$RUSTC_WRAPPER" "$FAKE_RUSTC" --crate-name foo --crate-type bin -C "linker=$FAKE_DIR/bin/cc" || exit $?
fi
[ -n "$FAKE_IN_CLIF" ] && exit "${FAKE_CLIF_EXIT:-0}"
exit 0
"#;

    const FAKE_BRRRLIFT: &str = r#"#!/bin/sh
case "$1" in
path) echo "/backends/${FAKE_BACKEND:-rustc-1.100.1-4}/librustc_codegen_cranelift.so" ;;
cargo) shift; [ "$1" = --all-cranelift ] || exit 65; shift; FAKE_IN_CLIF=1 exec cargo "$@" ;;
*) exit 64 ;;
esac
"#;

    impl Measure {
        fn new(name: &str, runs: &[String]) -> Self {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("bin")).unwrap();
            if !runs.is_empty() {
                let head: Vec<&str> = RUN_DEFAULTS.iter().map(|(k, _)| *k).collect();
                fs::write(dir.join("runs.tsv"), format!("{}\n{}\n", head.join("\t"), runs.join("\n"))).unwrap();
            }
            for (name, text) in [("rustc", FAKE_RUSTC), ("cc", FAKE_CC), ("cargo", FAKE_CARGO), ("brrrlift", FAKE_BRRRLIFT)] {
                script(&dir.join("bin").join(name), text);
            }
            Self { dir }
        }

        fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
            let path = format!("{}:{}", self.dir.join("bin").display(), std::env::var("PATH").unwrap());
            let mut cmd = Command::new("python3");
            cmd.arg(MEASURE_SCRIPT).args(args).current_dir(&self.dir);
            for var in [
                "MEASURE_MEMORY_RECORDS",
                "MEASURE_REAL_LINKER",
                "MEASURE_MEMORY_MAX",
                "MEASURE_TARGET_PARENT",
                "MEASURE_DEPS_OPT",
                "MEASURE_RUNS",
                "MEASURE_JOBS",
                "MEASURE_CGUS",
                "RUSTC_WRAPPER",
            ] {
                cmd.env_remove(var);
            }
            cmd.env("MEASURE_OUT", &self.dir)
                .env("PATH", path)
                .env("BRRRLIFT", self.dir.join("bin/brrrlift"))
                .env("FAKE_DIR", &self.dir)
                .env("MEASURE_CGROUP_PARENT", "none")
                .envs(env.iter().copied())
                .output()
                .unwrap()
        }

        /// What the fake cargo was asked to do: one line per call.
        fn calls(&self) -> Vec<String> {
            fs::read_to_string(self.dir.join("calls")).unwrap_or_default().lines().map(String::from).collect()
        }

        fn builds(&self) -> usize {
            self.calls().iter().filter(|c| !c.contains(" fetch")).count()
        }

        /// runs.tsv, one map from column to value per run.
        fn runs(&self) -> Vec<std::collections::HashMap<String, String>> {
            let text = fs::read_to_string(self.dir.join("runs.tsv")).unwrap();
            let mut lines = text.lines();
            let head: Vec<&str> = lines.next().unwrap().split('\t').collect();
            lines.map(|l| head.iter().map(ToString::to_string).zip(l.split('\t').map(String::from)).collect()).collect()
        }

        /// A directory that looks like a cgroup v2 parent with `controllers` delegated, and none of its files.
        fn fake_cgroup(&self, controllers: &str) -> String {
            let cg = self.dir.join("cgroup");
            fs::create_dir_all(&cg).unwrap();
            fs::write(cg.join("cgroup.subtree_control"), format!("{controllers}\n")).unwrap();
            cg.display().to_string()
        }
    }

    /// The table's lines with numbers, the headings of each setup and the failed runs.
    fn table_lines(out: &str) -> Vec<&str> {
        out.lines().filter(|l| l.starts_with("| default") || l.starts_with("| 1 ") || l.starts_with('`') || l.starts_with("- ")).collect()
    }

    #[test]
    fn the_memory_table_takes_medians_over_passed_runs_of_one_setup_and_one_kind_of_peak() {
        let clif = [("backend", "clif"), ("backend_build", "rustc-1.100.1-4")];
        let cell = [("jobs", "1"), ("cgu", "16")];
        let rss = [("jobs", "1"), ("cgu", "16"), ("build_peak_from", "RSS sum")];
        let m = Measure::new(
            "measure_table",
            &[
                peak_line(&[], "10.0", ["1000", "1500", "500", "300"]),
                peak_line(&clif, "20.0", ["2200", "3500", "520", "310"]),
                // Failed: it is no median's, only a lower bound.
                peak_line(
                    &[clif[0], clif[1], ("run", "2"), ("exit", "101"), ("oom_kills", "1"), ("rustc_peak_crate", "b")]
                        .into_iter()
                        .chain([("rustc_signaled", "b"), ("unfinished", "b,link:t")])
                        .collect::<Vec<_>>(),
                    "9.0",
                    ["1800", "3500", "540", "310"],
                ),
                peak_line(&[("run", "2")], "12.0", ["1200", "1500", "510", "300"]),
                peak_line(&[("run", "3")], "11.0", ["1100", "1500", "490", "300"]),
                peak_line(&[clif[0], clif[1], ("run", "3")], "15.0", ["2000", "3500", "520", "310"]),
                // Two kinds of build peak in one cell: each its own row; `-` is no value.
                peak_line(&cell, "5.0", ["400", "600", "300", "200"]),
                peak_line(&[cell[0], cell[1], ("run", "2")], "6.0", ["500", "600", "301", "200"]),
                peak_line(&[rss[0], rss[1], rss[2], ("run", "3")], "7.0", ["900", "-", "300", "200"]),
                peak_line(&[rss[0], rss[1], rss[2], ("run", "4")], "8.0", ["-", "-", "302", "200"]),
                // Another command: another setup, never in the same median.
                run_line(&[("command", "cargo test"), ("wall_s", "3.0"), ("build_peak_mib", "50")]),
            ],
        );
        let out = m.run(&["table"], &[]);
        assert_eq!(out.status.code(), Some(1), "a failed run in the table: {}", text(&out.stderr));
        let table = text(&out.stdout);
        assert_eq!(
            table_lines(&table),
            [
                "`cargo build`, memory.max -, rustc 1.100.1-012345678:",
                "| default | 256 | profile | llvm | cgroup anon | 3, 0 | 11.0 (10.0–12.0) | 1100 (1000–1200) | 1500 (1500–1500) | 500 (490–510) (a) | 300 (300–300) (t) |",
                "| default | 256 | profile | clif rustc-1.100.1-4 | cgroup anon | 2, 1 | 17.5 (15.0–20.0) | 2100 (2000–2200) | 3500 (3500–3500) | 520 (520–520) (a) | 310 (310–310) (t) |",
                "| 1 | 16 | profile | llvm | cgroup anon | 2, 0 | 5.5 (5.0–6.0) | 450 (400–500) | 600 (600–600) | 300 (300–301) (a) | 200 (200–200) (t) |",
                "| 1 | 16 | profile | llvm | RSS sum | 2, 0 | 7.5 (7.0–8.0) | 900 | - | 301 (300–302) (a) | 200 (200–200) (t) |",
                "| default | 256 | profile | clif rustc-1.100.1-4 | cgroup anon | 1.59 | 1.91 | 2.33 | 1.04 | 1.03 |",
                "`cargo test`, memory.max -, rustc 1.100.1-012345678:",
                "| default | 256 | profile | llvm | cgroup anon | 1, 0 | 3.0 | 50 | - | - | - |",
                "- `cargo build`, memory.max -, rustc 1.100.1-012345678, jobs default, codegen-units 256, deps profile, \
                 clif rustc-1.100.1-4, run 2: exit 101, oom_kill 1, rustc killed by a signal: b, still running: b,link:t; \
                 at least: wall 9.0 s, build 1800 (cgroup anon), memory.peak 3500, rustc 540 (b), link 310 (t)",
            ],
            "{table}"
        );
    }

    #[test]
    fn the_memory_matrix_fetches_first_writes_the_machine_and_fails_when_a_build_failed() {
        let m = Measure::new("measure_matrix_failed", &[]);
        let env = [("MEASURE_RUNS", "1"), ("MEASURE_JOBS", "1"), ("MEASURE_CGUS", "16"), ("FAKE_CLIF_EXIT", "101")];
        let out = m.run(&["matrix", "cargo build --locked"], &env);
        assert_eq!(out.status.code(), Some(1), "{}{}", text(&out.stdout), text(&out.stderr));
        let calls = m.calls();
        assert!(calls[0].ends_with(" fetch --locked"), "fetched first: {calls:?}");
        assert_eq!(m.builds(), 2, "{calls:?}");
        let table = text(&out.stdout);
        let lines = table_lines(&table);
        assert!(lines.contains(&"| 1 | 16 | profile | clif rustc-1.100.1-4 | RSS sum | 0, 1 | - | - | - | - | - |"), "{table}");
        assert!(lines.iter().any(|l| l.starts_with("- ") && l.contains("run 1: exit 101")), "{table}");
        let machine = fs::read_to_string(m.dir.join("machine.txt")).unwrap();
        let memory = if cfg!(target_os = "linux") { ["model: ", "MemTotal"] } else { ["model, ", "memory bytes: "] };
        for want in ["cpus: ", "rustc fake"].into_iter().chain(memory) {
            assert!(machine.contains(want), "{want} in {machine}");
        }
        // Done already: nothing is built again, and the table still has the failed run.
        let out = m.run(&["matrix", "cargo build --locked"], &env[..3]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(m.builds(), 2);
    }

    #[test]
    fn the_memory_matrix_measures_again_for_another_command_limit_rustc_or_backend_build() {
        let m = Measure::new("measure_matrix_key", &[]);
        let base = [("MEASURE_RUNS", "1"), ("MEASURE_JOBS", "1"), ("MEASURE_CGUS", "16")];
        let matrix = |command: &str, more: &[(&str, &str)]| {
            let env: Vec<(&str, &str)> = base.iter().chain(more).copied().collect();
            let out = m.run(&["matrix", command], &env);
            assert_eq!(out.status.code(), Some(0), "{}{}", text(&out.stdout), text(&out.stderr));
            text(&out.stdout)
        };
        matrix("cargo build", &[]);
        assert_eq!(m.builds(), 2);
        matrix("cargo build", &[]);
        assert_eq!(m.builds(), 2, "the same question is answered");
        matrix("cargo build --locked", &[]);
        assert_eq!(m.builds(), 4, "another command");
        matrix("cargo build", &[("FAKE_RELEASE", "1.100.2")]);
        assert_eq!(m.builds(), 6, "another rustc");
        matrix("cargo build", &[("FAKE_BACKEND", "rustc-1.100.1-5")]);
        assert_eq!(m.builds(), 7, "another backend build: Cranelift's runs only");
        let cg = m.fake_cgroup("memory pids");
        let table = matrix("cargo build", &[("MEASURE_CGROUP_PARENT", &cg), ("MEASURE_MEMORY_MAX", "100M")]);
        assert_eq!(m.builds(), 9, "another memory.max");
        assert_eq!(
            table_lines(&table).iter().filter(|l| l.starts_with('`')).copied().collect::<Vec<_>>(),
            [
                "`cargo build`, memory.max -, rustc 1.100.1-012345678:",
                "`cargo build --locked`, memory.max -, rustc 1.100.1-012345678:",
                "`cargo build`, memory.max -, rustc 1.100.2-012345678:",
                "`cargo build`, memory.max 100M, rustc 1.100.1-012345678:",
            ],
            "{table}"
        );
        // A cgroup whose files can't be read measured nothing: `-`, never 0.
        let limited: Vec<_> = m.runs().into_iter().filter(|r| r["memory_max"] == "100M").collect();
        assert_eq!(limited.len(), 2);
        for r in limited {
            assert_eq!(
                (r["build_peak_from"].as_str(), r["build_peak_mib"].as_str(), r["cgroup_peak_mib"].as_str()),
                ("cgroup anon", "-", "-")
            );
        }
    }

    #[test]
    fn the_memory_limit_fails_before_the_build_without_a_cgroup_to_hold_it() {
        let m = Measure::new("measure_limit", &[]);
        let run = ["run", "llvm", "1", "default", "256", "cargo build"];
        let out = m.run(&run, &[("MEASURE_MEMORY_MAX", "100M")]);
        assert_eq!(out.status.code(), Some(69), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("MEASURE_MEMORY_MAX"), "{}", text(&out.stderr));
        let cg = m.fake_cgroup("pids");
        let out = m.run(&run, &[("MEASURE_MEMORY_MAX", "100M"), ("MEASURE_CGROUP_PARENT", &cg)]);
        assert_eq!(out.status.code(), Some(69), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("memory controller"), "{}", text(&out.stderr));
        assert!(m.calls().is_empty(), "no build ran: {:?}", m.calls());

        // The parent of this process's cgroup; a cgroup namespace's root, `0::/`, is its own.
        let out = Command::new("python3")
            .args(["-I", "-B", "-c"])
            .arg(format!(
                "import importlib.util as u\ns = u.spec_from_file_location('m', '{MEASURE_SCRIPT}')\nm = u.module_from_spec(s)\n\
                 s.loader.exec_module(m)\nprint(m.cgroup_parent('/'), m.cgroup_parent('/a/b.scope'), m.cgroup_parent('/a'))"
            ))
            .output()
            .unwrap();
        assert_eq!(text(&out.stdout).trim(), "/sys/fs/cgroup /sys/fs/cgroup/a /sys/fs/cgroup", "{}", text(&out.stderr));
    }

    /// Only Linux has the /proc that RSS is sampled from.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_memory_build_peak_without_a_cgroup_counts_the_detached_link() {
        let m = Measure::new("measure_rss_link", &[]);
        let rustc = m.dir.join("bin/rustc").display().to_string();
        let env = [("FAKE_RUSTC", rustc.as_str()), ("FAKE_RUSTC_MIB", "10"), ("FAKE_CC_MIB", "200"), ("FAKE_CC_SECS", "1.5")];
        let out = m.run(&["run", "llvm", "1", "default", "256", "cargo build"], &env);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let r = &m.runs()[0];
        assert_eq!(r["build_peak_from"], "RSS sum");
        let mib = |k: &str| r[k].parse::<u32>().unwrap_or_else(|_| panic!("{k}: {r:?}"));
        assert!(mib("link_peak_mib") >= 200, "{r:?}");
        assert!(mib("rustc_peak_mib") < 200, "{r:?}");
        assert!(mib("build_peak_mib") >= 200, "the link is the build's too: {r:?}");
    }

    #[test]
    fn the_memory_run_names_a_killed_rustc_and_builds_in_a_target_under_its_output() {
        let m = Measure::new("measure_killed", &[]);
        let rustc = m.dir.join("bin/rustc").display().to_string();
        let out = m.run(&["run", "clif", "1", "1", "16", "cargo build"], &[("FAKE_RUSTC", &rustc), ("FAKE_RUSTC_KILL", "1")]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        let r = &m.runs()[0];
        assert_eq!((r["exit"].as_str(), r["rustc_signaled"].as_str(), r["backend_build"].as_str()), ("137", "foo", "rustc-1.100.1-4"));
        let target = m.calls()[0].split(' ').next().unwrap().trim_start_matches("TARGET=").to_string();
        assert!(target.starts_with(&format!("{}/", m.dir.display())), "{target}");
        assert!(!Path::new(&target).exists(), "removed after the build: {target}");

        if !cfg!(target_os = "linux") {
            return; // no tmpfs to refuse
        }
        let out = m.run(&["run", "llvm", "1", "1", "16", "cargo build"], &[("MEASURE_TARGET_PARENT", "/dev/shm")]);
        assert_eq!(out.status.code(), Some(78), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("tmpfs"), "{}", text(&out.stderr));
        assert_eq!(m.calls().len(), 1, "no build in memory");
    }

    #[test]
    fn the_memory_top_takes_each_runs_largest_then_the_median_over_runs() {
        let m = Measure::new(
            "measure_top",
            &[run_line(&[("procs", "llvm-1.procs.tsv")]), run_line(&[("run", "2"), ("procs", "llvm-2.procs.tsv")])],
        );
        let head = "event\tpid\trole\tcrate\tkind\tdep\topt\tcgu\tdebug\tstart\twall_s\tmaxrss_kib\tstatus\n";
        let end =
            |role: &str, krate: &str, kind: &str, kib: u32| format!("end\t1\t{role}\t{krate}\t{kind}\t0\t0\t256\t0\t0\t1\t{kib}\t0\n");
        fs::write(
            m.dir.join("llvm-1.procs.tsv"),
            format!(
                "{head}start\t9\trustc\tbig\tlib\t\t\t\t\t0\t\t\t\n{}{}",
                end("rustc", "a", "lib", 102_400),
                end("link", "t", "t-1", 409_600)
            ),
        )
        .unwrap();
        // Two crates named `a` in one run, as a dependency and a workspace crate can be: the run's largest counts.
        fs::write(
            m.dir.join("llvm-2.procs.tsv"),
            format!(
                "{head}{}{}{}",
                end("rustc", "a", "lib", 307_200),
                end("rustc", "a", "lib", 51_200),
                end("rustc", "b", "test", 256_000)
            ),
        )
        .unwrap();
        let out = m.run(&["top", "default", "256"], &[]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let rows: Vec<String> =
            text(&out.stdout).lines().filter(|l| l.starts_with("| rustc") || l.starts_with("| link")).map(String::from).collect();
        assert_eq!(rows, ["| link | t | link | 400 | 1 |", "| rustc | b | test | 250 | 1 |", "| rustc | a | lib | 200 | 2 |"]);
        assert_eq!(m.run(&["top", "1", "256"], &[]).status.code(), Some(66), "no runs in that cell is an error");
    }

    #[test]
    fn the_memory_script_refuses_no_records_and_bad_arguments() {
        let m = Measure::new("measure_args", &[]);
        let out = m.run(&["table"], &[]);
        assert_eq!(out.status.code(), Some(66), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains("runs.tsv"), "{}", text(&out.stderr));
        let out = m.run(&[], &[]);
        assert_eq!(out.status.code(), Some(64));
        assert!(text(&out.stderr).contains("measure-memory.py matrix"), "the usage names the one command: {}", text(&out.stderr));
        for command in
            ["cargo build", "make", "cargo build --release", "cargo build --profile bench", "cargo +1.100.1 build --profile=bench"]
        {
            let backend = if command == "cargo build" { "gcc" } else { "llvm" };
            let out = m.run(&["run", backend, "1", "default", "256", command], &[]);
            assert_eq!(out.status.code(), Some(64), "{command}: {}", text(&out.stderr));
        }
        assert!(m.calls().is_empty(), "{:?}", m.calls());
    }

    /// The script as `RUSTC_WRAPPER`, around a fake rustc that holds 60 MiB and runs a linker that holds 150 MiB.
    /// `locals.py instructions` on transcripts of gdb: a variable that LLVM's build doesn't have at a line isn't left out. It
    /// passes, and is printed, with a value that LLVM's shows for it elsewhere in the function, and is an error with another.
    #[test]
    fn an_instruction_with_a_variable_only_the_backend_has_is_compared_with_llvms_other_lines() {
        const LOCALS_PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/patches/checks/locals.py");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("locals_instructions");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // One instruction on each of 350 lines, `late` in scope at 200 and, in another function, at 300.
        let transcript = |at_100: &str| -> String {
            (1..=350)
                .map(|line| {
                    let (function, more) = match line {
                        100 => ("main", at_100),
                        200 => ("main", "late = 7\n"),
                        300 => ("other", "late = 9\n"),
                        _ => ("main", ""),
                    };
                    format!("#0  optimized::{function} () at optimized.rs:{line}\n==variables\nline = {line}\n{more}==end\n")
                })
                .collect::<Vec<_>>()
                .concat()
        };
        fs::write(dir.join("llvm"), transcript("")).unwrap();
        let check = |at_100: &str| {
            fs::write(dir.join("clif"), transcript(at_100)).unwrap();
            let mut cmd = Command::new("python3");
            let out = cmd.args(["-I", LOCALS_PY, "instructions", "optimized.rs", "llvm", "clif"]).current_dir(&dir).output().unwrap();
            (out.status.code(), text(&out.stdout) + &text(&out.stderr))
        };
        let (code, said) = check("late = 7\n");
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("only on the backend: main, line 100: late = 7\n"), "{said}");
        assert!(said.contains(" 1 times only there"), "{said}");
        let (code, said) = check("late = <optimized out>\n");
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains(" 1 times none on the backend"), "{said}");
        for (what, variable) in [
            ("a value LLVM's never shows", "late = 987654\n"),
            ("a name LLVM's never shows", "not_there = 7\n"),
            ("another function's value", "late = 9\n"),
        ] {
            let (code, said) = check(variable);
            assert_eq!(code, Some(1), "{what}: {said}");
            assert!(said.contains("::error::main, line 100: "), "{what}: {said}");
        }
    }

    #[test]
    fn the_memory_wrapper_records_rustc_and_its_link_apart_and_exits_as_rustc_did() {
        use std::os::unix::process::ExitStatusExt;

        let m = Measure::new("measure_wrapper", &[]);
        let hold = |mib: u32, then: &str| {
            format!(
                "#!/usr/bin/env python3\nimport os, subprocess, sys\nb = bytearray({mib} << 20)\nfor i in range(0, len(b), 4096):\n    b[i] = 1\n{then}\n"
            )
        };
        script(&m.dir.join("cc"), &hold(150, "sys.exit(0)"));
        script(
            &m.dir.join("rustc"),
            &hold(
                60,
                "a = sys.argv[1:]\nlinker = [x[7:] for x in a if x.startswith('linker=')][-1]\nsubprocess.check_call([linker, '-o', 'out/foo-1'])\n\
                 e = os.environ['FAKE_EXIT']\nos.kill(os.getpid(), 9) if e == 'kill' else sys.exit(int(e))",
            ),
        );
        let records = m.dir.join("procs.tsv");
        let rustc = m.dir.join("rustc").display().to_string();
        let linker = format!("linker={}", m.dir.join("cc").display());
        let args =
            [rustc.as_str(), "--crate-name", "foo", "--crate-type", "bin", "-C", &linker, "-C", "opt-level=0", "-C", "codegen-units=16"];
        let env = |exit: &str| {
            [
                ("MEASURE_MEMORY_RECORDS", records.display().to_string()),
                ("MEASURE_MEMORY_LINKERS", m.dir.join("linkers").display().to_string()),
                ("FAKE_EXIT", exit.to_string()),
            ]
        };
        let out = Command::new(MEASURE_SCRIPT).args(args).envs(env("0")).output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        let lines = fs::read_to_string(&records).unwrap();
        let end = |role: &str| -> Vec<String> {
            lines
                .lines()
                .find(|l| l.starts_with("end\t") && l.split('\t').nth(2) == Some(role))
                .unwrap()
                .split('\t')
                .map(String::from)
                .collect()
        };
        let (rustc_end, link_end) = (end("rustc"), end("link"));
        assert_eq!(&rustc_end[3..9], ["foo", "bin", "0", "0", "16", "0"], "{lines}");
        assert_eq!(&link_end[3..5], ["foo", "foo-1"], "{lines}");
        let kib = |r: &[String]| r[11].parse::<u32>().unwrap();
        assert!((60 << 10..150 << 10).contains(&kib(&rustc_end)), "rustc's own peak, not its linker's: {lines}");
        assert!(kib(&link_end) >= 150 << 10, "{lines}");
        assert_eq!(lines.lines().filter(|l| l.starts_with("start\t")).count(), 2, "{lines}");
        assert_eq!(fs::read_link(m.dir.join("linkers/cc")).unwrap(), Path::new(MEASURE_SCRIPT), "named as the real linker");

        let out = Command::new(MEASURE_SCRIPT).args(args).envs(env("3")).output().unwrap();
        assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
        assert!(
            fs::read_to_string(&records).unwrap().lines().any(|l| l.starts_with("end\t") && l.ends_with("\t3")),
            "the exit is recorded"
        );
        let out = Command::new(MEASURE_SCRIPT).args(args).envs(env("kill")).output().unwrap();
        assert_eq!(out.status.signal(), Some(9), "killed as rustc was: {}", text(&out.stderr));
        assert!(fs::read_to_string(&records).unwrap().lines().any(|l| l.ends_with("\tsignal 9")), "the signal is recorded");
    }

    /// `locals.py steps` on transcripts of lldb: a variable that LLVM's build doesn't have at a line passes only with a
    /// value that LLVM's shows for it, in the same function and with the same type, at another stop.
    #[test]
    fn stepping_accepts_a_variable_only_the_backend_has_with_llvms_value_from_another_stop() {
        const LOCALS_PY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/patches/checks/locals.py");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("locals_steps");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // 250 lines of `main` with one variable each, enough for the check to count as one. `late` is also at 101, and in another function at 200.
        let transcript = |at_100: &str| -> String {
            (1..=250)
                .map(|line| {
                    let (function, more) = match line {
                        100 => ("main", at_100),
                        101 => ("main", "(u32) late = 7\n"),
                        200 => ("other", "(u32) late = 9\n"),
                        _ => ("main", ""),
                    };
                    format!(
                        "    frame #0: 0x0000555555555555 steps`locals::{function} at locals.rs:{line}:5\n\
                         (lldb) frame variable\n(u32) line = {line}\n{more}(lldb) thread step-in\n"
                    )
                })
                .collect::<Vec<_>>()
                .concat()
        };
        fs::write(dir.join("llvm.steps"), transcript("")).unwrap();
        let check = |at_100: &str| {
            fs::write(dir.join("clif.steps"), transcript(at_100)).unwrap();
            let mut cmd = Command::new("python3");
            cmd.args(["-I", LOCALS_PY, "steps", "locals.rs", "llvm.steps", "clif.steps"]).current_dir(&dir);
            let out = cmd.output().unwrap();
            (out.status.code(), text(&out.stdout) + &text(&out.stderr))
        };
        let (code, said) = check("(u32) late = 7\n");
        assert_eq!(code, Some(0), "{said}");
        assert!(said.contains("only on the backend: main, line 100: late = 7"), "{said}");
        for (what, variable) in [
            ("a value LLVM's never shows", "(u32) late = 987654\n"),
            ("a name LLVM's never shows", "(u32) not_there = 7\n"),
            ("another type", "(u64) late = 7\n"),
            ("another function's value", "(u32) late = 9\n"),
            ("no type, as in gdb", "late = 7\n"),
        ] {
            let (code, said) = check(variable);
            assert_eq!(code, Some(1), "{what}: {said}");
            assert!(said.contains("::error::main, line 100: "), "{what}: {said}");
        }
    }
}
