//! Setup step 2: the bundle installed (docs/design/bko-backup.md, decision
//! 4, open question 2).  The bundle is the `backup-bin` set
//! (`SHA256SUMS` naming `linux-<arch>/{bko-backup, bko-holt, rustic-bko}`),
//! as the release tarball and the image's partition 1 carry it; or an
//! installed bundle (the names plain).  Setup runs the bundle's own
//! bko-backup: the source is the folder it runs from, its `SHA256SUMS`
//! there or one folder up (the tarball's top).  Every file is checked
//! against the sums before anything is copied, and the running program
//! must be the bundle's bko-backup.  The copy goes to
//! `/usr/local/lib/backotter/` (each file new, synced, renamed over the
//! old; the sums last, flat), and `/usr/local/sbin/bko-backup` is a link to
//! the installed bko-backup.  Then `bundle::verify` checks it as every run
//! does.

use crate::exit::{Exit, Stop};
use crate::run::bundle::{self, HOLT, RUSTIC, SUMS};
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

/// Installs SRC into DEST (made 0755 when missing), the link
/// `SBIN/bko-backup` to it (SBIN None: no link, for tests that can't
/// write one), RUNNING the running program's bytes.  The lines said.
///
/// # Errors
///
/// Exit 1: a source file that isn't the one its sums name, a write that
/// failed, something else at the link's place, or an installed bundle
/// `bundle::verify` refuses.
pub fn install(
    src: &Source,
    dest: &Path,
    sbin: Option<&Path>,
    running: &[u8],
) -> Result<Vec<String>, Stop> {
    let mut said = Vec::new();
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
        said.push(format!("the bundle in {} is this one", dest.display()));
    } else {
        if !dest.is_dir() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(dest)
                .map_err(|e| fail(format!("can't make {}: {e}", dest.display())))?;
        }
        let mut sums = String::new();
        for (name, bytes, hash) in &files {
            put(dest, name, bytes, 0o755).map_err(fail)?;
            let _ = writeln!(sums, "{hash}  {name}");
        }
        put(dest, SUMS, sums.as_bytes(), 0o644).map_err(fail)?;
        std::fs::File::open(dest)
            .and_then(|d| d.sync_all())
            .map_err(|e| fail(format!("{}: {e}", dest.display())))?;
        said.push(format!(
            "installed the bundle (bko-backup, bko-holt, rustic-bko) in {}",
            dest.display()
        ));
    }
    bundle::verify(dest)?;
    if let Some(sbin) = sbin {
        said.extend(link(&dest.join(BACKUP), sbin)?);
    }
    Ok(said)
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
        std::fs::write(sbin.join(BACKUP), b"#!/bin/sh\n").unwrap();
        let e = install(&src, &dest, Some(&sbin), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("isn't a link"), "{e:?}");
    }
}
