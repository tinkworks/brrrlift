//! What old backends leave in `target/brrrlift`. cargo gives another backend's crates other file names (`version` in
//! `main.rs`), so the old ones stay beside them; this removes them once the crates of `KEPT` backends are there.

use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process;

/// How many backends' crates a target directory holds. More than one, so going back and forth between two toolchains or
/// two tags compiles nothing again.
const KEPT: usize = 3;
/// The backends that built in a target directory, one SHA-256 a line, oldest first.
const FILE: &str = "brrrlift-backends";
/// The line for crates that were there before the file was: an older brrrlift's, or a build's with `brrrlift env`.
const UNRECORDED: &str = "unrecorded";
/// Where what is being removed waits, inside the target directory, so that `cargo clean` takes it too.
const OLD: &str = ".brrrlift-old";
/// Held by every cargo that builds in a profile's directory: shared by 1.100, exclusively by one without `.cargo-build-lock`.
const LOCK: &str = ".cargo-lock";
/// What a profile's directory holds of compiled crates. The fingerprints go first: without them cargo takes nothing that
/// is left for up to date. What cargo puts beside them (the programs) and any other file stays.
const CRATES: [&str; 5] = [".fingerprint", "build", "deps", "incremental", "examples"];

/// Notes that the backend `id` builds in `dir`, and removes the crates there first when they are of `KEPT` others. What to
/// tell the user, if anything. An error changes nothing about what cargo compiles, only what stays on the disk.
pub(crate) fn note_backend(dir: &Path, id: &str) -> Result<Option<String>, String> {
    // Left by a run that was stopped.
    remove_old(dir)?;
    let file = dir.join(FILE);
    let mut ids: Vec<String> = match fs::read_to_string(&file) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(e) if e.kind() == ErrorKind::NotFound && profiles(dir)?.is_empty() => Vec::new(),
        Err(e) if e.kind() == ErrorKind::NotFound => vec![UNRECORDED.to_owned()],
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if ids.iter().any(|had| had == id) {
        return Ok(None);
    }
    let mut told = (!ids.is_empty()).then(|| "another backend than built here before: compiling every crate again".to_owned());
    if ids.len() >= KEPT {
        if set_aside(dir)? {
            told = Some(format!("a new backend: removing the crates that {} others compiled in {}", ids.len(), dir.display()));
            ids.clear();
        } else {
            told = Some(format!("a build runs in {}: the crates of older backends stay until the next new one", dir.display()));
        }
    }
    ids.push(id.to_owned());
    // Whole or not at all; of two runs at once, one's line may be lost, and is written again by its next run.
    let part = dir.join(format!("{FILE}.{}", process::id()));
    let written = fs::write(&part, ids.join("\n") + "\n").and_then(|()| fs::rename(&part, &file));
    if let Err(e) = written {
        let _ = fs::remove_file(&part);
        return Err(format!("{}: {e}", file.display()));
    }
    remove_old(dir)?;
    Ok(told)
}

/// The directories in `dir` that cargo builds a profile in: `debug`, or `<target>/debug`. No symlink is followed.
fn profiles(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    for sub in subdirectories(dir)? {
        if sub.join(LOCK).is_file() {
            found.push(sub);
        } else {
            found.extend(subdirectories(&sub)?.into_iter().filter(|d| d.join(LOCK).is_file()));
        }
    }
    Ok(found)
}

fn subdirectories(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).map_err(read)? {
        let entry = entry.map_err(read)?;
        if entry.file_type().map_err(read)?.is_dir() {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Moves every profile's crates to `OLD`, holding cargo's locks: a build that starts meanwhile waits, and finds none.
/// False, and nothing moved, when a build runs.
fn set_aside(dir: &Path) -> Result<bool, String> {
    let profiles = profiles(dir)?;
    let mut locks = Vec::new();
    for profile in &profiles {
        let path = profile.join(LOCK);
        let lock = File::options().read(true).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        match lock.try_lock() {
            Ok(()) => locks.push(lock),
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(e)) => return Err(format!("can't lock {}: {e}", path.display())),
        }
    }
    for (n, profile) in profiles.iter().enumerate() {
        let old = dir.join(OLD).join(format!("{}-{n}", process::id()));
        fs::create_dir_all(&old).map_err(|e| format!("{}: {e}", old.display()))?;
        for name in CRATES {
            match fs::rename(profile.join(name), old.join(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(format!("can't move {}: {e}", profile.join(name).display())),
                _ => {}
            }
        }
    }
    Ok(true)
}

/// Deletes what `set_aside` moved, without the locks: it can take seconds. Another run may be deleting it too.
fn remove_old(dir: &Path) -> Result<(), String> {
    let old = dir.join(OLD);
    match fs::remove_dir_all(&old) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(format!("can't remove {}: {e}", old.display())),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::tests::tmpdir;

    /// A target directory with crates in `debug` and `<target>/release`, and what isn't cargo's to remove.
    fn target(name: &str) -> PathBuf {
        let dir = tmpdir().join(name);
        let _ = fs::remove_dir_all(&dir);
        for file in [
            "debug/.cargo-lock",
            "debug/app",
            "debug/build/a",
            "debug/deps/b",
            "debug/.fingerprint/c",
            "debug/incremental/d",
            "wasm32-wasip1/release/.cargo-lock",
            "wasm32-wasip1/release/deps/b",
            "criterion/deps/baseline",
        ] {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        dir
    }

    fn note(dir: &Path, id: &str) -> Option<String> {
        note_backend(dir, id).unwrap()
    }

    fn has_crates(dir: &Path) -> bool {
        let found = CRATES.iter().any(|c| dir.join("debug").join(c).exists());
        assert_eq!(found, dir.join("wasm32-wasip1/release/deps").exists());
        found
    }

    #[test]
    fn the_crates_of_three_backends_stay_and_a_fourth_removes_them() {
        let dir = target("sweep_limit");
        fs::write(dir.join(FILE), "a\n").unwrap();
        assert_eq!(note(&dir, "a"), None);
        assert!(note(&dir, "b").unwrap().contains("compiling every crate again"));
        assert!(note(&dir, "c").is_some());
        for id in ["a", "b", "c", "a"] {
            assert_eq!(note(&dir, id), None, "going back is no new backend");
        }
        assert!(has_crates(&dir));
        assert!(note(&dir, "d").unwrap().contains("removing the crates that 3 others"));
        assert!(!has_crates(&dir));
        assert!(!dir.join(OLD).exists());
        assert!(dir.join("debug/app").exists() && dir.join("criterion/deps/baseline").exists(), "only compiled crates go");
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), "d\n");
        assert_eq!(note(&dir, "d"), None);
    }

    #[test]
    fn crates_that_were_there_before_count_as_one_backends() {
        let dir = target("sweep_unrecorded");
        assert!(note(&dir, "a").is_some());
        assert!(note(&dir, "b").is_some() && has_crates(&dir));
        assert!(note(&dir, "c").is_some() && !has_crates(&dir));
        let new = tmpdir().join("sweep_new");
        let _ = fs::remove_dir_all(&new);
        fs::create_dir_all(&new).unwrap();
        assert_eq!(note(&new, "a"), None, "a first build has nothing to say");
    }

    #[test]
    fn nothing_is_removed_under_a_running_build() {
        let dir = target("sweep_running");
        fs::write(dir.join(FILE), "a\nb\nc\n").unwrap();
        // As cargo 1.100 holds it; an older one holds it exclusively.
        let cargo = File::open(dir.join("wasm32-wasip1/release").join(LOCK)).unwrap();
        cargo.lock_shared().unwrap();
        assert!(note(&dir, "d").unwrap().contains("a build runs"));
        assert!(has_crates(&dir), "not even the other profile's");
        assert_eq!(note(&dir, "d"), None);
        drop(cargo);
        assert!(note(&dir, "e").unwrap().contains("removing the crates that 4 others"));
        assert!(!has_crates(&dir));
    }

    #[test]
    fn what_a_stopped_run_left_is_removed_and_a_list_that_cant_be_read_is_an_error() {
        let dir = target("sweep_left");
        fs::create_dir_all(dir.join(OLD).join("1-0/deps")).unwrap();
        fs::write(dir.join(FILE), "a\n").unwrap();
        assert_eq!(note(&dir, "a"), None);
        assert!(!dir.join(OLD).exists());
        fs::remove_file(dir.join(FILE)).unwrap();
        fs::create_dir(dir.join(FILE)).unwrap();
        assert!(note_backend(&dir, "a").unwrap_err().contains(FILE));
        assert!(has_crates(&dir));
    }
}
