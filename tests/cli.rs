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
    use std::process::{Command, Output};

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
                "#!/bin/sh\necho \"WRAPPER=$RUSTC_WRAPPER BACKEND=$BRRRLIFT_BACKEND TARGET=$CARGO_TARGET_DIR ARGS=$*\"\nexit 3\n",
            );
            Self { dir }
        }

        fn run(&self, args: &[&str]) -> Output {
            Command::new(env!("CARGO_BIN_EXE_brrrlift"))
                .args(args)
                .env("RUSTC", self.dir.join("rustc"))
                .env("CARGO", self.dir.join("cargo"))
                .env("BRRRLIFT_HOME", self.dir.join("home"))
                .env("BRRRLIFT_RELEASES", format!("file://{}", self.dir.join("releases").display()))
                .env_remove("CARGO_TARGET_DIR")
                .env_remove("RUSTC_WRAPPER")
                .env_remove("BRRRLIFT_BACKEND")
                .output()
                .unwrap()
        }

        /// A release `rustc-1.99.1` holding `bytes`, with `sum` as its SHA-256 line.
        fn release(&self, bytes: &[u8], sum: &str) {
            let tag = self.dir.join("releases").join("rustc-1.99.1");
            fs::create_dir_all(&tag).unwrap();
            fs::write(tag.join(ASSET), bytes).unwrap();
            fs::write(tag.join("SHA256SUMS"), format!("{sum}  {ASSET}\n")).unwrap();
        }

        fn installed(&self) -> PathBuf {
            self.dir.join("home").join(format!("1.99.1-{}", &COMMIT[..9])).join(HOST).join("librustc_codegen_cranelift.so")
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
        for args in [&["path"][..], &["env"], &["cargo", "build"]] {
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

        let env = text(&w.run(&["env"]).stdout);
        assert!(env.contains(&format!("BRRRLIFT_BACKEND={}", w.installed().display())), "{env}");
        assert!(env.contains("CARGO_TARGET_DIR=target/brrrlift"), "{env}");

        // cargo's own exit code comes back.
        let out = w.run(&["cargo", "build", "--release"]);
        assert_eq!(out.status.code(), Some(3));
        let said = text(&out.stdout);
        assert!(said.contains(&format!("WRAPPER={}", env!("CARGO_BIN_EXE_brrrlift"))), "{said}");
        assert!(said.contains("TARGET=target/brrrlift ARGS=build --release"), "{said}");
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

    #[test]
    fn as_rustc_wrapper_it_adds_the_backend_and_bootstrap() {
        let w = World::new("wrapper", "1.99.1");
        let out = Command::new(env!("CARGO_BIN_EXE_brrrlift"))
            .arg(w.dir.join("rustc"))
            .args(["--crate-name", "x", "lib.rs"])
            .env("BRRRLIFT_BACKEND", "/b/lib.so")
            .env_remove("BRRRLIFT_INNER_WRAPPER")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout).trim(), "BOOTSTRAP=1 ARGS=--crate-name x lib.rs -Zcodegen-backend=/b/lib.so");
    }
}
