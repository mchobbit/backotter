//! `bko-holt no-label keep|back TARGET DIR...`: what a restore left without an
//! `SELinux` label in the DIRs has none after the boot stage either. Not in
//! the usage: load's boot stage runs the two around its setfiles step
//! (`Builder::no_label_around`), with /boot and /etc/kernel.
//!
//! # Why
//!
//! The setfiles step gives what the boot stage wrote the policy's labels. What
//! a program of the restored system makes anew has none, for the rescue
//! system's kernel gives none: in /boot the initramfs images and GRUB's files,
//! in /etc/kernel bootctl's entry-token, and that directory itself. So
//! setfiles is told the whole directories, and labels every path there, also
//! one that had no label on the source. Qubes OS's dom0 is full of those: it
//! has a policy and a config that isn't `disabled`, but its kernel runs
//! without `SELinux`, and only /boot itself and its lost+found have a label
//! (docs/design/layload.md, boot step 7). setfiles can't be told to leave out
//! a file, nor to take a directory without what is in it, and by then a new
//! file and a restored one without a label look the same.
//!
//! # The two steps
//!
//! `keep`, before anything of the stage runs in the chroot, writes a list to
//! `RUN_DIR/no-label`: the paths of the DIRs, themselves among them, that have
//! no label. `back`, right after setfiles, takes the label off each path in
//! the list that has one now. So
//! - a path in the list has none, as on the source, also where the stage's
//!   programs made it again (an initramfs, a grub.cfg or an entry-token
//!   renamed over the old one);
//! - any other keeps what setfiles gave it: one made anew, and one that had a
//!   label, which can be stale (openSUSE's update leaves its new kernel's
//!   files another type).
//!
//! `grub-meta back` runs after it, and gives a label only to a file that was
//! restored with one, which isn't in this list.
//!
//! The list is written even where it is empty: with no DIR in the tree, or
//! none without a label, and where the tree has no /etc/selinux/config, for
//! setfiles isn't run then. What is on a file system that keeps no labels (an
//! ESP at /boot/efi) isn't in it.
//!
//! # A run of the stage again
//!
//! It goes by the first one's list, for by then the tree has that one's new
//! files, and setfiles's labels. The list stays where `back` wasn't reached or
//! gave a warning, and goes on as `RUN_DIR/no-label.done` once all is done.
//! None of the paths in a .done one had a label then, so one that has one now
//! was given it by somebody since, and keeps it. Whose the list is says
//! `kept.for` (load/kept.rs), and a restore stage's new tree has no use for
//! it. Without that mark the stage's commands are run by hand, nothing says
//! whose it is, and the list is made again.
//!
//! The first one's list may be gone too: after a restore stage run again,
//! which leaves in the tree what the backup hasn't got, or a rescue system
//! started again. So `keep` doesn't list a file or directory that shows that
//! it was made in the tree (`made_there`): it is to get its label. A path that
//! the source had without one, and that a program made again in a stage that
//! ran or stopped, looks the same: where the list is lost with the rescue
//! system and the boot stage alone is run again, it keeps the policy's label.
//!
//! # A rescue system whose own kernel runs `SELinux`
//!
//! The list is most often empty there, and all is as without it: that kernel
//! stores a label on each file as the restore makes it. A tree restored
//! without `SELinux`, whose boot stage alone is run under it, has paths to
//! list; that kernel lets nobody take a label off, so `back` gives a warning
//! for each.
//!
//! # Links
//!
//! No symbolic link is followed at a DIR or below it (setfiles follows none);
//! those above it are, as a chroot at TARGET would
//! (`rewrite::resolve_in_target`).
//!
//! # Exit status
//!
//! `keep` fails (1), and the stage with it, when it can't write its list, as
//! `grub-meta keep` does. Links above a DIR that it can't follow (a loop)
//! don't stop it where they hide the config too, as in /etc: the list is empty
//! then. `back` never fails the stage: what it couldn't do is a `warning:`
//! line each, and exit status 0. 2 is for bad arguments.

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use super::rootmeta::{Real, Sys as _, born, get_xattr};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// What the list begins with; the number is the format's (1 was of
/// /etc/kernel alone).
const HEAD: &str = "bko-holt no-label 2";

/// The label's extended attribute.
const LABEL: &str = "security.selinux";

/// ENODATA: no such extended attribute.
const ENODATA: i32 = 61;

/// EOPNOTSUPP: the file system has no extended attributes.
const EOPNOTSUPP: i32 = 95;

/// How far apart, in seconds, a path's birth and its mtime may be where one
/// moment gave it both: some file systems keep an mtime to two.
const COARSE: i64 = 2;

/// How long, in seconds, a program may take to write a file it makes (an
/// initramfs).
const SLOW: i64 = 600;

/// Whether P, not followed, has the extended attribute ATTR; None where its
/// file system keeps none.
fn has(p: &Path, attr: &str) -> io::Result<Option<bool>> {
    // autorewritten
    let unsupported = |e: &io::Error| e.raw_os_error() == Some(EOPNOTSUPP);
    let listed = Real
        .xattr_names(p)
        .map(|names| names.iter().any(|n| n == attr));
    match listed {
        // FAT keeps none, but lists none without an error: only asking for
        // one tells.
        Ok(false) if get_xattr(p, attr).is_err_and(|e| unsupported(&e)) => Ok(None),
        Ok(listed) => Ok(Some(listed)),
        Err(e) if unsupported(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether P shows that a program made it in the tree: it was last written as
/// it was made, or, a file, not long after (`made`). What an archiver restored
/// has the source's mtime, which is not the moment of the restore, whatever the
/// rescue system's clock says; and a restored directory that a later step wrote
/// in has that step's. Not told (false) where the file system has no birth
/// times, nor of a symbolic link, whose own mtime an archiver may leave.
fn made_there(p: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return false;
    };
    !m.is_symlink() && born(p).is_some_and(|(b, _)| made(b, m.mtime(), m.ctime(), m.is_file()))
}

/// `made_there` by the seconds of the birth, the mtime and the ctime.
fn made(born: i64, mtime: i64, ctime: i64, file: bool) -> bool {
    let after = mtime.saturating_sub(born);
    let at_once = (-COARSE..=COARSE).contains(&after);
    // A write sets the mtime and the ctime from one clock. So a file whose mtime
    // is after its ctime was restored, by a rescue system whose clock is behind
    // the source's. (Not asked within `COARSE` of the birth.)
    let slowly = file && (COARSE..=SLOW).contains(&after) && mtime <= ctime;
    at_once || slowly
}

/// A path of the tree.
struct Found {
    at: PathBuf,
    /// In the list: its DIR, and its path below that.
    name: PathBuf,
    label: bool,
}

/// AT, NAME in the list, and all below it, through its directories but no
/// symbolic link, into OUT, with whether it has the attribute ATTR; what can't
/// be read into WARNED.
///
/// It goes into other mounts too: where setfiles leaves them out, what is
/// listed there has nothing to take off. But it stops at a file system that
/// keeps no attributes (an ESP), and so leaves out whatever is mounted below
/// that, also what would keep them.
fn walk(at: &Path, name: &Path, attr: &str, out: &mut Vec<Found>, warned: &mut Vec<String>) {
    // autorewritten
    let is_dir = match std::fs::symlink_metadata(at) {
        Ok(m) => m.is_dir(),
        Err(e) => {
            warned.push(format!("{}: {e}", at.display()));
            return;
        }
    };
    match has(at, attr) {
        Ok(Some(label)) => out.push(Found {
            at: at.into(),
            name: name.into(),
            label,
        }),
        Ok(None) => return,
        Err(e) => warned.push(format!(
            "{}: its extended attributes can't be read: {e}: it may have a SELinux label it hadn't got on the source",
            at.display()
        )),
    }
    if !is_dir {
        return;
    }
    match names_in(at) {
        Ok(names) => {
            for n in names {
                walk(&at.join(&n), &name.join(&n), attr, out, warned);
            }
        }
        Err(e) => warned.push(format!("{}: {e}", at.display())),
    }
}

/// The names in the directory DIR, sorted; an error when it can't tell all.
fn names_in(dir: &Path) -> io::Result<Vec<OsString>> {
    let mut names = std::fs::read_dir(dir)?
        .map(|entry| Ok(entry?.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

/// The paths of TARGET's DIRS, each of them first. None of one that isn't
/// there.
fn paths(
    target: &str,
    dirs: &[&str],
    attr: &str,
    warned: &mut Vec<String>,
) -> Result<Vec<Found>, String> {
    // autorewritten
    let mut found = Vec::new();
    for dir in dirs.iter().map(Path::new) {
        let (Some(above), Some(name)) = (dir.parent(), dir.file_name()) else {
            return Err(format!("{}: not a directory of the tree's", dir.display()));
        };
        // Only what is above DIR is resolved: DIR itself may be a link.
        let above = format!("{target}{}", above.display());
        let above = Path::new(above.trim_end_matches('/'));
        let Some(above) = resolve_in_target(target, above)? else {
            continue;
        };
        let top = above.join(name);
        if std::fs::symlink_metadata(&top).is_ok() {
            walk(&top, dir, attr, &mut found, warned);
        }
    }
    Ok(found)
}

/// Where `keep` writes its list.
pub(crate) fn list_path() -> String {
    format!("{RUN_DIR}/no-label")
}

/// Where `back` leaves LIST once all is done, for a run of the stage again.
fn done_path(list: &Path) -> PathBuf {
    list.with_extension("done")
}

/// The list's bytes: records ended by NUL, the first `HEAD` and how many
/// follow, then a path each.
fn list_bytes(paths: &BTreeSet<PathBuf>) -> Vec<u8> {
    let mut bytes = format!("{HEAD} {}\0", paths.len()).into_bytes();
    for p in paths {
        bytes.extend(p.as_os_str().as_bytes());
        bytes.push(0);
    }
    bytes
}

/// `list_bytes` read back; None when it isn't a whole one.
fn parse_list(b: &[u8]) -> Option<BTreeSet<PathBuf>> {
    let mut records = b.strip_suffix(b"\0")?.split(|&c| c == 0);
    let head = std::str::from_utf8(records.next()?).ok()?;
    let count: usize = head.strip_prefix(HEAD)?.strip_prefix(' ')?.parse().ok()?;
    let paths: BTreeSet<PathBuf> = records.map(|r| OsStr::from_bytes(r).into()).collect();
    (paths.len() == count).then_some(paths)
}

/// Whether B is a whole list without a path (load/kept.rs).
pub(crate) fn is_empty_list(b: &[u8]) -> bool {
    parse_list(b).is_some_and(|paths| paths.is_empty())
}

/// PATHS as LIST; a .done one goes. No part of a list is ever under that name:
/// until the new one is whole, what was there stays.
fn write_list(list: &Path, paths: &BTreeSet<PathBuf>) -> Result<(), String> {
    // autorewritten
    use std::io::Write as _;
    let part = list.with_extension("new");
    let write = || {
        // One that a stopped run left, which `create_new` refuses; if it can't
        // go, that says so.
        let _ = std::fs::remove_file(&part);
        let mut f = std::fs::File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        f.write_all(&list_bytes(paths))?;
        std::fs::rename(&part, list)?;
        match std::fs::remove_file(done_path(list)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    };
    write().map_err(|e| format!("{}: {e}", list.display()))
}

/// Those of LISTED that have a label now, as `paths` finds them; what can't be
/// looked at into WARNED. For an empty list the tree isn't read.
fn labelled_now(
    listed: &BTreeSet<PathBuf>,
    target: &str,
    dirs: &[&str],
    attr: &str,
    warned: &mut Vec<String>,
) -> Vec<Found> {
    // autorewritten
    if listed.is_empty() {
        return Vec::new();
    }
    let mut found = paths(target, dirs, attr, warned).unwrap_or_else(|e| {
        warned.push(e);
        Vec::new()
    });
    found.retain(|f| f.label && listed.contains(&f.name));
    found
}

/// The list of a run that was through (.done), if it is whole and no run since
/// has left LIST.
fn list_of_done(list: &Path) -> Option<BTreeSet<PathBuf>> {
    let b = std::fs::read(done_path(list)).ok()?;
    if list.exists() {
        return None;
    }
    parse_list(&b)
}

/// LIST, of a run that stopped. None without a whole one, which WARNED says
/// where there is something under its name.
fn list_of_stopped(list: &Path, warned: &mut Vec<String>) -> Option<BTreeSet<PathBuf>> {
    // autorewritten
    let why = match std::fs::read(list) {
        Ok(b) => match parse_list(&b) {
            Some(listed) => return Some(listed),
            None => "not a whole list of this bko-holt's".into(),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => e.to_string(),
    };
    warned.push(format!(
        "{}: {why}: discarded, and a new one is made",
        list.display()
    ));
    None
}

/// The paths by an earlier run of this stage, if it left a whole list. All of
/// them of one that stopped: a label there is setfiles's. Of one that was
/// through, those that have no label now: none had one when it ended, so
/// somebody else gave it (a relabelling, a start of the restored system), and
/// it stays; the rest is written as LIST again.
fn earlier(
    list: &Path,
    target: &str,
    dirs: &[&str],
    attr: &str,
    warned: &mut Vec<String>,
) -> Result<Option<BTreeSet<PathBuf>>, String> {
    // autorewritten
    let Some(mut listed) = list_of_done(list) else {
        return Ok(list_of_stopped(list, warned));
    };
    for f in labelled_now(&listed, target, dirs, attr, warned) {
        listed.remove(&f.name);
    }
    write_list(list, &listed)?;
    Ok(Some(listed))
}

/// Whether the tree at TARGET has the config without which setfiles isn't run.
/// One that can't be found or read is none (a link loop), as for that step's
/// own `[ -f /etc/selinux/config ]`.
fn has_config(target: &str) -> bool {
    let config = Path::new(target).join("etc/selinux/config");
    matches!(resolve_in_target(target, &config), Ok(Some(c)) if c.is_file())
}

/// `keep`, of the attribute ATTR: what it did, and its warnings. With no
/// OWNER (`kept.for`) an old list doesn't count.
fn keep(
    list: &Path,
    owner: &Path,
    target: &str,
    dirs: &[&str],
    attr: &str,
) -> Result<(String, Vec<String>), String> {
    // autorewritten
    let mut warned = Vec::new();
    let all = dirs.join(" and ");
    if owner.exists()
        && let Some(listed) = earlier(list, target, dirs, attr, &mut warned)?
    {
        let said = format!(
            "{} paths of {all} had no SELinux label, by an earlier run's list",
            listed.len()
        );
        return Ok((said, warned));
    }
    let found = if has_config(target) {
        paths(target, dirs, attr, &mut warned)?
    } else {
        Vec::new()
    };
    let none: BTreeSet<PathBuf> = found
        .into_iter()
        .filter(|f| !f.label && !made_there(&f.at))
        .map(|f| f.name)
        .collect();
    write_list(list, &none)?;
    let said = format!("{} paths of {all} have no SELinux label", none.len());
    Ok((said, warned))
}

/// `back`, of the attribute ATTR: the paths whose label it took off, and its
/// warnings. The list goes on under its .done name once all is done; with a
/// warning it stays.
fn back(list: &Path, target: &str, dirs: &[&str], attr: &str) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let (mut done, mut warned) = (Vec::new(), Vec::new());
    let listed = std::fs::read(list)
        .map_err(|e| e.to_string())
        .and_then(|b| parse_list(&b).ok_or_else(|| "not a whole list of no-label's".into()));
    let listed = match listed {
        Ok(listed) => listed,
        Err(e) => {
            warned.push(format!(
                "{}: {e}: what had no SELinux label in {} may have one now",
                list.display(),
                dirs.join(" and ")
            ));
            return (done, warned);
        }
    };
    for f in labelled_now(&listed, target, dirs, attr, &mut warned) {
        let p = f.at.display();
        match Real.remove_xattr(&f.at, attr) {
            Ok(()) => done.push(p.to_string()),
            // Gone since the look at it.
            Err(e) if e.raw_os_error() == Some(ENODATA) => {}
            Err(e) => warned.push(format!(
                "{p}: the SELinux label it hadn't got on the source is NOT taken off: {e}"
            )),
        }
    }
    if warned.is_empty()
        && let Err(e) = std::fs::rename(list, done_path(list))
    {
        warned.push(format!("{}: {e}: not renamed", list.display()));
    }
    (done, warned)
}

/// `bko-holt no-label keep|back TARGET DIR...`.
pub fn main(args: &[String]) -> u8 {
    let (list, owner) = (list_path(), super::kept::marker());
    run(args, Path::new(&list), Path::new(&owner), LABEL)
}

/// `main`, of the attribute ATTR, with its list at LIST and `kept.for` at OWNER.
fn run(args: &[String], list: &Path, owner: &Path, attr: &str) -> u8 {
    let warn = |w: &[String]| {
        for w in w {
            eprintln!("warning: bko-holt no-label: {w}");
        }
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["keep", target, ref dirs @ ..] if !dirs.is_empty() => {
            match keep(list, owner, target, dirs, attr) {
                Ok((said, warned)) => {
                    println!("no-label: {said}");
                    warn(&warned);
                    0
                }
                Err(e) => {
                    eprintln!("bko-holt no-label: {e}");
                    1
                }
            }
        }
        ["back", target, ref dirs @ ..] if !dirs.is_empty() => {
            let (done, warned) = back(list, target, dirs, attr);
            for d in &done {
                println!("no-label: {d}: no SELinux label, as on the source");
            }
            println!(
                "no-label: {} labels taken off, {} warnings",
                done.len(),
                warned.len()
            );
            warn(&warned);
            0
        }
        _ => {
            eprintln!("usage: bko-holt no-label keep|back TARGET DIR...");
            2
        }
    }
}

impl super::commands::Builder<'_> {
    /// OUT, whose last step is setfiles over DIRS of the tree at T, with
    /// `no-label keep` at AT, before anything runs in the chroot, and
    /// `no-label back` last.
    pub(crate) fn no_label_around(
        &self,
        t: &str,
        dirs: &[&str],
        at: usize,
        out: &mut Vec<super::commands::Cmd>,
    ) {
        use super::commands::Cmd;
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let step = |what: &str| {
            let args = [exe.as_str(), "no-label", what, t].into_iter();
            Cmd::new(&args.chain(dirs.iter().copied()).collect::<Vec<_>>()).warns()
        };
        let dirs = dirs.join(" and ");
        // DECISION(no-selinux-label-stays): what had no SELinux label in /boot and /etc/kernel ends
        // without one again. Alternative: keep the label that setfiles gives it. User, 2026-12-27.
        out.push(step("back").why(format!(
            "{dirs}: what was restored without a SELinux label has none again"
        )));
        out.insert(at, step("keep").why(format!(
            "{dirs}: which paths were restored without a SELinux label, kept (an earlier run of this stage's list stays)"
        )));
    }
}

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod tests {
    use super::*;
    use crate::load::commands::tests::{fakes, run_script};
    use crate::testutil::TempDir;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// In place of security.selinux, which only root may set.
    const ATTR: &str = "user.bko_test";
    const DIRS: [&str; 2] = ["/boot", "/etc/kernel"];
    const CONFIG: &str = "SELINUX=permissive\nSELINUXTYPE=targeted\n";

    /// P's mtime made SECS seconds after now.
    fn set_mtime(p: &Path, secs: i64) {
        use std::time::{Duration, SystemTime};
        let (now, by) = (SystemTime::now(), Duration::from_secs(secs.unsigned_abs()));
        let then = if secs < 0 { now - by } else { now + by };
        std::fs::File::open(p).unwrap().set_modified(then).unwrap();
    }

    /// A restored tree and what is beside it.
    struct Bed {
        tmp: TempDir,
        t: PathBuf,
        list: PathBuf,
        owner: PathBuf,
    }

    impl Bed {
        /// With /boot and /etc/kernel holding FILES, the paths LABELLED labelled; None
        /// where the file system has no user attributes.
        fn new(tag: &str, files: &[&str], labelled: &[&str]) -> Option<Self> {
            let tmp = TempDir::new(tag);
            let t = tmp.path().join("t");
            for etc in ["etc", "usr/etc"] {
                std::fs::create_dir_all(t.join(etc).join("selinux")).unwrap();
                std::fs::write(t.join(etc).join("selinux/config"), CONFIG).unwrap();
            }
            for f in files {
                let p = t.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, "source").unwrap();
            }
            if let Err(e) = Real.set_xattr(tmp.path(), ATTR, b"x") {
                crate::skip::skip(&format!("no user xattrs here: {e}"));
                return None;
            }
            for l in labelled {
                Real.set_xattr(&t.join(l), ATTR, b"restored").unwrap();
            }
            let (list, owner) = (tmp.path().join("no-label"), tmp.path().join("kept.for"));
            let b = Self {
                tmp,
                t,
                list,
                owner,
            };
            b.restored();
            Some(b)
        }

        /// All that is in /boot and /etc/kernel has the source's mtime, as an archiver
        /// leaves it.
        fn restored(&self) {
            let (mut all, mut warned) = (Vec::new(), Vec::new());
            for top in ["boot", "etc/kernel", "usr/etc/kernel"].map(|d| self.t.join(d)) {
                if top.exists() {
                    walk(&top, &top, ATTR, &mut all, &mut warned);
                }
            }
            assert!(warned.is_empty(), "{warned:?}");
            for f in all.iter().filter(|f| !f.at.is_symlink()) {
                set_mtime(&f.at, -86400);
            }
        }

        fn keep(&self) -> String {
            let t = self.t.to_str().unwrap();
            let (said, warned) = keep(&self.list, &self.owner, t, &DIRS, ATTR).unwrap();
            assert!(warned.is_empty(), "{warned:?}");
            said
        }

        fn back(&self) -> usize {
            let (done, warned) = back(&self.list, self.t.to_str().unwrap(), &DIRS, ATTR);
            assert!(warned.is_empty(), "{warned:?}");
            assert!(!self.list.exists() && done_path(&self.list).exists());
            done.len()
        }

        /// What `bootctl install` does: the entry token renamed into place,
        /// /etc/kernel made where there is none.
        fn bootctl(&self) {
            std::fs::create_dir_all(self.t.join("etc/kernel")).unwrap();
            self.anew("etc/kernel/entry-token");
        }

        /// F made anew, and renamed into place (dracut, grub2-mkconfig).
        fn anew(&self, f: &str) {
            let (p, new) = (self.t.join(f), self.t.join(f).with_extension("tmp"));
            std::fs::write(&new, "load").unwrap();
            std::fs::rename(&new, &p).unwrap();
        }

        /// The boot stage's own setfiles step, of a layout that has it, run
        /// with the tree in the chroot's place, and a setfiles that
        /// labels each path it is given and all below it.
        fn setfiles(&self) {
            let b = crate::load::commands::tests::built_from(
                &crate::load::layout::sample::bios_mbr(),
                &[],
            );
            let steps = b.stage(crate::load::Stage::Boot);
            let i = steps
                .iter()
                .position(|c| {
                    c.argv
                        .last()
                        .is_some_and(|a| a.contains("; setfiles \"$f\" /boot "))
                })
                .unwrap();
            assert!(
                steps[i + 1].argv[1..] == ["no-label", "back", "/mnt/bko-target", DIRS[0], DIRS[1]],
                "{:?}",
                steps[i + 1].argv
            );
            for (f, text) in [
                ("etc/selinux/targeted/contexts/files/file_contexts", ""),
                ("boot/loads-own", ""),
                ("var/log/bko-holt/load.log", ""),
            ] {
                let p = self.t.join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            let script =
                ["/etc/", "/boot ", "/var/log/"]
                    .iter()
                    .fold(steps[i].argv[4].clone(), |s, d| {
                        s.replace(&format!(" {d}"), &format!(" \"$R\"{d}"))
                            .replace(&format!("={d}"), &format!("=\"$R\"{d}"))
                    });
            let py = "import os, sys\n\
def label(p):\n    if not os.path.islink(p): os.setxattr(p, 'user.bko_test', b'policy')\n\
for top in sys.argv[2:]:\n    label(top)\n    \
for d, ds, fs in os.walk(top):\n        for n in ds + fs: label(os.path.join(d, n))\n";
            let bin = fakes(
                self.tmp.path(),
                &[("setfiles", format!("exec python3 -c \"{py}\" \"$@\""))],
            );
            let o = run_script(&script, &bin, &self.t, &self.tmp.path().join("tmp"), None);
            assert!(
                o.status.success(),
                "{script}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            assert_eq!(self.label("boot/loads-own"), "policy", "{script}");
            assert_eq!(
                self.label("var/log/bko-holt/load.log"),
                "policy",
                "{script}"
            );
        }

        fn label(&self, f: &str) -> String {
            match crate::load::rootmeta::get_xattr(&self.t.join(f), ATTR) {
                Ok(v) => String::from_utf8(v).unwrap(),
                Err(e) => {
                    assert_eq!(e.raw_os_error(), Some(ENODATA), "{f}: {e}");
                    "none".into()
                }
            }
        }

        fn labels(&self, files: &[&str]) -> Vec<String> {
            files.iter().map(|f| self.label(f)).collect()
        }
    }

    /// Qubes OS's dom0 (HoltTest1 qf6b): a policy, and /etc/kernel without
    /// labels.  They stay without; a file that bootctl makes there gets one.
    #[test]
    fn what_had_no_label_has_none_after_setfiles() {
        let files = ["etc/kernel/install.d/90 a'b.install", "etc/kernel/cmdline"];
        let Some(b) = Bed::new("no-label-qubes", &files, &[]) else {
            return;
        };
        assert_eq!(
            b.keep(),
            "4 paths of /boot and /etc/kernel have no SELinux label"
        );
        b.bootctl();
        let mtime = std::fs::metadata(b.t.join("etc/kernel"))
            .unwrap()
            .mtime_nsec();
        b.setfiles();
        assert_eq!(b.label("etc/kernel"), "policy");
        assert_eq!(b.back(), 4);
        let all = [
            "etc/kernel",
            "etc/kernel/install.d",
            files[0],
            files[1],
            "etc/kernel/entry-token",
        ];
        assert_eq!(b.labels(&all), ["none", "none", "none", "none", "policy"]);
        assert_eq!(
            std::fs::metadata(b.t.join("etc/kernel"))
                .unwrap()
                .mtime_nsec(),
            mtime
        );
    }

    /// A labelled system is as setfiles leaves it: with an entry token
    /// made again, and with an /etc/kernel that bootctl makes.
    #[test]
    fn a_labelled_system_gets_the_policys_labels() {
        let (d, token) = ("etc/kernel", "etc/kernel/entry-token");
        for files in [&[token][..], &[]] {
            let labelled = if files.is_empty() {
                &[][..]
            } else {
                &[d, token]
            };
            let Some(b) = Bed::new("no-label-labelled", files, labelled) else {
                return;
            };
            assert_eq!(
                b.keep(),
                "0 paths of /boot and /etc/kernel have no SELinux label"
            );
            b.bootctl();
            assert_eq!(b.label(token), "none");
            b.setfiles();
            assert_eq!(b.back(), 0);
            assert_eq!(b.labels(&[d, token]), ["policy", "policy"], "{files:?}");
        }
    }

    /// One file without a label among others that have one: it alone stays
    /// without, also when bootctl made it again.
    #[test]
    fn one_path_without_a_label_stays_so() {
        let (d, token, cmdline) = ("etc/kernel", "etc/kernel/entry-token", "etc/kernel/cmdline");
        let Some(b) = Bed::new("no-label-mixed", &[token, cmdline], &[d, cmdline]) else {
            return;
        };
        b.keep();
        b.bootctl();
        b.setfiles();
        assert_eq!(b.back(), 1);
        assert_eq!(b.labels(&[d, token, cmdline]), ["policy", "none", "policy"]);
    }

    /// A run that stopped after bootctl, or after setfiles: the run again
    /// goes by its list.  With no `kept.for`, or a list that isn't whole, by
    /// the tree.
    #[test]
    fn a_run_again_goes_by_the_first_ones_list() {
        let (d, token) = ("etc/kernel", "etc/kernel/entry-token");
        for relabelled in [false, true] {
            let Some(b) = Bed::new(
                "no-label-again",
                &["etc/kernel/cmdline"],
                &["etc/kernel/cmdline"],
            ) else {
                return;
            };
            std::fs::write(&b.owner, "").unwrap();
            assert_eq!(
                b.keep(),
                "1 paths of /boot and /etc/kernel have no SELinux label"
            );
            b.bootctl();
            if relabelled {
                b.setfiles();
            }
            assert!(b.keep().ends_with("by an earlier run's list"));
            b.bootctl();
            b.setfiles();
            assert_eq!(b.back(), 1);
            assert_eq!(b.labels(&[d, token]), ["none", "policy"], "{relabelled}");
        }
        let Some(b) = Bed::new("no-label-hand", &[token], &[d]) else {
            return;
        };
        std::fs::write(
            &b.list,
            list_bytes(&BTreeSet::from([PathBuf::from(DIRS[1])])),
        )
        .unwrap();
        b.keep();
        let now = std::fs::read(&b.list).unwrap();
        assert_eq!(
            parse_list(&now),
            Some(BTreeSet::from([PathBuf::from("/etc/kernel/entry-token")]))
        );
        std::fs::write(&b.owner, "").unwrap();
        std::fs::write(&b.list, &now[..now.len() - 3]).unwrap();
        let t = b.t.to_str().unwrap();
        let (_, warned) = keep(&b.list, &b.owner, t, &DIRS, ATTR).unwrap();
        assert!(
            warned.len() == 1 && warned[0].contains("not a whole list"),
            "{warned:?}"
        );
        assert_eq!(std::fs::read(&b.list).unwrap(), now);
        // An older bko-holt's, of /etc/kernel alone.
        std::fs::write(&b.list, "bko-holt no-label 1 1\0/etc/kernel\0").unwrap();
        let (_, warned) = keep(&b.list, &b.owner, t, &DIRS, ATTR).unwrap();
        assert!(warned[0].contains("not a whole list"), "{warned:?}");
        assert_eq!(std::fs::read(&b.list).unwrap(), now);
    }

    const VMLINUZ: &str = "boot/vmlinuz-6.18.51-1.qubes.fc41.x86_64";
    const INITRAMFS: &str = "boot/initramfs-6.18.51-1.qubes.fc41.x86_64.img";
    const GRUB: [&str; 3] = [
        "boot/grub2/grub.cfg",
        "boot/grub2/grubenv",
        "boot/grub2/fonts/unicode.pf2",
    ];

    /// What the boot stage does in /boot: an initramfs and a grub.cfg made
    /// anew, grubenv written again, and a module there wasn't.
    fn boot_writers(b: &Bed) {
        b.anew(INITRAMFS);
        b.anew(GRUB[0]);
        std::fs::write(b.t.join(GRUB[1]), "load").unwrap();
        b.anew("boot/grub2/new.mod");
    }

    /// Qubes OS's /boot (HoltTest1 qf7a): the directory alone has a label.
    /// All others have none after the stage, also those that it made again;
    /// what it made that wasn't there gets the policy's.  So after a run that
    /// stopped anywhere, and after one that was through.
    #[test]
    fn a_boot_without_labels_stays_so() {
        let files = [VMLINUZ, INITRAMFS, GRUB[0], GRUB[1], GRUB[2]];
        for runs in 0..4 {
            let Some(b) = Bed::new("no-label-boot", &files, &["boot"]) else {
                return;
            };
            std::fs::write(&b.owner, "").unwrap();
            if runs > 0 {
                b.keep();
                boot_writers(&b);
            }
            if runs > 1 {
                b.setfiles();
            }
            if runs > 2 {
                assert_eq!(b.back(), 7);
            }
            // (With /boot/grub2 and its fonts.)
            assert!(b.keep().starts_with("7 paths of /boot and /etc/kernel ha"));
            boot_writers(&b);
            b.setfiles();
            assert_eq!(b.back(), 7);
            assert_eq!(b.labels(&files), ["none"; 5], "{runs}");
            let others = [
                "boot/grub2",
                "boot/grub2/fonts",
                "boot",
                "boot/grub2/new.mod",
            ];
            assert_eq!(
                b.labels(&others),
                ["none", "none", "policy", "policy"],
                "{runs}"
            );
        }
    }

    /// A labelled /boot gets the policy's labels, where the source's are
    /// stale (Tumbleweed's new kernel) and where the stage made a file again;
    /// so too after a run that stopped and whose list is gone.
    #[test]
    fn a_labelled_boot_gets_the_policys_labels() {
        let files = [VMLINUZ, INITRAMFS, GRUB[0], GRUB[1]];
        let all = [&files[..], &["boot", "boot/grub2"]].concat();
        for again in [false, true] {
            let Some(b) = Bed::new("no-label-boot-labelled", &files, &all) else {
                return;
            };
            if again {
                boot_writers(&b);
                if born(&b.t.join(INITRAMFS)).is_none() {
                    crate::skip::skip("no birth times here");
                    return;
                }
            }
            assert!(b.keep().starts_with("0 paths"), "{again}");
            boot_writers(&b);
            b.setfiles();
            assert_eq!(b.back(), 0);
            assert_eq!(b.labels(&all), ["policy"; 6], "{again}");
        }
    }

    /// A boot stage run once more after one that was through: a label that
    /// somebody gave since stays, on a file, a directory and one the stage
    /// makes again.  With the list of one that stopped, setfiles gave them,
    /// and they go.
    #[test]
    fn a_label_given_after_the_stage_stays() {
        let files = [VMLINUZ, INITRAMFS, GRUB[0]];
        let given = [VMLINUZ, INITRAMFS, "boot/grub2"];
        for through in [true, false] {
            let Some(b) = Bed::new("no-label-since", &files, &["boot"]) else {
                return;
            };
            std::fs::write(&b.owner, "").unwrap();
            assert!(b.keep().starts_with("4 paths"));
            boot_writers(&b);
            b.setfiles();
            if through {
                assert_eq!(b.back(), 4);
                for f in given {
                    Real.set_xattr(&b.t.join(f), ATTR, b"since").unwrap();
                }
            }
            let n = if through { 1 } else { 4 };
            assert!(b.keep().starts_with(&format!("{n} paths")), "{through}");
            assert!(!done_path(&b.list).exists());
            boot_writers(&b);
            b.setfiles();
            assert_eq!(b.back(), n);
            let want = if through { "policy" } else { "none" };
            assert_eq!(b.labels(&given), [want; 3], "{through}");
            assert_eq!(b.label(GRUB[0]), "none", "{through}");
        }
    }

    /// Made in the tree, by the times: at once, or a file that took a while
    /// to write.  Not one restored, its mtime from before, long after, or,
    /// with the rescue system's clock behind, after its own ctime.
    #[test]
    fn made_there_goes_by_the_times() {
        for (mtime, ctime, file, want) in [
            (1000, 1000, true, true),
            (1002, 1000, false, true),
            (1060, 1061, true, true),
            (1060, 1060, true, true),
            (1060, 1061, false, false),
            (1060, 1001, true, false),
            (1601, 2000, true, false),
            (900, 1001, true, false),
        ] {
            assert_eq!(
                made(1000, mtime, ctime, file),
                want,
                "{mtime} {ctime} {file}"
            );
        }
        let Some(b) = Bed::new("no-label-clock", &[VMLINUZ], &["boot"]) else {
            return;
        };
        set_mtime(&b.t.join(VMLINUZ), 60);
        assert!(
            b.keep().starts_with("1 paths"),
            "restored, the clock behind"
        );
    }

    /// Links in and at /etc/kernel aren't followed; one above it is, as in the
    /// chroot, never out of the tree.
    #[test]
    fn links_are_followed_only_above() {
        let Some(b) = Bed::new("no-label-links", &["usr/etc/kernel/cmdline"], &[]) else {
            return;
        };
        let out = b.tmp.path().join("out");
        std::fs::create_dir_all(out.join("kernel")).unwrap();
        std::fs::remove_dir_all(b.t.join("etc")).unwrap();
        symlink("/usr/etc", b.t.join("etc")).unwrap();
        symlink(&out, b.t.join("usr/etc/kernel/away")).unwrap();
        b.restored();
        assert_eq!(
            b.keep(),
            "3 paths of /boot and /etc/kernel have no SELinux label"
        );
        let l = parse_list(&std::fs::read(&b.list).unwrap()).unwrap();
        assert!(
            l.contains(Path::new("/etc/kernel/away")) && l.len() == 3,
            "{l:?}"
        );
        std::fs::remove_file(b.t.join("etc")).unwrap();
        symlink(&out, b.t.join("etc")).unwrap();
        assert_eq!(
            b.keep(),
            "0 paths of /boot and /etc/kernel have no SELinux label"
        );
    }

    /// A boot stage that stopped after bootctl, and its list gone (a restore
    /// stage run again, or the rescue system started again): what bootctl made
    /// isn't taken for restored, and gets its label.  What was restored
    /// without one still has none: a directory that bootctl wrote in a while
    /// after the restore too, and a file from after the rescue system's clock.
    #[test]
    fn what_an_earlier_run_made_is_not_listed() {
        let (d, token, cmdline) = ("etc/kernel", "etc/kernel/entry-token", "etc/kernel/cmdline");
        for files in [&[][..], &[cmdline]] {
            let Some(b) = Bed::new("no-label-left", files, &[]) else {
                return;
            };
            b.bootctl();
            if born(&b.t.join(token)).is_none() {
                crate::skip::skip("no birth times here");
                return;
            }
            for f in files {
                set_mtime(&b.t.join(d), 600);
                set_mtime(&b.t.join(f), 86400);
            }
            let n = 2 * files.len();
            assert_eq!(
                b.keep(),
                format!("{n} paths of /boot and /etc/kernel have no SELinux label")
            );
            b.bootctl();
            b.setfiles();
            assert_eq!(b.back(), n);
            assert_eq!(b.label(token), "policy", "{files:?}");
            assert_eq!(b.label(d), if n == 0 { "policy" } else { "none" });
            for f in files {
                assert_eq!(b.label(f), "none");
            }
        }
    }

    /// A label that can't be taken off (here the file isn't writable, as
    /// `SELinux` refuses it to all): one warning, exit status 0, and the list
    /// stays.
    #[test]
    fn a_label_that_stays_is_a_warning() {
        assert_eq!(LABEL, "security.selinux");
        let cmdline = "etc/kernel/cmdline";
        let Some(b) = Bed::new("no-label-stays", &[cmdline], &["etc/kernel"]) else {
            return;
        };
        assert_eq!(
            b.keep(),
            "1 paths of /boot and /etc/kernel have no SELinux label"
        );
        b.setfiles();
        let mode = std::fs::Permissions::from_mode(0o444);
        std::fs::set_permissions(b.t.join(cmdline), mode).unwrap();
        let t = b.t.to_str().unwrap();
        let args = ["back", t, DIRS[0], DIRS[1]].map(String::from);
        assert_eq!(run(&args, &b.list, &b.owner, ATTR), 0);
        if b.label(cmdline) == "none" {
            crate::skip::skip("root may take any off");
            return;
        }
        let (done, warned) = back(&b.list, t, &DIRS, ATTR);
        assert!(done.is_empty() && warned.len() == 1, "{done:?} {warned:?}");
        assert!(
            warned[0].contains("cmdline: the SELinux label"),
            "{warned:?}"
        );
        assert!(warned[0].contains("NOT taken off"), "{warned:?}");
        assert!(b.list.exists());
    }

    /// A system without `SELinux` (Debian's /etc/kernel/postinst.d): nothing
    /// is labelled, and nothing listed.
    #[test]
    fn without_a_config_the_list_is_empty() {
        let Some(b) = Bed::new("no-label-config", &["etc/kernel/postinst.d/dracut"], &[]) else {
            return;
        };
        assert_eq!(
            b.keep(),
            "3 paths of /boot and /etc/kernel have no SELinux label"
        );
        std::fs::remove_file(b.t.join("etc/selinux/config")).unwrap();
        assert_eq!(
            b.keep(),
            "0 paths of /boot and /etc/kernel have no SELinux label"
        );
        assert!(is_empty_list(&std::fs::read(&b.list).unwrap()));
        assert_eq!(b.back(), 0);
        // One that a loop of links hides is none, as for the setfiles step's
        // `[ -f ... ]`: the boot stage goes on.
        for f in ["etc/selinux/config", "etc/selinux", "etc"] {
            let (p, was) = (b.t.join(f), b.t.join("was"));
            if p.exists() {
                std::fs::rename(&p, &was).unwrap();
            }
            symlink(p.file_name().unwrap(), &p).unwrap();
            assert_eq!(
                b.keep(),
                "0 paths of /boot and /etc/kernel have no SELinux label",
                "{f}"
            );
            std::fs::remove_file(&p).unwrap();
            if was.exists() {
                std::fs::rename(&was, &p).unwrap();
            }
        }
    }

    /// What can't be done is a warning, and the list stays.
    #[test]
    fn no_list_or_a_cut_one_is_a_warning() {
        let tmp = TempDir::new("no-label-none");
        let (t, list) = (tmp.path().to_str().unwrap(), tmp.path().join("no-label"));
        for text in [None, Some(&b"bko-holt no-label 1 2\0/etc/kernel\0"[..])] {
            if let Some(b) = text {
                std::fs::write(&list, b).unwrap();
            }
            let (done, warned) = back(&list, t, &DIRS, ATTR);
            assert!(done.is_empty() && warned.len() == 1, "{warned:?}");
            assert_eq!(list.exists(), text.is_some());
        }
        let bad = keep(&tmp.path().join("no/no-label"), &list, t, &DIRS, ATTR);
        assert!(bad.is_err(), "{bad:?}");
    }

    /// What is on a file system that keeps no attributes (/proc; an ESP) is
    /// told from what has none, and isn't listed.
    #[test]
    fn a_file_system_without_attributes_is_left_out() {
        let proc = Path::new("/proc/version");
        assert_eq!(has(proc, ATTR).unwrap(), None);
        let (mut found, mut warned) = (Vec::new(), Vec::new());
        walk(proc, proc, ATTR, &mut found, &mut warned);
        assert!(found.is_empty() && warned.is_empty(), "{warned:?}");
    }

    /// Where the setfiles step is, each of the two is there once: `keep`
    /// before anything runs in the chroot, `back` right after setfiles and
    /// before the atimes go back; elsewhere neither.
    #[test]
    fn the_boot_stage_has_both_around_setfiles() {
        for (name, has) in [
            ("debian13", true),
            ("fedora44", true),
            ("pop24", true),
            ("tumbleweed", true),
            ("nixos2605", false),
            ("kinoite44", false),
            ("microos", false),
            ("freebsd15", false),
        ] {
            let j = std::fs::read_to_string(format!(
                "{}/tests/corpus/{name}/src.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let b = crate::load::commands::tests::built_from(&j, &[]);
            let bt: Vec<String> = b
                .stage(crate::load::Stage::Boot)
                .iter()
                .filter(|c| !c.is_note())
                .map(|c| c.argv.join(" "))
                .collect();
            let at = |what: &str| -> Vec<usize> {
                (0..bt.len()).filter(|&i| bt[i].contains(what)).collect()
            };
            let keep = at(" no-label keep /mnt/bko-target /boot /etc/kernel");
            let back = at(" no-label back /mnt/bko-target /boot /etc/kernel");
            let setfiles = at("setfiles \"$f\" /boot ");
            assert_eq!(
                (keep.len(), back.len(), setfiles.len()),
                (usize::from(has), usize::from(has), usize::from(has)),
                "{name}: {bt:#?}"
            );
            if has {
                assert!(keep[0] < at("chroot /mnt/bko-target")[0], "{name}: {bt:#?}");
                assert_eq!(back[0], setfiles[0] + 1, "{name}: {bt:#?}");
                assert!(
                    back[0] < *at("atimes.before").last().unwrap(),
                    "{name}: {bt:#?}"
                );
            }
        }
    }
}
