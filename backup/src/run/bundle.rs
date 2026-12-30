//! The bundle (docs/design/bko-backup.md, decision 4 and Run step 1):
//! `bko-backup`, `bko-holt` and `rustic-bko` of one image round, installed
//! together in one of two folders (place.rs) with one `SHA256SUMS`.  Each
//! command checks every file the sums name still has its sum, and that the
//! two it runs are named.  The sums' form is the `backup-bin` set's
//! (`HASH  linux-<arch>/NAME`, BB13), or the installed one (`HASH  NAME`):
//! the `linux-<arch>/` before a name is taken off.  The folder, the folders
//! above it, the sums and each file must be root's and closed to other
//! users' writes (lock.rs and state.rs hold their own files so).
//!
//! `open` copies the checked bytes of bko-holt and rustic-bko into the
//! command's folder in RAM, and the command starts those copies to its end
//! (program.rs), so a bundle replaced meanwhile never mixes versions.  One
//! replaced in part when it is checked fails: a file has another's sum.

use super::place::install_again;
use crate::exit::{Exit, Stop};
use crate::program::Program;
use crate::setup::install::BACKUP;
use std::path::{Path, PathBuf};

pub const SUMS: &str = "SHA256SUMS";
pub const RUSTIC: &str = "rustic-bko";
pub const HOLT: &str = "bko-holt";

/// The files SUMS' text names, each with its sum.
///
/// # Errors
///
/// A line that isn't `HASH  NAME` (64 lower-case hex digits, a plain
/// name), or a name twice.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    // autorewritten
    let mut sums: Vec<(String, String)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (name, hash) = name_and_hash(line)
            .ok_or_else(|| format!("{SUMS} line {}: {line:?} isn't `HASH  NAME`", i + 1))?;
        if sums.iter().any(|(n, _)| n == name) {
            return Err(format!("{SUMS}: {name} is named twice"));
        }
        sums.push((name.to_string(), hash.to_string()));
    }
    Ok(sums)
}

/// The name in LINE, without a `linux-<arch>/` before it, and its hash
/// (`sha256sum --binary` puts ` *` between the two).  None: LINE isn't
/// `HASH  NAME`.
fn name_and_hash(line: &str) -> Option<(&str, &str)> {
    let (hash, path) = line.split_once("  ").or_else(|| line.split_once(" *"))?;
    let path = path.trim_end();
    let name = match path.split_once('/') {
        Some((dir, rest)) if dir.starts_with("linux-") => rest,
        _ => path,
    };
    let plain = !name.is_empty() && !name.starts_with('.') && !name.contains('/');
    (plain && crate::rustic::parse::is_id(hash)).then_some((name, hash))
}

/// Whether P, whose metadata is M, may be trusted as root runs it: it is
/// the tool's user's or root's, and no one else can write it.  A folder
/// above the bundle's (`sticky_ok`) that is root's and sticky, such as /tmp,
/// will do too: others can't rename what isn't theirs in it.
fn closed(p: &Path, m: &std::fs::Metadata, sticky_ok: bool) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let (p, owner, mode) = (p.display(), m.uid(), m.mode() & 0o7777);
    if ![0, bko_holt::sys::euid()].contains(&owner) {
        return Err(format!(
            "{p} belongs to user {owner}: only root may own what BackOtter uses as root"
        ));
    }
    let sticky = owner == 0 && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !(sticky_ok && sticky) {
        return Err(format!(
            "{p} can be written by other users (mode {mode:04o}): one could replace what BackOtter uses as root"
        ));
    }
    Ok(())
}

/// An error's text, after the path P it is about.
fn error_at(p: &Path) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}: {e}", p.display())
}

/// DIR and every folder above it: `closed`.  Its real path, whose folders
/// were checked: those that hold a link on the way to it weren't.  The
/// callers here name fixed folders; where DIR is the user's word, it must be
/// that real path (release/mod.rs).
pub(crate) fn closed_dir(dir: &Path) -> Result<PathBuf, String> {
    // autorewritten
    let real = std::fs::canonicalize(dir).map_err(error_at(dir))?;
    for d in real.ancestors() {
        let m = std::fs::symlink_metadata(d).map_err(error_at(d))?;
        if !m.is_dir() {
            return Err(format!("{} isn't a directory", d.display()));
        }
        closed(d, &m, d != real)?;
    }
    Ok(real)
}

/// The plain file NAME in DIR (never through a link), `closed`, opened.
pub(crate) fn open_closed(dir: &Path, name: &str) -> Result<std::fs::File, String> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join(name);
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(&p)
        .map_err(error_at(&p))?;
    let m = f.metadata().map_err(error_at(&p))?;
    if !m.is_file() {
        return Err(format!("{} isn't a plain file", p.display()));
    }
    closed(&p, &m, false)?;
    Ok(f)
}

/// `open_closed`'s file, read.
fn read_closed(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_closed(dir, name)?
        .read_to_end(&mut bytes)
        .map_err(error_at(&dir.join(name)))?;
    Ok(bytes)
}

// open(2)'s flags, by number: std has no names for them.

/// Opening a link fails.  (These four architectures have a number of their
/// own.)
const O_NOFOLLOW: i32 = cfg_select! {
    all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )
    ) => 0o100_000,
    target_os = "linux" => 0o400_000,
    // (macOS and the BSDs.)
    _ => 0x100,
};

/// Opening a FIFO doesn't wait for its writer: it is then refused.
const O_NONBLOCK: i32 = cfg_select! {
    target_os = "linux" => 0o4000,
    // (macOS and the BSDs.)
    _ => 0x4,
};

/// The bundle's two programs a command starts, copied when their sums were
/// checked (`open`).
#[derive(Debug, Clone)]
pub struct Programs {
    pub holt: Program,
    pub rustic: Program,
    /// The sum of the bundle's bko-backup, when the sums name it.
    pub backup: Option<String>,
    /// The bundle's folder.
    pub dir: PathBuf,
}

fn fail(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "bundle", text)
}

/// What `check` gives each checked file to: its name and what it holds.
type Keep<'a> = dyn FnMut(&str, &[u8]) -> Result<(), Stop> + 'a;

/// Run step 1's check of the bundle in DIR: the folder and the folders
/// above it, SHA256SUMS and every file it names root's (or the tool's
/// user's) and closed to others' writes, plain files reached without
/// following a link, each with its sum.  Each file checked is given to KEEP
/// by its name and what it holds, one at a time, before the next is read:
/// the bundle is only good when this returns.  Its sums.
fn check(dir: &Path, keep: &mut Keep<'_>) -> Result<Vec<(String, String)>, Stop> {
    // autorewritten
    let again = install_again(dir);
    let list = closed_sums(dir, again)?;
    let retry = format!("if it is being upgraded now, try again once that has ended; else {again}");
    for (name, want) in &list {
        let file = dir.join(name);
        let bytes = read_closed(dir, name).map_err(|e| {
            // (One that is there but open to others: no upgrade's doing.)
            if file.exists() {
                fail(format!("the bundle's {e}"))
            } else {
                fail(format!("the bundle's {e}: {retry}"))
            }
        })?;
        let got = bko_holt::bytes::sha256_hex(&bytes);
        if got != *want {
            return Err(fail(format!(
                "the bundle's {} isn't the one installed (SHA-256 {got}, {SUMS} says {want}): {retry}",
                file.display()
            )));
        }
        keep(name, &bytes)?;
    }
    Ok(list)
}

/// The sums of the bundle in DIR, once DIR is found closed (`closed_dir`);
/// they name both programs a command runs.  AGAIN: what to do when the
/// bundle or its sums can't be read.
fn closed_sums(dir: &Path, again: &str) -> Result<Vec<(String, String)>, Stop> {
    // autorewritten
    let path = dir.join(SUMS);
    let sums = path.display();
    if !path.exists() && !dir.is_dir() {
        return Err(fail(format!("the bundle's {sums}: not there: {again}")));
    }
    closed_dir(dir).map_err(|e| fail(format!("the bundle: {e}")))?;
    let bytes = read_closed(dir, SUMS).map_err(|e| fail(format!("the bundle's {e}: {again}")))?;
    let text = String::from_utf8(bytes).map_err(|_| fail(format!("{sums} isn't text")))?;
    let list = parse(&text).map_err(|e| fail(format!("{sums}: {e}")))?;
    for need in [RUSTIC, HOLT] {
        if !list.iter().any(|(name, _)| name == need) {
            return Err(fail(format!("{sums} doesn't name {need}")));
        }
    }
    Ok(list)
}

/// `check`, with nothing kept: the sums.
///
/// # Errors
///
/// Exit 1: no sums (the bundle isn't installed), the sums don't name
/// rustic-bko and bko-holt, a file isn't there or has another sum, or the
/// folder or a file isn't closed to other users.
pub fn verify(dir: &Path) -> Result<Vec<(String, String)>, Stop> {
    check(dir, &mut |_, _| Ok(()))
}

/// The bundle in DIR checked, and its bko-holt and rustic-bko copied, as
/// checked, into RUN, the command's private folder (made when it isn't
/// there; its parent must be).  Neither can be started before the whole
/// bundle is checked: when a file isn't the one installed, the copies made
/// until then are removed.
///
/// # Errors
///
/// As `verify`; or a copy can't be written.
pub fn open(dir: &Path, run: &Path) -> Result<Programs, Stop> {
    // autoreviewed: original kept
    crate::state::ensure_dir(run).map_err(fail)?;
    let (mut holt, mut rustic) = (None, None);
    let sums = check(dir, &mut |name, bytes| {
        let copy = match name {
            HOLT => &mut holt,
            RUSTIC => &mut rustic,
            _ => return Ok(()),
        };
        *copy = Some(Program::copied(&dir.join(name), bytes, run).map_err(fail)?);
        Ok(())
    })?;
    // (`check` lets no sums pass that don't name both.)
    let unnamed = |name: &str| fail(format!("{SUMS} doesn't name {name}"));
    Ok(Programs {
        holt: holt.ok_or_else(|| unnamed(HOLT))?,
        rustic: rustic.ok_or_else(|| unnamed(RUSTIC))?,
        backup: sums.into_iter().find(|(n, _)| n == BACKUP).map(|(_, h)| h),
        dir: dir.to_path_buf(),
    })
}

/// Whether PROGRAMS are of the bko-backup that runs, whose own bytes' sum
/// is RUNNING.  They aren't when the whole bundle was replaced between its
/// start and the check.
///
/// # Errors
///
/// Exit 4, for the next run to go on with the new ones; exit 1 when the
/// sums name no bko-backup.
pub fn same_round(programs: &Programs, running: &str) -> Result<(), Stop> {
    same_sum(&programs.dir, programs.backup.as_deref(), running)
}

/// `same_round`, of the bundle in DIR whose sums give its bko-backup NAMED.
pub(crate) fn same_sum(dir: &Path, named: Option<&str>, running: &str) -> Result<(), Stop> {
    // autoreviewed: original kept
    match named {
        Some(b) if b == running => Ok(()),
        Some(_) => Err(Stop::new(
            Exit::Deferred,
            "upgraded",
            format!(
                "the BackOtter in {} was replaced just after this command started: start it again",
                dir.display()
            ),
        )),
        None => Err(fail(format!(
            "{} doesn't name bko-backup: {}",
            dir.join(SUMS).display(),
            install_again(dir)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "58e6d50e46218b9aa5f58b62ee74ac5c2198bea560ccca33c48aa8ba4e1d7a01";

    #[test]
    fn sums_read() {
        let l = parse(&format!("{H}  linux-amd64/bko-holt\n{H}  rustic-bko\n\n")).unwrap();
        assert_eq!(l[0].0, "bko-holt");
        assert_eq!(l[1].0, "rustic-bko");
        for bad in [
            format!("{H} bko-holt"),
            format!("{H}  ../x"),
            format!("{H}  a/b"),
            format!("{}  x", &H[1..]),
            format!("{H}  x\n{H}  x"),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bundle_checked() {
        let t = bko_holt::testutil::TempDir::new("bkob-bundle");
        let d = t.path();
        // Not the umask's mode: a file its group can write is refused.
        let put = |name: &str, b: &[u8]| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(d.join(name), b).unwrap();
            std::fs::set_permissions(d.join(name), std::fs::Permissions::from_mode(0o644)).unwrap();
        };
        assert!(verify(d).unwrap_err().text.contains("install the bundle"));
        put(RUSTIC, b"r");
        put(HOLT, b"h");
        let sum = |b: &[u8]| bko_holt::bytes::sha256_hex(b);
        put(SUMS, format!("{}  rustic-bko\n", sum(b"r")).as_bytes());
        assert!(
            verify(d)
                .unwrap_err()
                .text
                .contains("doesn't name bko-holt")
        );
        put(
            SUMS,
            format!(
                "{}  rustic-bko\n{}  linux-arm64/bko-holt\n",
                sum(b"r"),
                sum(b"h")
            )
            .as_bytes(),
        );
        verify(d).unwrap();
        put(HOLT, b"changed");
        assert!(
            verify(d)
                .unwrap_err()
                .text
                .contains("isn't the one installed")
        );
    }

    /// Half replaced, a bundle is refused; one opened whole runs on,
    /// whatever takes its place, and is told from the bko-backup of
    /// another round.
    #[cfg(target_os = "linux")]
    #[test]
    fn open_to_the_end() {
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-bundle-open");
        let d = t.path().join("bundle");
        std::fs::create_dir(&d).unwrap();
        // (Whatever the umask.)
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let run = t.path().join("run");
        // As a package manager does: written beside, then renamed.
        let put = |name: &str, text: &str| {
            let new = d.join(".new");
            std::fs::write(&new, text).unwrap();
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::rename(&new, d.join(name)).unwrap();
        };
        let script = |who: &str, name: &str| format!("#!/bin/sh\necho {who} {name}\n");
        let names = ["bko-backup", HOLT, RUSTIC];
        let sums = |who: &str| {
            let sum = |n: &str| bko_holt::bytes::sha256_hex(script(who, n).as_bytes());
            names.map(|n| format!("{}  {n}\n", sum(n))).concat()
        };
        for n in names {
            put(n, &script("old", n));
        }
        put(SUMS, &sums("old"));
        let old = open(&d, &run).unwrap();
        let ran = |p: &Program| {
            let t = std::time::Duration::from_secs(20);
            crate::tool::run(p, &[], t).unwrap().stdout
        };
        // One file after another: refused at each step, the last but one
        // too.
        for n in names {
            put(n, &script("new", n));
            let e = open(&d, &run).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"));
            assert!(e.text.contains("isn't the one installed"), "{e:?}");
            assert!(e.text.contains("being upgraded"), "{e:?}");
            // (OLD's two copies alone: none is left of this one.)
            assert_eq!(std::fs::read_dir(&run).unwrap().count(), 2);
        }
        put(SUMS, &sums("new"));
        let new = open(&d, &run).unwrap();
        for (p, who) in [(&old, "old"), (&new, "new")] {
            assert_eq!(ran(&p.holt), format!("{who} bko-holt\n"));
            assert_eq!(ran(&p.rustic), format!("{who} rustic-bko\n"));
        }
        let sum = |who: &str| bko_holt::bytes::sha256_hex(script(who, "bko-backup").as_bytes());
        same_round(&new, &sum("new")).unwrap();
        let e = same_round(&new, &sum("old")).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "upgraded"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(ran(&old.rustic), "old rustic-bko\n");
        drop((old, new));
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
    }

    /// What root runs must be closed to other users' writes, and is never
    /// reached through a link.
    #[test]
    fn bundle_closed_to_others() {
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-bundle-closed");
        let d = t.path().join("bundle");
        std::fs::create_dir(&d).unwrap();
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(&d, 0o755);
        let sum = |b: &[u8]| bko_holt::bytes::sha256_hex(b);
        std::fs::write(d.join(RUSTIC), b"r").unwrap();
        std::fs::write(d.join(HOLT), b"h").unwrap();
        std::fs::write(
            d.join(SUMS),
            format!("{}  rustic-bko\n{}  bko-holt\n", sum(b"r"), sum(b"h")),
        )
        .unwrap();
        for f in [RUSTIC, HOLT, SUMS] {
            mode(&d.join(f), 0o644);
        }
        verify(&d).unwrap();
        mode(&d.join(HOLT), 0o666);
        let e = verify(&d).unwrap_err();
        assert!(e.text.contains("can be written by other users"), "{e:?}");
        mode(&d.join(HOLT), 0o755);
        mode(&d.join(SUMS), 0o664);
        assert!(verify(&d).is_err());
        mode(&d.join(SUMS), 0o644);
        mode(&d, 0o775);
        assert!(verify(&d).is_err());
        mode(&d, 0o755);
        verify(&d).unwrap();
        // A link in a file's place: refused, never followed.
        std::fs::rename(d.join(HOLT), t.path().join("holt")).unwrap();
        std::os::unix::fs::symlink(t.path().join("holt"), d.join(HOLT)).unwrap();
        assert!(verify(&d).is_err());
    }
}
