//! The empty profile that every rustic-bko run of bko-holt's reads, so that
//! no profile of the machine's applies: not `/etc/rustic/rustic.toml`,
//! root's own (`~/.config/rustic`), nor one in the working directory, nor
//! their `[global.hooks]` (`run-before`, `run-after`), `[restore]` or other
//! options.  Load (every stage and run, dry and real), its plan's raw image
//! listing, `snapshot-layout` and `luks-headers` give the archiver
//! `-P FILE`, an empty file of bko-holt's own (holt-json.md, open question
//! 5's open point, approved 2026-12-10 by the user: "The archiver's empty
//! profile").
//!
//! What rustic-bko 0.12.0+backotter.7 does with `-P`
//! (`RusticConfig::merge_profile`):
//! - A value ending in `.toml` is the file's name as given, and an absolute
//!   one replaces each directory it is looked for in: `-P /ABS/X.toml` reads
//!   that file and nothing else.
//! - An empty file sets nothing; rustic logs only `[INFO] using config FILE`.
//! - A missing one would log `[WARN] using no config file, ...`, which load
//!   passes on as a warning, so the file is made before every run.
//!
//! `--help` and `--version` read no profile (clap answers them before the
//! config is merged): their calls go without.  restic-bko reads no profile
//! at all: nothing for it.

use std::path::{Path, PathBuf};

/// The profile's file name, in `RUN_DIR` or in a directory of a run's own.
pub const NAME: &str = "archiver-profile.toml";

/// The profile load's commands name: `RUN_DIR/archiver-profile.toml`.
pub fn path() -> String {
    format!("{}/{NAME}", super::RUN_DIR)
}

/// What goes right after ARCHIVER in each of its runs: `-P path()` for
/// rustic-bko, nothing for restic-bko.
pub fn args(archiver: &str) -> Vec<String> {
    if super::rawvol::is_restic(archiver) {
        Vec::new()
    } else {
        vec!["-P".to_string(), path()]
    }
}

/// Makes the empty profile AT (`path()` as a `Sys` sees it), 0600: one that
/// is there is emptied in place, a link refused, never written through.  Its
/// directory is made 0700 where missing, and set to 0700 anyway if it is
/// `RUN_DIR` or below.
pub fn make_at(at: &Path) -> std::io::Result<()> {
    if let Some(dir) = at.parent() {
        super::exec::mkdir_private(dir)?;
    }
    super::exec::write_regular(&at.to_string_lossy(), "", true)
}

/// The argv of an archiver that this process starts itself
/// (`luksfetch::run_dump`), the profile it names made.  As root that is
/// `path()` itself, which stays.  `snapshot-layout` and `luks-headers` run as
/// any user, though, who can't make `RUN_DIR`: the `-P` then names an empty
/// profile in a new directory of the run's own, in the temporary directory,
/// removed when this is dropped.  (A relative or empty `TMPDIR` makes a
/// relative `-P`, which rustic-bko looks for in each of its directories.)
pub struct Ready {
    pub argv: Vec<String>,
    /// The run's own directory, if it has one: it holds `NAME` alone, so
    /// `remove_dir` is enough.
    own_dir: Option<PathBuf>,
}

impl Drop for Ready {
    fn drop(&mut self) {
        if let Some(dir) = &self.own_dir {
            let _ = std::fs::remove_file(dir.join(NAME));
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// ARGV made `Ready`.  Only its first `-P path()` is replaced: a second would
/// still name the shared file (no caller passes two).  Without any
/// (restic-bko's) ARGV is left as it is and nothing is made.
pub fn ready(argv: &[String]) -> Result<Ready, String> {
    // autorewritten
    let mut ready = Ready {
        argv: argv.to_vec(),
        own_dir: None,
    };
    let shared = path();
    let Some(flag) = argv.windows(2).position(|w| w == ["-P", &shared]) else {
        return Ok(ready);
    };
    // The unit tests never write the real RUN_DIR, root or not.
    if !cfg!(test) && crate::sys::euid() == 0 {
        make_at(Path::new(&shared)).map_err(|e| not_made(&shared, &e))?;
        return Ok(ready);
    }
    let dir = new_own_dir()?;
    let own = dir.join(NAME).to_string_lossy().into_owned();
    // `ready` has the directory before the file is written, so a write that
    // fails removes it too.
    ready.own_dir = Some(dir);
    super::exec::write_regular(&own, "", true).map_err(|e| not_made(&own, &e))?;
    ready.argv[flag + 1] = own;
    Ok(ready)
}

/// Makes a new directory, 0700, in the temporary directory: never one that
/// was there (`create` fails on any name taken, a link included; another
/// name is tried then, 16 in all).
fn new_own_dir() -> Result<PathBuf, String> {
    // autorewritten
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    // Counts this process's tries, so no two of its runs share a name.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let tmp = std::env::temp_dir();
    let mut tries_left = 16;
    loop {
        let pid = std::process::id();
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        // The time too: a run that was killed may have left a directory with
        // the same process id and count.
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir = tmp.join(format!("bko-holt-profile.{pid}.{n}.{nanos}"));
        tries_left -= 1;
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries_left > 0 => {}
            Err(e) => return Err(not_made(&dir.to_string_lossy(), &e)),
        }
    }
}

/// The error when E kept the profile, or its directory, AT from being made.
fn not_made(at: &str, e: &std::io::Error) -> String {
    format!("{at}: the archiver's empty profile couldn't be made: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn words(argv: &[&str]) -> Vec<String> {
        argv.iter().map(ToString::to_string).collect()
    }

    /// AT is a directory, itself no link, that only its owner can use.
    fn assert_private_dir(at: &Path) {
        let m = std::fs::symlink_metadata(at).unwrap();
        assert!(m.is_dir(), "{at:?}");
        assert_eq!(m.mode() & 0o777, 0o700, "{at:?}");
    }

    /// AT is an empty file, itself no link, that only its owner can read.
    fn assert_empty_and_private(at: &Path) {
        let m = std::fs::symlink_metadata(at).unwrap();
        assert!(m.is_file(), "{at:?}");
        assert_eq!((m.len(), m.mode() & 0o777), (0, 0o600), "{at:?}");
    }

    #[test]
    fn the_profile_is_in_run_dir() {
        assert_eq!(path(), format!("{}/{NAME}", crate::load::RUN_DIR));
        assert!(path().ends_with("/bko-holt/archiver-profile.toml"));
        // rustic-bko reads that file and nothing else only if it's absolute.
        assert!(path().starts_with('/'));
    }

    #[test]
    fn every_archiver_but_restic_gets_the_profile() {
        for other in ["rustic-bko", "/root/rustic-bko", "/opt/restic/rustic", ""] {
            assert_eq!(args(other), ["-P".to_string(), path()], "{other:?}");
        }
        for restic in ["restic", "/usr/bin/restic-bko", "/opt/rustic/restic"] {
            assert!(args(restic).is_empty(), "{restic:?}");
        }
    }

    #[test]
    fn made_empty_and_private_with_its_directories() {
        let d = TempDir::new("archprofile-make");
        let at = d.path().join("run/bko-holt").join(NAME);
        make_at(&at).unwrap();
        assert_empty_and_private(&at);
        assert_private_dir(&d.path().join("run/bko-holt"));
        assert_private_dir(&d.path().join("run"));
    }

    #[test]
    fn a_profile_that_is_there_is_emptied_in_place() {
        let d = TempDir::new("archprofile-again");
        let at = d.path().join(NAME);
        std::fs::write(&at, "[global.hooks]\nrun-before = [\"touch /x\"]\n").unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o644)).unwrap();
        let before = std::fs::metadata(&at).unwrap().ino();
        make_at(&at).unwrap();
        assert_empty_and_private(&at);
        assert_eq!(std::fs::metadata(&at).unwrap().ino(), before);
    }

    #[test]
    fn a_link_or_a_directory_in_its_place_is_refused() {
        // autorewritten
        let d = TempDir::new("archprofile-link");
        let at = d.path().join(NAME);
        let other = d.path().join("other");
        std::fs::write(&other, "keep").unwrap();
        let missing = d.path().join("missing");
        for target in [&other, &missing] {
            symlink(target, &at).unwrap();
            assert!(make_at(&at).is_err(), "{target:?}");
            assert_eq!(std::fs::read_link(&at).unwrap(), *target);
            std::fs::remove_file(&at).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
        assert!(!missing.exists());

        std::fs::create_dir(&at).unwrap();
        assert!(make_at(&at).is_err());
        assert!(at.is_dir());
    }

    #[test]
    fn a_relative_place_or_one_with_dots_is_refused() {
        let dir = Path::new("archprofile-odd");
        for relative in [Path::new(NAME), &dir.join(NAME)] {
            assert!(make_at(relative).is_err(), "{relative:?}");
            assert!(!relative.exists() && !dir.exists(), "{relative:?}");
        }
        let d = TempDir::new("archprofile-odd");
        assert!(make_at(&d.path().join("a/../b").join(NAME)).is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_argv_without_the_profile_is_left_alone() {
        // autorewritten
        let ours = path();
        for argv in [
            &[][..],
            &["-P"],
            &["restic-bko", "--repo", "/r", "dump", "latest", "/x"],
            &["rustic-bko", "-P", "/etc/archiver-profile.toml", "dump"],
            &["rustic-bko", &ours],
            &["rustic-bko", "-P", "x", &ours, "-P"],
            &["rustic-bko", &format!("-P{ours}")],
        ] {
            let run = ready(&words(argv)).unwrap();
            assert_eq!(run.argv, argv);
            assert!(run.own_dir.is_none(), "{argv:?}");
        }
    }

    /// Only the value of the first `-P path()` is replaced, wherever it is.
    #[test]
    fn the_first_profile_becomes_one_of_the_runs_own() {
        // autorewritten
        let ours = path();
        for (argv, at) in [
            (&["rustic-bko", "-P", &ours, "dump", "latest:/x"][..], 2),
            (&["-P", &ours], 1),
            (&["rustic-bko", "dump", "-P", &ours], 3),
            (&["rustic-bko", "-P", &ours, "-P", &ours], 2),
            (&["rustic-bko", "-P", "-P", &ours], 3),
            (&["rustic-bko", &ours, "-P", "x", "-P", &ours], 5),
        ] {
            let run = ready(&words(argv)).unwrap();
            let own = &run.argv[at];
            assert_ne!(*own, ours);
            assert!(Path::new(own).ends_with(NAME), "{own}");
            assert_empty_and_private(Path::new(own));

            let mut expected = words(argv);
            expected[at].clone_from(own);
            assert_eq!(run.argv, expected);
        }
    }

    #[test]
    fn a_runs_own_directory_is_private_unshared_and_goes_with_it() {
        // autorewritten
        let argv = words(&["rustic-bko", "-P", &path(), "dump"]);
        let runs: Vec<Ready> = (0..3).map(|_| ready(&argv).unwrap()).collect();
        let dirs: Vec<PathBuf> = runs
            .iter()
            .map(|run| Path::new(&run.argv[2]).parent().unwrap().to_path_buf())
            .collect();
        let prefix = format!("bko-holt-profile.{}.", std::process::id());
        for (i, dir) in dirs.iter().enumerate() {
            assert!(!dirs[..i].contains(dir), "shared: {dir:?}");
            assert_eq!(dir.parent().unwrap(), std::env::temp_dir());
            let name = dir.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with(&prefix), "{name}");
            assert_private_dir(dir);
        }
        // It goes even if the file is gone already.
        std::fs::remove_file(&runs[1].argv[2]).unwrap();
        for (i, run) in runs.into_iter().enumerate() {
            assert!(dirs[i..].iter().all(|dir| dir.exists()));
            drop(run);
            assert!(!dirs[i].exists());
        }
    }

    /// Two temporary directories that fail: one is missing; the other's name
    /// isn't UTF-8, so the run's directory can be made there but its file
    /// can't.  `TMPDIR` is the whole process's: this test runs itself again,
    /// in a process of its own, for each.  Only on Linux: the error's
    /// number isn't the same everywhere (Haiku's differs).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failure_says_why_and_leaves_nothing() {
        // autorewritten
        use std::os::unix::ffi::OsStrExt;
        const AGAIN: &str = "BKO_TEST_ARCHPROFILE_AGAIN";
        if std::env::var_os(AGAIN).is_some() {
            let failed = ready(&words(&["rustic-bko", "-P", &path()])).err();
            println!("<{}>", failed.unwrap());
            return;
        }
        let (_crate, module) = module_path!().split_once("::").unwrap();
        let this = format!("{module}::a_failure_says_why_and_leaves_nothing");
        let d = TempDir::new("archprofile-tmpdir");
        let missing = d.path().join("missing");
        let not_utf8 = d.path().join(std::ffi::OsStr::from_bytes(b"odd\xff"));
        let mut failing = vec![(&missing, "")];
        // Not every file system takes a name that isn't UTF-8.
        if std::fs::create_dir(&not_utf8).is_ok() {
            failing.push((&not_utf8, "/archiver-profile.toml"));
        }
        for (tmp, file) in failing {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([&this, "--exact", "--nocapture"])
                .env(AGAIN, "1")
                .env("TMPDIR", tmp)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            let start = format!("<{}/bko-holt-profile.", tmp.display());
            let end = format!(
                "{file}: the archiver's empty profile couldn't be made: \
                 No such file or directory (os error 2)>"
            );
            assert!(out.status.success(), "{said}");
            assert!(said.contains(&start) && said.contains(&end), "{said}");
        }
        // Nothing is left: no `missing`, and nothing in the other.
        for left in std::fs::read_dir(d.path()).unwrap() {
            let left = left.unwrap().path();
            assert_eq!(left, not_utf8);
            assert_eq!(std::fs::read_dir(left).unwrap().count(), 0);
        }
    }
}
