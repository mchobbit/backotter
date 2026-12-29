//! Setup step 2: the bundle installed (docs/design/bko-backup.md, decision
//! 4, open question 2).  The bundle is the `backup-bin` set
//! (`SHA256SUMS` naming `linux-<arch>/{bko-backup, bko-holt, rustic-bko}`),
//! as the release tarball and the image's partition 1 carry it; or an
//! installed bundle (the names plain).  Setup runs the bundle's own
//! bko-backup: the source is the folder it runs from, its `SHA256SUMS`
//! there or one folder up (the tarball's top).  Every file is checked
//! against the sums before anything is copied, and the running program
//! must be the bundle's bko-backup.  `/usr/local/lib` and
//! `/usr/local/sbin` (and the folders above) must be closed to other users
//! before anything is written.  The copy goes to
//! `/usr/local/lib/backotter/`, written whole beside it, checked, then
//! swapped in at once (the sums flat), and `/usr/local/sbin/bko-backup` is
//! a link to the installed bko-backup, for people to type (the timer and
//! the cron line run the bundle's path).  Then `bundle::verify` checks it
//! as every run does.
//!
//! The package's bko-backup (`/usr/libexec/backotter/`, run/place.rs)
//! copies and links nothing: its bundle is checked where it is
//! (`in_place`), and what else a person may start by typing `bko-backup` is
//! said (`first_on_path`).

use crate::exit::{Exit, Stop};
use crate::run::bundle::{self, HOLT, RUSTIC, SUMS};
use crate::run::place::beside;
use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const BACKUP: &str = "bko-backup";

/// The bundle's three programs.
pub const FILES: [&str; 3] = [BACKUP, HOLT, RUSTIC];

/// The `linux-<arch>` folder name for this machine's architecture.
pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        a => a,
    }
}

fn fail(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "bundle", text)
}

/// A bundle found: each of `FILES` with where it is and its sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub sums: PathBuf,
    pub files: Vec<(String, PathBuf, String)>,
}

/// The bundle around FOLDER, for ARCH: `FOLDER/SHA256SUMS` (names plain,
/// or under `linux-ARCH/` with the files in `FOLDER/linux-ARCH/`), else
/// `FOLDER/../SHA256SUMS` naming `linux-ARCH/NAME` (FOLDER being that
/// `linux-ARCH`).
///
/// # Errors
///
/// No sums, or sums that don't name the three programs for ARCH.
pub fn find(folder: &Path, arch: &str) -> Result<Source, Stop> {
    let mut tried = Vec::new();
    let mut candidates = vec![folder.to_path_buf()];
    if let Some(up) = folder.parent() {
        candidates.push(up.to_path_buf());
    }
    for top in candidates {
        let sums = top.join(SUMS);
        tried.push(sums.display().to_string());
        let Ok(text) = std::fs::read_to_string(&sums) else {
            continue;
        };
        let mut files = Vec::new();
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            let Some((hash, name)) = l.split_once("  ").or_else(|| l.split_once(" *")) else {
                return Err(fail(format!(
                    "{}: {l:?} isn't `HASH  NAME`",
                    sums.display()
                )));
            };
            let name = name.trim_end();
            if !crate::rustic::parse::is_id(hash) {
                return Err(fail(format!(
                    "{}: {l:?} isn't `HASH  NAME`",
                    sums.display()
                )));
            }
            let (dir, base) = match name.split_once('/') {
                Some((d, b)) => (Some(d), b),
                None => (None, name),
            };
            if dir.is_some_and(|d| d != format!("linux-{arch}")) {
                continue;
            }
            if !FILES.contains(&base) {
                continue;
            }
            let at = match dir {
                Some(d) => top.join(d).join(base),
                None => top.join(base),
            };
            files.push((base.to_string(), at, hash.to_string()));
        }
        for need in FILES {
            let n = files.iter().filter(|(n, _, _)| n == need).count();
            if n > 1 {
                return Err(fail(format!(
                    "{} names {need} for linux-{arch} twice",
                    sums.display()
                )));
            }
            if n == 0 {
                return Err(fail(format!(
                    "{} doesn't name {need} for linux-{arch}",
                    sums.display()
                )));
            }
        }
        return Ok(Source { sums, files });
    }
    Err(fail(format!(
        "no bundle here: none of {} is there (run the bko-backup of a backup-bin set, from its tarball or a stick)",
        tried.join(", ")
    )))
}

/// Each file of SRC read and checked against its sum; RUNNING, the
/// running program's bytes, must be its bko-backup.
///
/// # Errors
///
/// A file that can't be read or has another sum; another bko-backup
/// running.
fn read_checked(src: &Source, running: &[u8]) -> Result<Vec<(String, Vec<u8>, String)>, Stop> {
    let mut out = Vec::new();
    for (name, at, want) in &src.files {
        let b = std::fs::read(at).map_err(|e| fail(format!("{}: {e}", at.display())))?;
        let got = bko_holt::bytes::sha256_hex(&b);
        if got != *want {
            return Err(fail(format!(
                "{} has SHA-256 {got}, {} says {want}: the bundle is damaged",
                at.display(),
                src.sums.display()
            )));
        }
        if name == BACKUP && b != running {
            return Err(fail(format!(
                "this bko-backup isn't the bundle's {}: run that one's setup",
                at.display()
            )));
        }
        out.push((name.clone(), b, got));
    }
    Ok(out)
}

/// Writes BYTES as NAME in DIR, mode MODE: `.NAME.new` made new (never
/// through a link), synced, renamed over NAME.
fn put(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
    let tmp = dir.join(format!(".{name}.new"));
    let p = dir.join(name);
    let _ = std::fs::remove_file(&tmp);
    let w = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, &p)
    })();
    w.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't write {}: {e}", p.display())
    })
}

/// The nearest of P and the folders above it that is there.
fn nearest(p: &Path) -> &Path {
    let mut at = p;
    while std::fs::symlink_metadata(at).is_err() {
        match at.parent() {
            Some(up) => at = up,
            None => break,
        }
    }
    at
}

/// Whether DEST and SBIN can hold what root runs: each, or the nearest
/// folder above it that is there, and every folder above that, belongs to
/// root (or this user) and no one else can write it (`bundle::verify`'s
/// rule).  Checked before anything is written: a group that could write
/// /usr/local/sbin could replace the link root runs.
///
/// # Errors
///
/// Exit 1, naming the folder and what to do.
pub fn check_places(dest: &Path, sbin: Option<&Path>) -> Result<(), Stop> {
    for p in std::iter::once(dest).chain(sbin) {
        bundle::closed_dir(nearest(p)).map_err(|e| {
            fail(format!(
                "{e}: the bundle can't be installed there safely (chmod go-w, chown root, then run setup again)"
            ))
        })?;
    }
    Ok(())
}

/// FROM put at TO in one step: exchanged with what is at TO
/// (`renameat2(RENAME_EXCHANGE)`, so TO is never missing nor mixed), the
/// earlier one then at FROM; where the kernel or file system can't
/// exchange, TO moved aside first, then FROM renamed (a moment without
/// TO).  Ok(true): something was at TO and is now at FROM.
fn swap_in(from: &Path, to: &Path) -> std::io::Result<bool> {
    if std::fs::symlink_metadata(to).is_err() {
        std::fs::rename(from, to)?;
        return Ok(false);
    }
    match exchange(from, to) {
        Ok(()) => Ok(true),
        Err(e) if matches!(e.raw_os_error(), Some(22 | 38 | 95)) => {
            // EINVAL, ENOSYS, EOPNOTSUPP: no exchange here.
            let aside = from.with_extension("old");
            let _ = std::fs::remove_dir_all(&aside);
            std::fs::rename(to, &aside)?;
            if let Err(e) = std::fs::rename(from, to) {
                let _ = std::fs::rename(&aside, to);
                return Err(e);
            }
            std::fs::rename(&aside, from)?;
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "linux")]
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    #[cfg(target_arch = "x86_64")]
    const SYS_RENAMEAT2: std::os::raw::c_long = 316;
    #[cfg(target_arch = "aarch64")]
    const SYS_RENAMEAT2: std::os::raw::c_long = 276;
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const SYS_RENAMEAT2: std::os::raw::c_long = -1;
    const AT_FDCWD: std::os::raw::c_int = -100;
    const RENAME_EXCHANGE: std::os::raw::c_uint = 2;
    // SAFETY: syscall(2) is variadic in C; renameat2 takes two directory
    // descriptors, two NUL-terminated paths and flags.
    unsafe extern "C" {
        fn syscall(n: std::os::raw::c_long, ...) -> std::os::raw::c_long;
    }
    if SYS_RENAMEAT2 < 0 {
        return Err(std::io::Error::from_raw_os_error(38));
    }
    let ca = std::ffi::CString::new(a.as_os_str().as_bytes())?;
    let cb = std::ffi::CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: CA and CB are NUL-terminated and live through the call.
    let r = unsafe {
        syscall(
            SYS_RENAMEAT2,
            AT_FDCWD,
            ca.as_ptr(),
            AT_FDCWD,
            cb.as_ptr(),
            RENAME_EXCHANGE,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn exchange(_a: &Path, _b: &Path) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(38))
}

/// A bundle written and checked, not yet in its place (`stage`): setup
/// runs its rustic-bko meanwhile, and `commit` puts it in place once the
/// repository is judged and made.  Dropped uncommitted, a new one is
/// removed: the earlier bundle stays as it was.
pub struct Staged {
    /// Where its programs are now: DEST itself (the same bundle is
    /// there), or `.NAME.new` beside it.
    dir: PathBuf,
    dest: PathBuf,
    /// DIR is a new one, to be swapped in.
    fresh: bool,
    committed: bool,
    /// The package's (`in_place`): its sums when it was checked.
    package: Option<Vec<(String, String)>>,
}

impl Staged {
    /// Where the bundle's programs are until `commit`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The bundle put in DEST's place in one step (`swap_in`), the earlier
    /// one removed after; then checked as runs check it, and the link
    /// `SBIN/bko-backup` to it (SBIN None: no link, for tests that can't
    /// write one).  The lines said.
    ///
    /// # Errors
    ///
    /// Exit 1: it couldn't be put in place, `bundle::verify` refuses it,
    /// or something else is at the link's place.
    pub fn commit(mut self, sbin: Option<&Path>) -> Result<Vec<String>, Stop> {
        let mut said = Vec::new();
        if self.fresh {
            let parent = self.dest.parent().unwrap_or(Path::new("/"));
            let had = swap_in(&self.dir, &self.dest)
                .map_err(|e| fail(format!("can't put {} in place: {e}", self.dest.display())))?;
            self.committed = true;
            std::fs::File::open(parent)
                .and_then(|d| d.sync_all())
                .map_err(|e| fail(format!("{}: {e}", parent.display())))?;
            if had {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
            said.push(format!(
                "installed the bundle (bko-backup, bko-holt, rustic-bko) in {}",
                self.dest.display()
            ));
        }
        self.committed = true;
        let now = bundle::verify(&self.dest)?;
        let dest = self.dest.display();
        match &self.package {
            Some(sums) if *sums == now => {
                said.push(format!("the package's bundle stays in {dest}"));
            }
            Some(_) => said.push(format!(
                "the package's bundle in {dest} was upgraded while setup ran: the backups from now on use the new one"
            )),
            None if !self.fresh => said.push(format!("the bundle in {dest} is this one")),
            None => {}
        }
        if let Some(sbin) = sbin {
            said.extend(link(&self.dest.join(BACKUP), sbin)?);
        }
        Ok(said)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.fresh && !self.committed {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// SRC, RUNNING the running program's bytes, made ready to go to DEST: a
/// new bundle is written whole into a folder beside DEST (`.NAME.new`,
/// 0755), synced and checked as runs check it; the same bundle there
/// already is taken as it is.  Nothing at DEST changes until `commit`, so
/// an install that stops leaves the earlier bundle or the new one, never a
/// mix.
///
/// # Errors
///
/// Exit 1: a folder others could write (`check_places`, SBIN's too), a
/// source file that isn't the one its sums name, a write that failed, or
/// a bundle `bundle::verify` refuses.
pub fn stage(
    src: &Source,
    dest: &Path,
    sbin: Option<&Path>,
    running: &[u8],
) -> Result<Staged, Stop> {
    check_places(dest, sbin)?;
    let files = read_checked(src, running)?;
    let same_place = src.files.iter().all(|(n, at, _)| {
        std::fs::canonicalize(at).ok() == std::fs::canonicalize(dest.join(n)).ok()
    });
    let installed: Option<Vec<(String, String)>> = std::fs::read_to_string(dest.join(SUMS))
        .ok()
        .and_then(|t| bundle::parse(&t).ok());
    let same = installed.as_ref().is_some_and(|l| {
        files
            .iter()
            .all(|(n, _, h)| l.iter().any(|(m, g)| m == n && g == h))
    }) && bundle::verify(dest).is_ok();
    if same_place || same {
        return Ok(Staged {
            dir: dest.to_path_buf(),
            dest: dest.to_path_buf(),
            fresh: false,
            committed: false,
            package: None,
        });
    }
    let (Some(parent), Some(new)) = (dest.parent(), beside(dest)) else {
        return Err(fail(format!("{} names no folder", dest.display())));
    };
    if !parent.is_dir() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)
            .map_err(|e| fail(format!("can't make {}: {e}", parent.display())))?;
    }
    // A stopped install's: never a link followed.
    match std::fs::symlink_metadata(&new) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(&new),
        Ok(_) => std::fs::remove_file(&new),
        Err(_) => Ok(()),
    }
    .map_err(|e| fail(format!("can't remove {}: {e}", new.display())))?;
    std::fs::DirBuilder::new()
        .mode(0o755)
        .create(&new)
        .map_err(|e| fail(format!("can't make {}: {e}", new.display())))?;
    // From here on, dropped: removed.
    let staged = Staged {
        dir: new,
        dest: dest.to_path_buf(),
        fresh: true,
        committed: false,
        package: None,
    };
    let new = &staged.dir;
    std::fs::set_permissions(new, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .map_err(|e| fail(format!("{}: {e}", new.display())))?;
    let mut sums = String::new();
    for (name, bytes, hash) in &files {
        put(new, name, bytes, 0o755).map_err(fail)?;
        let _ = writeln!(sums, "{hash}  {name}");
    }
    put(new, SUMS, sums.as_bytes(), 0o644).map_err(fail)?;
    std::fs::File::open(new)
        .and_then(|d| d.sync_all())
        .map_err(|e| fail(format!("{}: {e}", new.display())))?;
    bundle::verify(new)?;
    Ok(staged)
}

/// The package's bundle in DIR, taken where it is: checked as runs check
/// it, its bko-backup the running program (its bytes RUNNING).  `commit`
/// then only checks it again.
///
/// # Errors
///
/// Exit 1: `bundle::verify` refuses it, or its sums name no bko-backup;
/// exit 4 (`upgraded`): they name another than the running one, the package
/// having been upgraded since it started.
pub fn in_place(dir: &Path, running: &[u8]) -> Result<Staged, Stop> {
    let sums = bundle::verify(dir)?;
    let named = sums.iter().find(|(n, _)| n == BACKUP);
    let running = bko_holt::bytes::sha256_hex(running);
    bundle::same_sum(dir, named.map(|(_, h)| h.as_str()), &running)?;
    Ok(Staged {
        dir: dir.to_path_buf(),
        dest: dir.to_path_buf(),
        fresh: false,
        committed: false,
        package: Some(sums),
    })
}

/// What SBIN's `bko-backup` (`/usr/local/sbin`, before the package's
/// `/usr/sbin` on PATH) is, when it isn't OURS, the package's: a link a
/// tarball's setup left, a script.  It is said, never removed: the timer
/// and the cron line name OURS by its path.
pub fn first_on_path(sbin: &Path, ours: &Path) -> Option<String> {
    let at = sbin.join(BACKUP);
    std::fs::symlink_metadata(&at).ok()?;
    let real = std::fs::canonicalize(&at).ok();
    if real.is_none() {
        return Some(format!(
            "{} is a link to a program that is gone (an earlier setup from a tarball leaves one): remove it",
            at.display()
        ));
    }
    (real != std::fs::canonicalize(ours).ok()).then(|| {
        format!(
            "{} is another program, and typing `bko-backup` may start it instead of the package's: remove or rename it",
            at.display()
        )
    })
}

/// `stage`, then `commit`: SRC installed into DEST, linked from SBIN.
///
/// # Errors
///
/// As theirs.
pub fn install(
    src: &Source,
    dest: &Path,
    sbin: Option<&Path>,
    running: &[u8],
) -> Result<Vec<String>, Stop> {
    stage(src, dest, sbin, running)?.commit(sbin)
}

/// `SBIN/bko-backup` a link to TO: made, or one to elsewhere replaced; a
/// file that isn't a link is not ours and is refused.
fn link(to: &Path, sbin: &Path) -> Result<Vec<String>, Stop> {
    let at = sbin.join(BACKUP);
    match std::fs::symlink_metadata(&at) {
        Ok(m) if m.file_type().is_symlink() => {
            if std::fs::read_link(&at).ok().as_deref() == Some(to) {
                return Ok(Vec::new());
            }
        }
        Ok(_) => {
            return Err(fail(format!(
                "{} is there and isn't a link to the bundle's: move it away, then run setup again",
                at.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(format!("{}: {e}", at.display()))),
    }
    if !sbin.is_dir() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(sbin)
            .map_err(|e| fail(format!("can't make {}: {e}", sbin.display())))?;
    }
    let tmp = sbin.join(".bko-backup.new");
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(to, &tmp)
        .and_then(|()| std::fs::rename(&tmp, &at))
        .map_err(|e| {
            fail(format!(
                "can't link {} to {}: {e}",
                at.display(),
                to.display()
            ))
        })?;
    Ok(vec![format!("{} links to {}", at.display(), to.display())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A backup-bin set in DIR: SHA256SUMS at the top, the programs in
    /// linux-ARCH/ (and an arm64 line the amd64 install passes over).
    fn set(dir: &Path, arch: &str) -> PathBuf {
        let sub = dir.join(format!("linux-{arch}"));
        std::fs::create_dir_all(&sub).unwrap();
        let mut sums = String::new();
        for n in FILES {
            let b = format!("{n} program");
            std::fs::write(sub.join(n), &b).unwrap();
            let _ = writeln!(
                sums,
                "{}  linux-{arch}/{n}",
                bko_holt::bytes::sha256_hex(b.as_bytes())
            );
        }
        let _ = writeln!(sums, "{}  linux-other/bko-holt", "0".repeat(64));
        std::fs::write(dir.join(SUMS), sums).unwrap();
        sub
    }

    #[test]
    fn found_and_installed() {
        let t = bko_holt::testutil::TempDir::new("bkob-install");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        assert_eq!(src.files.len(), 3);
        assert!(find(&sub, "riscv64").is_err());
        let dest = tp.join("lib/backotter");
        let sbin = tp.join("sbin");
        let said = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap();
        assert!(said[0].starts_with("installed the bundle"), "{said:?}");
        for n in FILES {
            let m = std::fs::metadata(dest.join(n)).unwrap();
            assert_eq!(m.permissions().mode() & 0o7777, 0o755, "{n}");
        }
        let sums = std::fs::read_to_string(dest.join(SUMS)).unwrap();
        assert!(sums.lines().all(|l| !l.contains('/')), "{sums}");
        assert_eq!(
            std::fs::read_link(sbin.join(BACKUP)).unwrap(),
            dest.join(BACKUP)
        );
        // Again: the same bundle, nothing written.
        let said = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap();
        assert_eq!(
            said,
            [format!("the bundle in {} is this one", dest.display())]
        );
        // From the installed folder itself (setup run again from it).
        let inst = find(&dest, "amd64").unwrap();
        install(&inst, &dest, Some(&sbin), b"bko-backup program").unwrap();
        // Another bundle: swapped in whole, nothing left beside it.
        let sub2 = tp.join("tar2/linux-amd64");
        std::fs::create_dir_all(&sub2).unwrap();
        let mut sums = String::new();
        for n in FILES {
            let b = format!("{n} program, version 2");
            std::fs::write(sub2.join(n), &b).unwrap();
            let _ = writeln!(
                sums,
                "{}  linux-amd64/{n}",
                bko_holt::bytes::sha256_hex(b.as_bytes())
            );
        }
        std::fs::write(tp.join("tar2").join(SUMS), sums).unwrap();
        let src2 = find(&sub2, "amd64").unwrap();
        let said = install(&src2, &dest, Some(&sbin), b"bko-backup program, version 2").unwrap();
        assert!(said[0].starts_with("installed the bundle"), "{said:?}");
        assert_eq!(
            std::fs::read(dest.join(HOLT)).unwrap(),
            b"bko-holt program, version 2"
        );
        bundle::verify(&dest).unwrap();
        let left: Vec<String> = std::fs::read_dir(tp.join("lib"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["backotter"], "{left:?}");
    }

    #[test]
    fn open_folders_refused_first() {
        let t = bko_holt::testutil::TempDir::new("bkob-install-open");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        // A group could write the sbin folder: nothing written anywhere.
        let sbin = tp.join("sbin");
        std::fs::create_dir(&sbin).unwrap();
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o775)).unwrap();
        let dest = tp.join("lib/backotter");
        let e = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("can be written by other users"), "{e:?}");
        assert!(!tp.join("lib").exists());
        // The lib folder's parent open: the same.
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let open = tp.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        let dest = open.join("lib/backotter");
        let e = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("can be written by other users"), "{e:?}");
        assert!(!open.join("lib").exists());
    }

    #[test]
    fn refusals() {
        let t = bko_holt::testutil::TempDir::new("bkob-install-bad");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        let dest = tp.join("lib");
        // Another bko-backup running.
        let e = install(&src, &dest, None, b"another").unwrap_err();
        assert!(e.text.contains("isn't the bundle's"), "{e:?}");
        assert!(!dest.exists());
        // A damaged file: nothing copied.
        std::fs::write(sub.join(HOLT), b"changed").unwrap();
        let e = install(&src, &dest, None, b"bko-backup program").unwrap_err();
        assert!(e.text.contains("the bundle is damaged"), "{e:?}");
        assert!(!dest.exists());
        // No sums at all.
        let e = find(&tp.join("nothing"), "amd64").unwrap_err();
        assert!(e.text.contains("no bundle here"), "{e:?}");
        // A file at the link's place that isn't ours.
        let sub = set(&tp.join("tar2"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        let sbin = tp.join("sbin");
        std::fs::create_dir_all(&sbin).unwrap();
        // Not the umask's mode: a folder its group can write is refused before.
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(sbin.join(BACKUP), b"#!/bin/sh\n").unwrap();
        let e = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("isn't a link"), "{e:?}");
    }

    /// The package's bundle: taken as it is, nothing written, no link; and
    /// what would run in its place by name is said.
    #[test]
    fn the_packages_own() {
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-package");
        let d = t.path().join("libexec");
        let sbin = t.path().join("sbin");
        for p in [&d, &sbin] {
            std::fs::create_dir(p).unwrap();
        }
        let mut sums = String::new();
        for n in FILES {
            std::fs::write(d.join(n), n).unwrap();
            let _ = writeln!(sums, "{}  {n}", bko_holt::bytes::sha256_hex(n.as_bytes()));
        }
        std::fs::write(d.join(SUMS), sums).unwrap();
        for n in FILES.iter().chain([&SUMS]) {
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(d.join(n), mode).unwrap();
        }
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = in_place(&d, BACKUP.as_bytes()).unwrap();
        assert_eq!(s.dir(), d);
        let said = s.commit(None).unwrap();
        assert!(said.len() == 1 && said[0].contains("stays in"), "{said:?}");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 2);
        // Replaced whole before this first check: put off, as `same_round`;
        // sums that name no bko-backup are no upgrade.
        let e = in_place(&d, b"another").err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "upgraded"), "{e:?}");
        let sums = std::fs::read_to_string(d.join(SUMS)).unwrap();
        let unnamed: String = sums
            .lines()
            .filter(|l| !l.ends_with(BACKUP))
            .fold(String::new(), |t, l| t + l + "\n");
        std::fs::write(d.join(SUMS), unnamed).unwrap();
        let e = in_place(&d, BACKUP.as_bytes()).err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"), "{e:?}");
        std::fs::write(d.join(SUMS), sums).unwrap();

        let ours = d.join(BACKUP);
        let at = sbin.join(BACKUP);
        assert_eq!(first_on_path(&sbin, &ours), None);
        std::os::unix::fs::symlink(&ours, &at).unwrap();
        assert_eq!(first_on_path(&sbin, &ours), None);
        std::fs::remove_file(&at).unwrap();
        std::os::unix::fs::symlink("/nonexistent/bko-backup", &at).unwrap();
        assert!(first_on_path(&sbin, &ours).unwrap().contains("is gone"));
        std::fs::remove_file(&at).unwrap();
        std::fs::write(&at, "#!/bin/sh\n").unwrap();
        let said = first_on_path(&sbin, &ours).unwrap();
        assert!(said.contains("is another program"), "{said}");
        // Upgraded before `commit`: in part, then whole.
        let s = in_place(&d, BACKUP.as_bytes()).unwrap();
        let again = in_place(&d, BACKUP.as_bytes()).unwrap();
        std::fs::write(d.join(HOLT), "changed").unwrap();
        assert!(in_place(&d, BACKUP.as_bytes()).is_err());
        assert!(s.commit(None).is_err());
        let sum = |b: &str| bko_holt::bytes::sha256_hex(b.as_bytes());
        let sums = std::fs::read_to_string(d.join(SUMS)).unwrap();
        std::fs::write(d.join(SUMS), sums.replace(&sum(HOLT), &sum("changed"))).unwrap();
        let said = again.commit(None).unwrap();
        assert!(
            said.len() == 1 && said[0].contains("was upgraded while setup ran"),
            "{said:?}"
        );
    }
}
