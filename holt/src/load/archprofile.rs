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
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn rustic_gets_the_profile_restic_nothing() {
        assert_eq!(args("rustic-bko"), ["-P", &path()]);
        assert_eq!(args("/root/rustic-bko"), ["-P", &path()]);
        assert!(args("/usr/bin/restic-bko").is_empty());
        assert!(path().ends_with("/bko-holt/archiver-profile.toml"));
        assert!(path().starts_with(super::super::RUN_DIR));
    }

    #[test]
    fn made_empty_private_and_never_through_a_link() {
        let d = TempDir::new("archprofile-make");
        let at = d.path().join("run/bko-holt").join(NAME);
        make_at(&at).unwrap();
        let m = std::fs::metadata(&at).unwrap();
        assert_eq!((m.len(), m.permissions().mode() & 0o777), (0, 0o600));
        let dm = std::fs::metadata(at.parent().unwrap()).unwrap();
        assert_eq!(dm.permissions().mode() & 0o777, 0o700);
        // A profile someone filled is emptied in place.
        std::fs::write(&at, "[global.hooks]\nrun-before = [\"touch /x\"]\n").unwrap();
        make_at(&at).unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"");
        // A link there is refused, its target untouched.
        let other = d.path().join("other");
        std::fs::write(&other, "keep").unwrap();
        std::fs::remove_file(&at).unwrap();
        std::os::unix::fs::symlink(&other, &at).unwrap();
        assert!(make_at(&at).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep");
    }

    #[test]
    fn ready_points_the_profile_at_a_file_of_its_own() {
        let a = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        // No profile asked (restic-bko): as given, nothing made.
        let plain = a(&["restic-bko", "--repo", "/r", "dump", "latest", "/x"]);
        assert_eq!(ready(&plain).unwrap().argv, plain);
        let mut argv = a(&["rustic-bko", "--repository", "/r", "dump", "latest:/x"]);
        argv.splice(1..1, args("rustic-bko"));
        let r = ready(&argv).unwrap();
        assert_eq!(r.argv.len(), argv.len());
        assert_eq!((r.argv[1].as_str(), &r.argv[3..]), ("-P", &argv[3..]));
        let file = PathBuf::from(&r.argv[2]);
        assert!(file.ends_with(NAME) && file != Path::new(&path()), "{file:?}");
        let m = std::fs::symlink_metadata(&file).unwrap();
        assert!(m.is_file() && m.len() == 0 && m.permissions().mode() & 0o777 == 0o600);
        let dir = file.parent().unwrap().to_path_buf();
        let dm = std::fs::symlink_metadata(&dir).unwrap();
        assert!(dm.is_dir() && dm.permissions().mode() & 0o777 == 0o700);
        // Two at once never share one; each gone with its run.
        let r2 = ready(&argv).unwrap();
        assert_ne!(r2.argv[2], r.argv[2]);
        drop(r);
        assert!(!dir.exists() && Path::new(&r2.argv[2]).exists());
    }
}
