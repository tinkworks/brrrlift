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
            self.run_with_path(args, &std::env::var("PATH").unwrap())
        }

        fn run_with_path(&self, args: &[&str], path: &str) -> Output {
            Command::new(env!("CARGO_BIN_EXE_brrrlift"))
                .args(args)
                .env("PATH", path)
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
        let env = text(&w.run(&["env", "--tag", "rustc-1.99.1"]).stdout);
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
}
