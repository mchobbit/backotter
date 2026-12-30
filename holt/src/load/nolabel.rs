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
use super::commands::Cmd;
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
    // autorewritten
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let warned = match args[..] {
        ["keep", target, ref dirs @ ..] if !dirs.is_empty() => {
            match keep(list, owner, target, dirs, attr) {
                Ok((said, warned)) => {
                    println!("no-label: {said}");
                    warned
                }
                Err(e) => {
                    eprintln!("bko-holt no-label: {e}");
                    return 1;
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
            warned
        }
        _ => {
            eprintln!("usage: bko-holt no-label keep|back TARGET DIR...");
            return 2;
        }
    };
    for w in &warned {
        eprintln!("warning: bko-holt no-label: {w}");
    }
    0
}

impl super::commands::Builder<'_> {
    /// OUT, whose last step is setfiles over DIRS of the tree at T, with
    /// `no-label keep` at AT, before anything runs in the chroot, and
    /// `no-label back` last.
    pub(crate) fn no_label_around(&self, t: &str, dirs: &[&str], at: usize, out: &mut Vec<Cmd>) {
        // autorewritten
        // Where it can't be told (no /proc), its name alone is looked up in PATH.
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let all = dirs.join(" and ");
        let step = |what: &str, why: &str| {
            let argv = [&[exe.as_str(), "no-label", what, t], dirs].concat();
            Cmd::new(&argv).warns().why(format!("{all}: {why}"))
        };
        // DECISION(no-selinux-label-stays): what had no SELinux label in /boot and /etc/kernel ends
        // without one again. Alternative: keep the label that setfiles gives it. User, 2026-12-27.
        out.push(step(
            "back",
            "what was restored without a SELinux label has none again",
        ));
        out.insert(at, step(
            "keep",
            "which paths were restored without a SELinux label, kept (an earlier run of this stage's list stays)",
        ));
    }
}

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod tests {
    use super::*;
    use crate::load::commands::tests::{built_from, fakes, run_script};
    use crate::load::layout::sample;
    use crate::load::rootmeta::{Real, Sys, born, get_xattr};
    use crate::load::{RUN_DIR, Stage};
    use crate::skip::skip;
    use crate::testutil::TempDir;
    use std::collections::BTreeSet;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, UNIX_EPOCH};

    /// In place of security.selinux, which only root may set.
    const ATTR: &str = "user.bko_test";
    const DIRS: [&str; 2] = ["/boot", "/etc/kernel"];

    // What the source had.
    const VMLINUZ: &str = "/boot/vmlinuz-6.18.51-1.qubes.fc41.x86_64";
    const INITRAMFS: &str = "/boot/initramfs-6.18.51-1.qubes.fc41.x86_64.img";
    const GRUB_CFG: &str = "/boot/grub2/grub.cfg";
    const GRUBENV: &str = "/boot/grub2/grubenv";
    const CMDLINE: &str = "/etc/kernel/cmdline";
    const INSTALL: &str = "/etc/kernel/install.d/90 a'b.install";
    const SOURCE: [&str; 6] = [VMLINUZ, INITRAMFS, GRUB_CFG, GRUBENV, CMDLINE, INSTALL];

    // What it hadn't, and the boot stage makes.
    const MODULE: &str = "/boot/grub2/new.mod";
    const TOKEN: &str = "/etc/kernel/entry-token";

    /// `SOURCE` and its directories, but not /boot itself, which alone has a
    /// label on Qubes OS.
    const QUBES: [&str; 9] = [
        "/boot/grub2",
        GRUB_CFG,
        GRUBENV,
        INITRAMFS,
        VMLINUZ,
        "/etc/kernel",
        CMDLINE,
        "/etc/kernel/install.d",
        INSTALL,
    ];

    /// The source's mtime: long before any birth here.
    const OLD: i64 = 1_600_000_000;

    /// What `keep` says of N paths by the tree.
    fn have(n: usize) -> String {
        format!("{n} paths of /boot and /etc/kernel have no SELinux label")
    }

    /// What `keep` says of N paths by an earlier run's list.
    fn had(n: usize) -> String {
        format!("{n} paths of /boot and /etc/kernel had no SELinux label, by an earlier run's list")
    }

    /// The system's own words for ERRNO.
    fn os_error(errno: i32) -> String {
        io::Error::from_raw_os_error(errno).to_string()
    }

    /// The paths of a list.
    fn list_of(paths: &[&str]) -> BTreeSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    /// P's mtime set to SECS seconds since 1970.
    fn set_mtime(p: &Path, secs: i64) {
        let then = UNIX_EPOCH + Duration::from_secs(secs.try_into().unwrap());
        fs::File::open(p).unwrap().set_modified(then).unwrap();
    }

    /// P's permissions set to MODE.
    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// P's extended attribute ATTR as text; None only where it has none.
    fn attr_of(p: &Path, attr: &str) -> Option<String> {
        match get_xattr(p, attr) {
            Ok(value) => Some(String::from_utf8(value).unwrap()),
            Err(e) => {
                // ENODATA.
                assert_eq!(e.raw_os_error(), Some(61), "{}: {e}", p.display());
                None
            }
        }
    }

    /// TOP and all below it, but no symbolic link: a directory first, and what
    /// is in it by name.
    fn all_of(top: &Path) -> Vec<PathBuf> {
        let mut all = Vec::new();
        if !top.is_symlink() && top.exists() {
            all.push(top.to_path_buf());
            if top.is_dir() {
                let mut below: Vec<_> = fs::read_dir(top)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .collect();
                below.sort();
                all.extend(below.iter().flat_map(|p| all_of(p)));
            }
        }
        all
    }

    /// A restored tree, and what is beside it. A path of the tree is written as
    /// the restored system has it.
    struct Bed {
        tmp: TempDir,
        target: String,
        list: PathBuf,
        owner: PathBuf,
    }

    impl Bed {
        /// A tree with FILES and a config of `SELinux`'s, in which only LABELLED
        /// have a label, one of the source's. None where the file system keeps no
        /// user attributes.
        fn new(tag: &str, files: &[&str], labelled: &[&str]) -> Option<Self> {
            let tmp = TempDir::new(tag);
            if let Err(e) = Sys::set_xattr(&mut Real, tmp.path(), ATTR, b"x") {
                skip(&format!("no user xattrs here: {e}"));
                return None;
            }
            let b = Self {
                target: tmp.path().join("t").to_str().unwrap().to_string(),
                list: tmp.path().join("no-label"),
                owner: tmp.path().join("kept.for"),
                tmp,
            };
            b.write(
                "/etc/selinux/config",
                "SELINUX=permissive\nSELINUXTYPE=targeted\n",
            );
            for f in files {
                b.write(f, "source");
            }
            for p in labelled {
                b.set_label(p, "source");
            }
            b.age();
            Some(b)
        }

        /// The path P of the tree.
        fn at(&self, p: &str) -> PathBuf {
            PathBuf::from(format!("{}{p}", self.target))
        }

        /// P with TEXT, written in place where it is there.
        fn write(&self, p: &str, text: &str) {
            let p = self.at(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }

        /// P made anew, and renamed into place.
        fn make(&self, p: &str) {
            let new = format!("{p}.tmp");
            self.write(&new, "stage");
            fs::rename(self.at(&new), self.at(p)).unwrap();
        }

        /// All paths in the DIRS, by their names in the tree.
        fn all(&self) -> Vec<String> {
            let tops = DIRS.iter().flat_map(|d| all_of(&self.at(d)));
            tops.map(|p| p.to_str().unwrap()[self.target.len()..].to_string())
                .collect()
        }

        /// The source's mtime on all in the DIRS, as an archiver leaves them.
        fn age(&self) {
            for p in self.all() {
                set_mtime(&self.at(&p), OLD);
            }
        }

        /// Makes /etc a link to itself: no DIR in it can be looked for. The
        /// warning that says so.
        fn loop_etc(&self) -> String {
            fs::remove_dir_all(self.at("/etc")).unwrap();
            symlink("etc", self.at("/etc")).unwrap();
            format!("{}/etc: too many symlinks", self.target)
        }

        /// P given the label LABEL.
        fn set_label(&self, p: &str, label: &str) {
            Sys::set_xattr(&mut Real, &self.at(p), ATTR, label.as_bytes()).unwrap();
        }

        /// The paths in the DIRS whose label is LABEL.
        fn with(&self, label: Option<&str>) -> Vec<String> {
            let mut all = self.all();
            all.retain(|p| attr_of(&self.at(p), ATTR).as_deref() == label);
            all
        }

        /// The list as it is now.
        fn listed(&self) -> BTreeSet<PathBuf> {
            parse_list(&fs::read(&self.list).unwrap()).unwrap()
        }

        /// `keep`, of the whole DIRS: what it says, and its warnings.
        fn keep(&self) -> (String, Vec<String>) {
            keep(&self.list, &self.owner, &self.target, &DIRS, ATTR).unwrap()
        }

        /// `keep`, which has to say this, without a warning.
        fn keeps(&self, said: &str) {
            assert_eq!(self.keep(), (said.to_string(), vec![]));
        }

        /// `keep`, which has to discard the list there is, because of WHY, and to
        /// say SAID of its own.
        fn discards(&self, why: &str, said: &str) {
            let list = self.list.display();
            let warning = format!("{list}: {why}: discarded, and a new one is made");
            assert_eq!(self.keep(), (said.to_string(), vec![warning]));
        }

        /// `back`, of the whole DIRS: what it took the label off, and its
        /// warnings.
        fn back(&self) -> (Vec<String>, Vec<String>) {
            back(&self.list, &self.target, &DIRS, ATTR)
        }

        /// `back`, which has to take as many labels off, without a warning, and to
        /// leave the list under its other name.
        fn takes_off(&self, n: usize) {
            let (done, warned) = self.back();
            assert_eq!((done.len(), warned), (n, vec![]), "{done:?}");
            assert!(!self.list.exists() && done_path(&self.list).exists());
        }

        /// What the stage's programs do: dracut, grub2-mkconfig, grub2-editenv,
        /// grub2-install and bootctl.
        fn programs(&self) {
            self.make(INITRAMFS);
            self.make(GRUB_CFG);
            self.write(GRUBENV, "stage");
            self.make(MODULE);
            self.make(TOKEN);
        }

        /// What setfiles does with the DIRS.
        fn setfiles(&self) {
            for p in self.all() {
                self.set_label(&p, "policy");
            }
        }

        /// The boot stage's own setfiles step, with the tree in the chroot's place.
        /// Its setfiles only notes what it is given, which has to be the DIRS and
        /// the log's; the DIRS are labelled here.
        fn stages_setfiles(&self) {
            let steps = built_from(&sample::bios_mbr(), &[]);
            let steps = steps.stage(Stage::Boot);
            let script = steps
                .iter()
                .filter_map(|c| c.argv.last())
                .find(|a| a.contains("; setfiles \"$f\" /boot "))
                .unwrap();
            let contexts = "/etc/selinux/targeted/contexts/files/file_contexts";
            self.write(contexts, "");
            self.write("/var/log/bko-holt/load.log", "");
            // Each path at the start of a word or of a value, below $R.
            let mut script = script.clone();
            for d in ["/etc/", "/boot ", "/var/log/"] {
                for before in [" ", "="] {
                    let (from, to) = (format!("{before}{d}"), format!("{before}\"$R\"{d}"));
                    script = script.replace(&from, &to);
                }
            }
            let notes = "printf '%s\\n' \"$@\" >\"$TMPDIR/given\"".to_string();
            let bin = fakes(self.tmp.path(), &[("setfiles", notes)]);
            let tmp = self.tmp.path().join("tmp");
            let o = run_script(&script, &bin, Path::new(&self.target), &tmp, None);
            let err = String::from_utf8_lossy(&o.stderr);
            assert!(o.status.success() && err.is_empty(), "{script}: {err}");
            let given = fs::read_to_string(tmp.join("given")).unwrap();
            let want = [contexts, "/boot", "/var/log/bko-holt", "/etc/kernel"]
                .map(|p| format!("{}{p}\n", self.target));
            assert_eq!(given, want.concat(), "{script}");
            self.setfiles();
        }
    }

    // ----- The whole stage

    /// Qubes OS's dom0 (`HoltTest1` qf6b and qf7a), with the setfiles step that the
    /// boot stage has: what had no label has none after it, also what a program
    /// made again; what wasn't there has the policy's, as has /boot. `back`
    /// leaves the times as they were.
    #[test]
    fn what_had_no_label_has_none_after_setfiles() {
        let Some(b) = Bed::new("no-label-qubes", &SOURCE, &["/boot"]) else {
            return;
        };
        b.keeps(&have(9));
        assert_eq!(b.listed(), list_of(&QUBES));
        b.programs();
        b.stages_setfiles();
        assert_eq!(b.with(Some("policy")), b.all());
        b.age();
        let done = QUBES.map(|p| format!("{}{p}", b.target));
        assert_eq!(b.back(), (done.to_vec(), vec![]));
        assert_eq!(b.with(None), QUBES);
        assert_eq!(b.with(Some("policy")), ["/boot", MODULE, TOKEN]);
        for p in b.all() {
            let m = fs::metadata(b.at(&p)).unwrap();
            assert_eq!((m.mtime(), m.mtime_nsec()), (OLD, 0), "{p}");
        }
    }

    /// A labelled system is as setfiles leaves it, also where the source's labels
    /// are stale (Tumbleweed's new kernel); but one path without a label among
    /// the others stays so. The same after a run that stopped and whose list is
    /// gone.
    #[test]
    fn a_labelled_system_gets_the_policys_labels() {
        for (bare, again) in [
            (None, false),
            (Some(CMDLINE), false),
            (None, true),
            (Some(CMDLINE), true),
        ] {
            let Some(b) = Bed::new("no-label-labelled", &SOURCE, &["/boot"]) else {
                return;
            };
            for p in b.all().iter().filter(|p| Some(p.as_str()) != bare) {
                b.set_label(p, "stale");
            }
            if again {
                b.programs();
                if born(&b.at(TOKEN)).is_none() {
                    skip("no birth times here");
                    continue;
                }
            }
            let n = usize::from(bare.is_some());
            b.keeps(&have(n));
            b.programs();
            b.setfiles();
            b.takes_off(n);
            assert_eq!(b.with(None), Vec::from_iter(bare));
            assert_eq!(b.with(Some("policy")).len(), b.all().len() - n);
        }
    }

    // ----- A run of the stage again

    /// Wherever the first run stopped, or when it was through, the next one goes
    /// by its list and ends as one alone would.
    #[test]
    fn a_run_again_goes_by_the_first_ones_list() {
        for stopped_after in ["keep", "programs", "setfiles", "back"] {
            let Some(b) = Bed::new("no-label-again", &SOURCE, &["/boot"]) else {
                return;
            };
            fs::write(&b.owner, "").unwrap();
            b.keeps(&have(9));
            if stopped_after != "keep" {
                b.programs();
            }
            if ["setfiles", "back"].contains(&stopped_after) {
                b.setfiles();
            }
            if stopped_after == "back" {
                b.takes_off(9);
            }
            b.keeps(&had(9));
            assert_eq!(b.listed(), list_of(&QUBES), "{stopped_after}");
            assert!(!done_path(&b.list).exists(), "{stopped_after}");
            b.programs();
            b.setfiles();
            b.takes_off(9);
            assert_eq!(b.with(None), QUBES, "{stopped_after}");
        }
    }

    /// Once the stage was through, a label that a path of the list has was given
    /// by somebody since, and stays: on a file, on a directory, and on one that the
    /// stage makes again.
    #[test]
    fn a_label_given_after_the_stage_stays() {
        let Some(b) = Bed::new("no-label-since", &SOURCE, &["/boot"]) else {
            return;
        };
        fs::write(&b.owner, "").unwrap();
        b.keep();
        b.programs();
        b.setfiles();
        b.takes_off(9);
        let given = [VMLINUZ, INITRAMFS, "/boot/grub2"];
        for p in given {
            b.set_label(p, "since");
        }
        b.keeps(&had(6));
        let mut bare = QUBES.to_vec();
        bare.retain(|p| !given.contains(p));
        assert_eq!(b.listed(), list_of(&bare));
        assert!(!done_path(&b.list).exists());
        b.programs();
        b.setfiles();
        b.takes_off(6);
        assert_eq!(b.with(None), bare);
    }

    /// With no `kept.for` the stage's commands are run by hand: `keep` goes by the
    /// tree, whichever lists there are.
    #[test]
    fn without_an_owner_the_list_is_made_again() {
        let Some(b) = Bed::new("no-label-hand", &[CMDLINE], &["/etc/kernel"]) else {
            return;
        };
        for old in [b.list.clone(), done_path(&b.list)] {
            fs::write(old, list_bytes(&list_of(&["/etc/kernel"]))).unwrap();
            b.keeps(&have(1));
            assert_eq!(b.listed(), list_of(&[CMDLINE]));
            assert!(!done_path(&b.list).exists());
        }
    }

    /// Which list counts: that of a run that stopped goes before that of one that
    /// was through, also where it isn't whole; then it is discarded with a
    /// warning, and the tree is gone by. A .done one that isn't whole is as none.
    #[test]
    fn a_stopped_runs_list_goes_before_a_done_one() {
        let Some(b) = Bed::new("no-label-two", &[CMDLINE], &["/etc/kernel"]) else {
            return;
        };
        let by_tree = list_of(&[CMDLINE]);
        let whole = list_bytes(&by_tree);
        let (other, done) = (list_of(&["/gone", "/not/there"]), done_path(&b.list));
        fs::write(&b.owner, "").unwrap();
        fs::write(&b.list, list_bytes(&other)).unwrap();
        fs::write(&done, &whole).unwrap();
        b.keeps(&had(2));
        assert_eq!(b.listed(), other);

        // Cut, empty, and an older bko-holt's.
        for not_whole in [
            &whole[..whole.len() - 3],
            b"",
            b"bko-holt no-label 1 1\0/etc/kernel\0",
        ] {
            fs::write(&b.list, not_whole).unwrap();
            fs::write(&done, list_bytes(&other)).unwrap();
            b.discards("not a whole list of this bko-holt's", &have(1));
            assert_eq!(b.listed(), by_tree);
            assert!(!done.exists());
        }
        // One that can't be read, for it is a link to itself.
        fs::remove_file(&b.list).unwrap();
        symlink("no-label", &b.list).unwrap();
        b.discards(&os_error(40), &have(1));
        assert_eq!(b.listed(), by_tree);

        fs::remove_file(&b.list).unwrap();
        fs::write(&done, &whole[1..]).unwrap();
        b.keeps(&have(1));
        assert!(!done.exists());

        // A link to nowhere is no list.
        fs::remove_file(&b.list).unwrap();
        symlink("nowhere", &b.list).unwrap();
        fs::write(&done, list_bytes(&other)).unwrap();
        b.keeps(&had(2));
        assert_eq!(b.listed(), other);
        assert!(!b.list.is_symlink());

        // The .done one has to be LIST again.
        fs::rename(&b.list, &done).unwrap();
        fs::create_dir(b.list.with_extension("new")).unwrap();
        let e = keep(&b.list, &b.owner, &b.target, &DIRS, ATTR);
        assert_eq!(e, Err(format!("{}: {}", b.list.display(), os_error(17))));
        assert!(!b.list.exists() && done.exists());
    }

    /// An empty list is a list, of a run that stopped as of one that was through,
    /// and needs no look at the tree, which here would be a warning.
    #[test]
    fn for_an_empty_list_the_tree_isnt_read() {
        let Some(b) = Bed::new("no-label-empty", &[], &[]) else {
            return;
        };
        fs::write(&b.owner, "").unwrap();
        let looped = b.loop_etc();
        for (paths, warned) in [(&[][..], vec![]), (&[CMDLINE], vec![looped])] {
            let (n, bytes) = (paths.len(), list_bytes(&list_of(paths)));
            fs::write(done_path(&b.list), &bytes).unwrap();
            assert_eq!(b.keep(), (had(n), warned.clone()));
            assert!(!done_path(&b.list).exists());
            b.keeps(&had(n));
            assert_eq!(fs::read(&b.list).unwrap(), bytes);
            assert_eq!(b.back(), (vec![], warned));
            assert_eq!(b.list.exists(), n > 0);
        }
    }

    // ----- What was made in the tree

    /// By the seconds of the birth, the mtime and the ctime: written as it was
    /// made, give or take what a file system rounds; or, a file, in the ten
    /// minutes after. Not with an mtime after the ctime, which an archiver set
    /// while the rescue system's clock was behind.
    #[test]
    fn made_there_goes_by_the_times() {
        const LONG: i64 = 10_000;
        for (mtime, ctime, file, dir) in [
            (-86400, LONG, false, false),
            (-3, LONG, false, false),
            (-2, LONG, true, true),
            (0, 0, true, true),
            (2, 0, true, true),
            (3, 2, false, false),
            (3, 3, true, false),
            (60, 61, true, false),
            (600, 600, true, false),
            (600, 599, false, false),
            (601, LONG, false, false),
        ] {
            let of = |is_file| made(LONG, LONG + mtime, LONG + ctime, is_file);
            assert_eq!((of(true), of(false)), (file, dir), "{mtime} {ctime}");
        }
        // Times that no clock gave are no panic.
        assert!(!made(-1, i64::MAX, i64::MAX, true));
        assert!(!made(1, i64::MIN, i64::MIN, true));
        assert!(!made(i64::MAX, i64::MIN, i64::MIN, true));
    }

    /// The same of what this host has had for a while, for a test's own paths are
    /// all just born: a file that took minutes to write was made in place; a
    /// directory, or a device, last written later than it was made is as a
    /// restored one; and of /proc, without birth times, nothing is told. It
    /// checks what there is, and passes over what changes meanwhile.
    #[test]
    fn made_there_of_the_hosts_own_paths() {
        let dirs = [
            "/", "/dev", "/etc", "/proc", "/run", "/usr", "/var", "/var/log",
        ];
        let below = dirs.iter().filter_map(|d| fs::read_dir(d).ok()).flatten();
        for p in below.filter_map(|e| Some(e.ok()?.path())) {
            let look = || {
                let m = fs::symlink_metadata(&p).ok()?;
                let birth = born(&p).map(|(secs, _)| secs);
                Some((birth, m.mtime(), m.ctime(), m.ino(), m.is_file()))
            };
            let before = look();
            let Some((birth, mtime, ctime, _, is_file)) = before else {
                continue;
            };
            let want = match birth.map(|b| mtime.saturating_sub(b)) {
                None => false,
                Some(3..=600) if is_file && mtime <= ctime => true,
                Some(3..) if !is_file => false,
                Some(_) => continue,
            };
            let is = made_there(&p);
            if look() == before {
                assert_eq!(is, want, "{}: {before:?}", p.display());
            }
        }
    }

    /// With no list left of a run that stopped, what that one made isn't taken
    /// for restored. What was restored without a label is: a directory that a
    /// program wrote in later, a file from after the rescue system's clock, and a
    /// symbolic link, whose times tell nothing.
    #[test]
    fn what_an_earlier_run_made_is_not_listed() {
        let made = ["/etc/kernel", TOKEN, "/boot/grub2/x86_64-efi"];
        let restored = ["/boot", "/boot/grub2", VMLINUZ, INITRAMFS];
        let Some(b) = Bed::new("no-label-left", &[VMLINUZ, INITRAMFS, TOKEN], &[]) else {
            return;
        };
        fs::create_dir_all(b.at(made[2])).unwrap();
        symlink("vmlinuz", b.at("/boot/link")).unwrap();
        if born(&b.at(TOKEN)).is_none() {
            skip("no birth times here");
            return;
        }
        let written = |p: &str, after: i64| {
            let (birth, _) = born(&b.at(p)).unwrap();
            set_mtime(&b.at(p), birth + after);
        };
        for p in made {
            written(p, 0);
        }
        written("/boot", -86400);
        written("/boot/grub2", 590);
        written(VMLINUZ, 86400);
        written(INITRAMFS, 590);
        for p in made {
            assert!(made_there(&b.at(p)), "{p}");
        }
        for p in restored {
            assert!(!made_there(&b.at(p)), "{p}");
        }
        assert!(!made_there(&b.at("/boot/link")));
        assert!(!made_there(&b.at("/boot/gone")));
        b.keeps(&have(5));
        let mut want = list_of(&restored);
        want.insert("/boot/link".into());
        assert_eq!(b.listed(), want);
    }

    // ----- The tree

    /// Whether a path has the attribute, itself and not what it links to, be it
    /// empty. /proc keeps none, as an ESP: that is told from a path without it,
    /// and nothing there is listed.
    #[test]
    fn a_file_system_without_attributes_is_left_out() {
        for proc in ["/proc", "/proc/version"].map(Path::new) {
            assert_eq!(has(proc, ATTR).unwrap(), None);
            let (mut found, mut warned) = (Vec::new(), Vec::new());
            walk(proc, proc, ATTR, &mut found, &mut warned);
            assert!(found.is_empty() && warned.is_empty(), "{warned:?}");
        }
        let Some(b) = Bed::new("no-label-has", &[VMLINUZ, INITRAMFS], &[VMLINUZ]) else {
            return;
        };
        symlink(b.at(VMLINUZ), b.at("/boot/link")).unwrap();
        assert_eq!(has(&b.at(VMLINUZ), ATTR).unwrap(), Some(true));
        assert_eq!(has(&b.at(VMLINUZ), "user.bko").unwrap(), Some(false));
        assert_eq!(has(&b.at(INITRAMFS), ATTR).unwrap(), Some(false));
        assert_eq!(has(&b.at("/boot/link"), ATTR).unwrap(), Some(false));
        b.set_label(VMLINUZ, "");
        assert_eq!(has(&b.at(VMLINUZ), ATTR).unwrap(), Some(true));
        // One among others, neither the first set nor the last.
        for attr in ["user.a", ATTR, "user.z"] {
            Sys::set_xattr(&mut Real, &b.at(INITRAMFS), attr, b"x").unwrap();
        }
        assert_eq!(has(&b.at(INITRAMFS), ATTR).unwrap(), Some(true));
        let gone = has(&b.at("/boot/gone"), ATTR).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    /// Each path once: the DIRs in the order given, a directory before what is in
    /// it, that by name, whatever the name. A DIR may be a file, and one that
    /// isn't there is none.
    #[test]
    fn paths_come_in_order() {
        let files = [
            "/boot/a/z",
            "/boot/a-b",
            "/boot/B",
            "/boot/.vmlinuz.hmac",
            "/boot/lost+found/#12",
            CMDLINE,
        ];
        let Some(b) = Bed::new("no-label-order", &files, &["/boot/a", CMDLINE]) else {
            return;
        };
        let odd = OsStr::from_bytes(b"/boot/\xff\n");
        let mut odd_at = OsString::from(&b.target);
        odd_at.push(odd);
        fs::write(odd_at, "").unwrap();
        let mut want: Vec<_> = [
            (CMDLINE, true),
            ("/boot", false),
            ("/boot/.vmlinuz.hmac", false),
            ("/boot/B", false),
            ("/boot/a", true),
            ("/boot/a/z", false),
            ("/boot/a-b", false),
            ("/boot/lost+found", false),
            ("/boot/lost+found/#12", false),
        ]
        .map(|(p, label)| (OsStr::new(p), label))
        .to_vec();
        want.push((odd, false));
        let mut warned = Vec::new();
        let dirs = [CMDLINE, "/srv", "/no/such", "/boot"];
        for target in [b.target.clone(), format!("{}/", b.target)] {
            let found = paths(&target, &dirs, ATTR, &mut warned).unwrap();
            let names: Vec<_> = found
                .iter()
                .map(|f| (f.name.as_os_str(), f.label))
                .collect();
            assert_eq!(names, want);
            for f in &found {
                let at = [b.target.as_bytes(), f.name.as_os_str().as_bytes()].concat();
                assert_eq!(f.at.as_os_str().as_bytes(), at);
            }
        }
        assert_eq!(warned, [""; 0]);
    }

    /// A DIR that is none of the tree's, or that can't be looked for, is an error,
    /// and `keep` leaves no list then.
    #[test]
    fn a_dir_that_cant_be_looked_for_is_an_error() {
        let Some(b) = Bed::new("no-label-dirs", &[CMDLINE], &[]) else {
            return;
        };
        symlink("loop", b.at("/loop")).unwrap();
        let none = |dir: &str| format!("{dir}: not a directory of the tree's");
        for (dir, why) in [
            ("/", none("/")),
            ("/boot/..", none("/boot/..")),
            ("", none("")),
            ("/loop/x", format!("{}/loop: too many symlinks", b.target)),
        ] {
            let (dirs, mut warned) = (["/etc/kernel", dir], Vec::new());
            let e = paths(&b.target, &dirs, ATTR, &mut warned).err();
            assert_eq!((e.as_ref(), warned), (Some(&why), vec![]));
            let kept = keep(&b.list, &b.owner, &b.target, &dirs, ATTR);
            assert_eq!(kept, Err(why));
            assert!(!b.list.exists());
        }
    }

    /// Links above a DIR are followed as in the chroot, never out of the tree; one
    /// at a DIR or below it is listed as itself.
    #[test]
    fn links_are_followed_only_above() {
        let files = ["/usr/etc/kernel/cmdline", "/usr/etc/selinux/config"];
        let Some(b) = Bed::new("no-label-links", &files, &[]) else {
            return;
        };
        let out = b.tmp.path().join("out");
        fs::create_dir_all(out.join("kernel")).unwrap();
        fs::create_dir_all(out.join("selinux")).unwrap();
        fs::write(out.join("selinux/config"), "").unwrap();
        fs::remove_dir_all(b.at("/etc")).unwrap();
        symlink("/nowhere", b.at("/boot")).unwrap();
        symlink(&out, b.at("/usr/etc/kernel/away")).unwrap();
        for p in ["/usr/etc/kernel", files[0]] {
            set_mtime(&b.at(p), OLD);
        }
        symlink("/../usr/etc", b.at("/etc")).unwrap();
        b.keeps(&have(4));
        let want = ["/boot", "/etc/kernel", "/etc/kernel/away", CMDLINE];
        assert_eq!(b.listed(), list_of(&want));
        let found = paths(&b.target, &["/etc/kernel"], ATTR, &mut Vec::new()).unwrap();
        assert_eq!(found[0].at, b.at("/usr/etc/kernel"));
        // Out of the tree by its text; in the chroot there is no such place.
        fs::remove_file(b.at("/etc")).unwrap();
        symlink(&out, b.at("/etc")).unwrap();
        b.keeps(&have(0));
    }

    /// What can't be read is a warning each, of `keep` and of `back`, which go on
    /// with the rest; the list stays then.
    #[test]
    fn what_cant_be_read_is_a_warning() {
        let (closed, unsearched, z) = ("/boot/closed", "/boot/unsearched", "/boot/z");
        let files = ["/boot/closed/a", "/boot/unsearched/b", z];
        let Some(b) = Bed::new("no-label-unread", &files, &["/boot"]) else {
            return;
        };
        let (mut found, mut warned) = (Vec::new(), Vec::new());
        let gone = b.at("/boot/gone");
        walk(&gone, &gone, ATTR, &mut found, &mut warned);
        let want = format!("{}: {}", gone.display(), os_error(2));
        assert_eq!((found.len(), warned), (0, vec![want]));

        // Its names can't be read; and they can, but nothing of them.
        set_mode(&b.at(closed), 0o300);
        set_mode(&b.at(unsearched), 0o600);
        let root = fs::read_dir(b.at(closed)).is_ok();
        let kept = b.keep();
        b.set_label(z, "policy");
        let taken = b.back();
        for p in [closed, unsearched] {
            set_mode(&b.at(p), 0o700);
        }
        if root {
            skip("root may read all");
            return;
        }
        let (t, denied) = (&b.target, os_error(13));
        let warnings = vec![
            format!("{t}{closed}: {denied}"),
            format!("{t}{unsearched}/b: {denied}"),
        ];
        assert_eq!(kept, (have(3), warnings.clone()));
        assert_eq!(taken, (vec![format!("{t}{z}")], warnings));
        assert_eq!(b.listed(), list_of(&[closed, unsearched, z]));
        assert!(!done_path(&b.list).exists());
    }

    /// A directory that doesn't tell its attributes, here because their names are
    /// more than the 64 KiB that Linux gives, isn't listed, and the warning says
    /// what that means. What is in it is.
    #[test]
    fn attributes_that_cant_be_read_are_a_warning() {
        let Some(b) = Bed::new("no-label-many", &[VMLINUZ, GRUB_CFG], &["/boot"]) else {
            return;
        };
        let grub = b.at("/boot/grub2");
        let mut names = (0..260).map(|i| format!("user.{i:0250}"));
        if !names.all(|n| Sys::set_xattr(&mut Real, &grub, &n, b"").is_ok()) {
            skip("no 64 KiB of attributes' names here");
            return;
        }
        fs::write(&b.owner, "").unwrap();
        let warning = format!(
            "{}: its extended attributes can't be read: {}: it may have a SELinux label it hadn't got on the source",
            grub.display(),
            os_error(7)
        );
        // Of the tree; then `back`; then of a .done list.
        assert_eq!(b.keep(), (have(2), vec![warning.clone()]));
        assert_eq!(b.listed(), list_of(&[VMLINUZ, GRUB_CFG]));
        b.setfiles();
        let (done, warned) = b.back();
        assert_eq!((done.len(), warned), (2, vec![warning.clone()]));
        fs::rename(&b.list, done_path(&b.list)).unwrap();
        assert_eq!(b.keep(), (had(2), vec![warning]));
    }

    /// Without the config, or with one that a loop of links hides, setfiles isn't
    /// run: the list is empty, written all the same, and the stage goes on. What
    /// is in the config is that step's to read.
    #[test]
    fn without_a_config_the_list_is_empty() {
        let Some(b) = Bed::new("no-label-config", &["/etc/kernel/postinst.d/dracut"], &[]) else {
            return;
        };
        for hidden in ["/etc/selinux/config", "/etc/selinux", "/etc"] {
            b.keeps(&have(3));
            let (p, aside) = (b.at(hidden), b.at("/aside"));
            fs::rename(&p, &aside).unwrap();
            b.keeps(&have(0));
            symlink(p.file_name().unwrap(), &p).unwrap();
            b.keeps(&have(0));
            assert_eq!(fs::read(&b.list).unwrap(), b"bko-holt no-label 2 0\0");
            fs::remove_file(&p).unwrap();
            fs::rename(&aside, &p).unwrap();
        }
        for text in ["", "SELINUX=disabled\n"] {
            b.write("/etc/selinux/config", text);
            b.keeps(&have(3));
        }
        // A directory of its name is none either; a link to one in the tree is.
        let config = b.at("/etc/selinux/config");
        fs::rename(&config, b.at("/etc/selinux/real")).unwrap();
        fs::create_dir(&config).unwrap();
        b.keeps(&have(0));
        b.takes_off(0);
        fs::remove_dir(&config).unwrap();
        symlink("/etc/selinux/real", &config).unwrap();
        b.keeps(&have(3));
    }

    // ----- The list

    /// Its bytes and names, which another run of this bko-holt reads, and
    /// load/kept.rs; whatever a path holds comes back.
    #[test]
    fn the_list_is_read_back_only_whole() {
        assert_eq!(list_path(), format!("{RUN_DIR}/no-label"));
        assert_eq!(
            done_path(Path::new("/r/no-label")),
            Path::new("/r/no-label.done")
        );
        let mut paths = list_of(&["/boot/b c", "/boot"]);
        paths.insert(OsStr::from_bytes(b"/boot/\n\xff").into());
        let whole = b"bko-holt no-label 2 3\0/boot\0/boot/\n\xff\0/boot/b c\0";
        assert_eq!(list_bytes(&paths), whole);
        assert_eq!(parse_list(whole), Some(paths));
        for cut in 0..whole.len() {
            assert_eq!(parse_list(&whole[..cut]), None, "{cut}");
        }
        for not_one in [
            &b"bko-holt no-label 2 1\0/boot\0/etc\0"[..],
            b"bko-holt no-label 2 2\0/boot\0/boot\0",
            b"bko-holt no-label 2 1\0/boot\0\0",
            b"bko-holt no-label 1 1\0/boot\0",
            b"bko-holt no-label 21\0/boot\0",
            b"bko-holt no-label 2 \0/boot\0",
            b"bko-holt no-label 2 1 \0/boot\0",
            b"bko-holt no-label 2 -1\0/boot\0",
            b"bko-holt no-label 2 1\xff\0/boot\0",
            b"bko-holt grub-meta 2 1\0/boot\0",
            b"\0",
        ] {
            let text = String::from_utf8_lossy(not_one);
            assert_eq!(parse_list(not_one), None, "{text:?}");
            assert!(!is_empty_list(not_one), "{text:?}");
        }
        assert!(is_empty_list(b"bko-holt no-label 2 0\0"));
        assert_eq!(list_bytes(&BTreeSet::new()), b"bko-holt no-label 2 0\0");
        assert!(!is_empty_list(b"bko-holt no-label 2 0"));
        assert!(!is_empty_list(b"bko-holt no-label 2 1\0/boot\0"));
        assert!(!is_empty_list(whole));
    }

    /// The list is its owner's alone, takes the place of any there was, and what a
    /// killed run left under the .new name is neither written through nor in the
    /// way.
    #[test]
    fn a_list_takes_the_place_of_all_there_were() {
        let tmp = TempDir::new("no-label-write");
        let list = tmp.path().join("no-label");
        let (new, done) = (tmp.path().join("no-label.new"), done_path(&list));
        let other = tmp.path().join("other");
        fs::write(&other, "other").unwrap();
        fs::write(&list, "old").unwrap();
        fs::write(&done, "older").unwrap();
        symlink(&other, &new).unwrap();
        let paths = list_of(&["/boot"]);
        write_list(&list, &paths).unwrap();
        assert_eq!(fs::read(&list).unwrap(), list_bytes(&paths));
        assert_eq!(fs::metadata(&list).unwrap().mode() & 0o7777, 0o600);
        assert_eq!(fs::read(&other).unwrap(), b"other");
        assert!(!new.is_symlink() && !done.exists());
    }

    /// Where the list can't be written, those there were stay, and the error names
    /// it. (That the disk is full: `a_cut_list_is_never_there`.)
    #[test]
    fn a_list_that_cant_be_written_leaves_the_old_ones() {
        let tmp = TempDir::new("no-label-unwritten");
        let list = tmp.path().join("no-label");
        let (new, done) = (tmp.path().join("no-label.new"), done_path(&list));
        let paths = list_of(&["/boot"]);
        let fails = |list: &Path, errno| {
            let want = format!("{}: {}", list.display(), os_error(errno));
            assert_eq!(write_list(list, &paths), Err(want));
        };
        fails(&tmp.path().join("no/no-label"), 2);

        fs::write(&list, "old").unwrap();
        fs::write(&done, "older").unwrap();
        fs::create_dir(&new).unwrap();
        fails(&list, 17);
        assert_eq!(fs::read(&list).unwrap(), b"old");
        assert_eq!(fs::read(&done).unwrap(), b"older");
        fs::remove_dir(&new).unwrap();

        // Something else has its name: the new one stays beside it.
        fs::remove_file(&list).unwrap();
        fs::create_dir(&list).unwrap();
        fails(&list, 21);
        assert_eq!(fs::read(&new).unwrap(), list_bytes(&paths));
        assert_eq!(fs::read(&done).unwrap(), b"older");
        fs::remove_dir(&list).unwrap();

        // The old one of a run that was through can't go.
        fs::remove_file(&done).unwrap();
        fs::create_dir(&done).unwrap();
        fails(&list, 21);
        assert_eq!(fs::read(&list).unwrap(), list_bytes(&paths));
    }

    // ----- What `back` can't do

    /// Without a whole list nothing is touched; what is there stays.
    #[test]
    fn no_list_or_a_cut_one_is_a_warning() {
        let Some(b) = Bed::new("no-label-none", &[CMDLINE], &["/etc/kernel", CMDLINE]) else {
            return;
        };
        let cut = &b"bko-holt no-label 2 2\0/etc/kernel\0"[..];
        for (text, why) in [
            (None, os_error(2)),
            (Some(cut), "not a whole list of no-label's".to_string()),
        ] {
            if let Some(text) = text {
                fs::write(&b.list, text).unwrap();
            }
            let warning = format!(
                "{}: {why}: what had no SELinux label in /boot and /etc/kernel may have one now",
                b.list.display()
            );
            assert_eq!(b.back(), (vec![], vec![warning]));
            assert_eq!(fs::read(&b.list).ok().as_deref(), text);
            assert!(!done_path(&b.list).exists());
        }
        assert_eq!(b.with(Some("source")), ["/etc/kernel", CMDLINE]);
    }

    /// A label that can't be taken off (here the file isn't writable; `SELinux`
    /// refuses it to all) is a warning, the others go, and the list stays for a
    /// run again.
    #[test]
    fn a_label_that_stays_is_a_warning() {
        let Some(b) = Bed::new("no-label-stays", &[CMDLINE, INSTALL], &["/etc/kernel"]) else {
            return;
        };
        b.keep();
        b.setfiles();
        set_mode(&b.at(CMDLINE), 0o444);
        let (done, warned) = b.back();
        if b.with(None) == b.all()[1..] {
            skip("root may take any off");
            return;
        }
        let rest = ["/etc/kernel/install.d", INSTALL];
        assert_eq!(done, rest.map(|p| format!("{}{p}", b.target)));
        let warning = format!(
            "{}{CMDLINE}: the SELinux label it hadn't got on the source is NOT taken off: {}",
            b.target,
            os_error(13)
        );
        assert_eq!(warned, [warning.as_str()]);
        assert!(b.list.exists() && !done_path(&b.list).exists());
        // Nor is this one writable, but it has no label to take off.
        set_mode(&b.at(INSTALL), 0o444);
        assert_eq!(b.back(), (vec![], vec![warning]));
        set_mode(&b.at(CMDLINE), 0o644);
        b.takes_off(1);
        assert_eq!(b.with(Some("policy")), ["/etc/kernel"]);
    }

    /// `back` takes the label off what is in the list and there, no other; one
    /// that is gone by the time it is to be taken off (here with the same DIR's
    /// first turn) is no matter. The list goes on as it was.
    #[test]
    fn back_goes_by_the_list() {
        let Some(b) = Bed::new("no-label-back", &[VMLINUZ], &["/boot", VMLINUZ]) else {
            return;
        };
        let list = list_of(&[VMLINUZ, "/srv/gone"]);
        fs::write(&b.list, list_bytes(&list)).unwrap();
        let (done, warned) = back(&b.list, &b.target, &["/boot", "/boot"], ATTR);
        let at = b.at(VMLINUZ).display().to_string();
        assert_eq!((done, warned), (vec![at], vec![]));
        assert_eq!(fs::read(done_path(&b.list)).unwrap(), list_bytes(&list));
        assert_eq!(b.with(Some("source")), ["/boot"]);

        // Its other name is taken.
        fs::remove_file(done_path(&b.list)).unwrap();
        fs::create_dir(done_path(&b.list)).unwrap();
        fs::write(&b.list, list_bytes(&BTreeSet::new())).unwrap();
        let warning = format!("{}: {}: not renamed", b.list.display(), os_error(21));
        assert_eq!(b.back(), (vec![], vec![warning]));
        assert!(b.list.exists());
    }

    // ----- The command

    /// This test program, to run its test NAME alone, with what it prints.
    fn alone(name: &str) -> Vec<String> {
        let exe = std::env::current_exe().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let test = format!("{module}::{name}");
        let args = [&test, "--exact", "--nocapture", "--test-threads=1"];
        let mut argv = vec![exe.to_str().unwrap().to_string()];
        argv.extend(args.map(String::from));
        argv
    }

    /// Where it is set, `child_runs_it` does: the list, `kept.for` and the
    /// arguments, a line each.
    const CHILD: &str = "BKO_TEST_NO_LABEL";
    /// Between the test harness's own words and the child's.
    const CHILD_START: &str = "<child>";

    /// No test by itself: `run` for `said_by`, in a process of its own.
    #[test]
    fn child_runs_it() {
        if let Ok(words) = std::env::var(CHILD) {
            let words: Vec<String> = words.lines().map(str::to_string).collect();
            print!("{CHILD_START}");
            let status = run(&words[2..], words[0].as_ref(), words[1].as_ref(), ATTR);
            std::process::exit(status.into());
        }
    }

    /// `run` of ARGS in B, started by the shell script SH as its "$@": the exit
    /// status, standard output and standard error.
    fn said_by(sh: &str, b: &Bed, args: &[&str]) -> (i32, String, String) {
        let mut words = vec![b.list.to_str().unwrap(), b.owner.to_str().unwrap()];
        words.extend(args);
        let o = Command::new("/bin/sh")
            .args(["-c", sh, "sh"])
            .args(alone("child_runs_it"))
            .env(CHILD, words.join("\n"))
            .output()
            .unwrap();
        let out = String::from_utf8(o.stdout).unwrap();
        let (_, out) = out.split_once(CHILD_START).unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        (o.status.code().unwrap(), out.to_string(), err)
    }

    /// What load shows and logs of the two commands, and their exit status: only a
    /// `keep` that can't write its list stops the stage.
    #[test]
    fn the_command_says_what_it_did() {
        let Some(b) = Bed::new("no-label-run", &[CMDLINE, TOKEN], &["/etc/kernel"]) else {
            return;
        };
        let (t, list) = (b.target.as_str(), b.list.display());
        let run = |args: &[&str]| said_by("exec \"$@\"", &b, args);
        fs::write(&b.owner, "").unwrap();
        fs::write(&b.list, "").unwrap();
        let want = (
            0,
            "no-label: 2 paths of /etc/kernel have no SELinux label\n".to_string(),
            format!(
                "warning: bko-holt no-label: {list}: not a whole list of this bko-holt's: discarded, and a new one is made\n"
            ),
        );
        assert_eq!(run(&["keep", t, "/etc/kernel"]), want);
        b.setfiles();
        let want = (
            0,
            format!(
                "no-label: {t}{CMDLINE}: no SELinux label, as on the source\nno-label: {t}{TOKEN}: no SELinux label, as on the source\nno-label: 2 labels taken off, 0 warnings\n"
            ),
            String::new(),
        );
        assert_eq!(run(&["back", t, "/boot", "/etc/kernel"]), want);
        let want = (
            0,
            "no-label: 0 labels taken off, 1 warnings\n".to_string(),
            format!(
                "warning: bko-holt no-label: {list}: {}: what had no SELinux label in /etc/kernel may have one now\n",
                os_error(2)
            ),
        );
        assert_eq!(run(&["back", t, "/etc/kernel"]), want);
        fs::create_dir(&b.list).unwrap();
        fs::remove_file(done_path(&b.list)).unwrap();
        fs::remove_file(&b.owner).unwrap();
        let error = format!("bko-holt no-label: {list}: {}\n", os_error(21));
        assert_eq!(run(&["keep", t, "/boot"]), (1, String::new(), error));

        let usage = "usage: bko-holt no-label keep|back TARGET DIR...\n";
        for args in [
            &[][..],
            &["keep"],
            &["keep", t],
            &["back", t],
            &["Keep", t, "/boot"],
            &[t, "/boot", "keep"],
        ] {
            let want = (2, String::new(), usage.to_string());
            assert_eq!(run(args), want, "{args:?}");
        }
    }

    /// Both streams together, as in load's log: what was done, how much, and then
    /// each warning.
    #[test]
    fn the_command_says_its_warnings_last() {
        let files = ["/boot/closed/a", "/boot/shut/b"];
        let Some(b) = Bed::new("no-label-last", &files, &[]) else {
            return;
        };
        let t = b.target.as_str();
        let run = |what| {
            let (status, out, _) = said_by("exec \"$@\" 2>&1", &b, &[what, t, DIRS[0], DIRS[1]]);
            assert_eq!(status, 0, "{out}");
            out
        };
        let nothing = "no-label: 0 labels taken off, 0 warnings\n";
        fs::write(&b.list, list_bytes(&BTreeSet::new())).unwrap();
        assert_eq!(run("back"), nothing);

        let dirs = ["/boot/closed", "/boot/shut"].map(|p| b.at(p));
        for d in &dirs {
            set_mode(d, 0);
        }
        let root = fs::read_dir(&dirs[0]).is_ok();
        let (kept, taken) = (run("keep"), run("back"));
        for d in &dirs {
            set_mode(d, 0o700);
        }
        if root {
            skip("root may read all");
            return;
        }
        let warnings = dirs.map(|d| {
            let (d, denied) = (d.display(), os_error(13));
            format!("warning: bko-holt no-label: {d}: {denied}\n")
        });
        let warnings = warnings.concat();
        assert_eq!(kept, format!("no-label: {}\n{warnings}", have(3)));
        let counts = "no-label: 0 labels taken off, 2 warnings\n";
        assert_eq!(taken, format!("{counts}{warnings}"));
    }

    /// A list of which only a part can be written (here for a limit on the size of
    /// files, as for a full /run) is `keep`'s failure, and the old one stays.
    #[test]
    fn a_cut_list_is_never_there() {
        let long = ["a", "b", "c", "d", "e"].map(|c| format!("/boot/{}", c.repeat(250)));
        let files = long.each_ref().map(String::as_str);
        let Some(b) = Bed::new("no-label-full", &files, &[]) else {
            return;
        };
        fs::write(&b.list, "old").unwrap();
        let sh = "trap '' XFSZ && ulimit -f 1 && exec \"$@\"";
        let error = format!(
            "bko-holt no-label: {}: {}\n",
            b.list.display(),
            os_error(27)
        );
        let said = said_by(sh, &b, &["keep", &b.target, "/boot"]);
        assert_eq!(said, (1, String::new(), error));
        assert_eq!(fs::read(&b.list).unwrap(), b"old");
    }

    /// `main`, with the label itself and its own files in `RUN_DIR`: as root of a
    /// user namespace, with a /run of its own, in which root may label. There the
    /// tree has another file system in it, and a link with a label too.
    #[test]
    fn main_takes_the_real_label_off() {
        const INSIDE: &str = "BKO_TEST_NO_LABEL_INSIDE";
        assert_eq!(main(&[]), 2);
        if std::env::var_os(INSIDE).is_some() {
            main_in_a_run_of_its_own();
            return;
        }
        if Path::new("/sys/fs/selinux/enforce").exists() {
            skip("this kernel runs SELinux");
            return;
        }
        let inside = |argv: &[String]| {
            Command::new("unshare")
                .args(["--user", "--map-root-user", "--mount", "sh", "-c"])
                .args(["mount -t tmpfs tmpfs /run && exec \"$@\"", "sh"])
                .args(argv)
                .env(INSIDE, "1")
                .output()
        };
        let argv = alone("main_takes_the_real_label_off");
        // Root there may not reach this program in a directory that is another's.
        let only_listed = [&argv[..], &["--list".into()]].concat();
        if !inside(&only_listed).is_ok_and(|o| o.status.success()) {
            skip("no user namespace with a /run of its own here");
            return;
        }
        let o = inside(&argv).unwrap();
        let said = [o.stdout, o.stderr].concat();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&said));
    }

    /// What `main_takes_the_real_label_off` checks, with nothing in /run yet.
    fn main_in_a_run_of_its_own() {
        const LABEL: &str = "security.selinux";
        let t = "/run/t";
        let at = |p: &str| PathBuf::from(format!("{t}{p}"));
        let bare = [
            "/boot/link",
            "/boot/other",
            "/boot/other/a",
            "/boot/vmlinuz",
        ];
        let main = |what: &str| main(&[what, t, "/boot"].map(String::from));
        let set_label = |p: &str| Sys::set_xattr(&mut Real, &at(p), LABEL, b"policy").unwrap();

        fs::create_dir_all(at("/etc/selinux")).unwrap();
        fs::write(at("/etc/selinux/config"), "").unwrap();
        fs::create_dir_all(at("/boot/other")).unwrap();
        let mount = Command::new("mount")
            .args(["-t", "tmpfs", "tmpfs"])
            .arg(at("/boot/other"))
            .status();
        assert!(mount.unwrap().success());
        fs::write(at("/boot/other/a"), "").unwrap();
        fs::write(at("/boot/vmlinuz"), "").unwrap();
        symlink("vmlinuz", at("/boot/link")).unwrap();
        for p in &bare[1..] {
            set_mtime(&at(p), OLD);
        }
        set_label("/boot");

        // With no kept.for, the list there is doesn't count.
        let list = Path::new(RUN_DIR).join("no-label");
        fs::create_dir_all(RUN_DIR).unwrap();
        fs::write(&list, list_bytes(&list_of(&["/boot"]))).unwrap();
        assert_eq!(main("keep"), 0);
        assert_eq!(fs::read(&list).unwrap(), list_bytes(&list_of(&bare)));
        // With it, it does, though all has a label by now.
        for p in bare {
            set_label(p);
        }
        fs::write(Path::new(RUN_DIR).join("kept.for"), "").unwrap();
        assert_eq!(main("keep"), 0);
        assert_eq!(fs::read(&list).unwrap(), list_bytes(&list_of(&bare)));
        assert_eq!(main("back"), 0);
        for p in bare {
            assert_eq!(attr_of(&at(p), LABEL), None, "{p}");
        }
        assert_eq!(attr_of(&at("/boot"), LABEL).as_deref(), Some("policy"));
        assert!(!list.exists() && done_path(&list).exists());
    }

    // ----- The boot stage

    /// Where the setfiles step is, each of the two is there once: `keep` first of
    /// all once the atimes are kept, but for `grub-meta keep`; `back` right after
    /// setfiles and before the atimes go back. Elsewhere neither is.
    #[test]
    fn the_boot_stage_has_both_around_setfiles() {
        let exe = std::env::current_exe().unwrap();
        let exe = exe.to_str().unwrap();
        for (system, has_step) in [
            ("debian13", true),
            ("fedora44", true),
            ("pop24", true),
            ("tumbleweed", true),
            ("nixos2605", false),
            ("kinoite44", false),
            ("microos", false),
            ("freebsd15", false),
        ] {
            let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
            let json = fs::read_to_string(format!("{corpus}/{system}/src.json")).unwrap();
            let built = built_from(&json, &[]);
            let mut steps = built.stage(Stage::Boot).to_vec();
            steps.retain(|c| !c.is_note());
            let at = |is: &dyn Fn(&str) -> bool| -> Vec<usize> {
                let is = |i: &usize| is(&steps[*i].argv.join(" "));
                (0..steps.len()).filter(is).collect()
            };
            let ours = at(&|c| c.contains(" no-label "));
            let setfiles = at(&|c| c.contains("setfiles \"$f\" /boot "));
            if !has_step {
                assert!(ours.is_empty() && setfiles.is_empty(), "{system}");
                continue;
            }
            assert_eq!((ours.len(), setfiles.len()), (2, 1), "{system}");
            let (keep, back) = (ours[0], ours[1]);
            assert!(keep < at(&|c| c.starts_with("chroot "))[0], "{system}");
            let atimes = at(&|c| c.contains("atimes.before"));
            let grub_meta = at(&|c| c.contains(" grub-meta keep "));
            let between: Vec<_> = (atimes[0] + 1..keep).collect();
            assert_eq!(between, grub_meta, "{system}");
            assert_eq!(back, setfiles[0] + 1, "{system}");
            assert!(back < *atimes.last().unwrap(), "{system}");
            for (i, what, why) in [
                (
                    keep,
                    "keep",
                    "/boot and /etc/kernel: which paths were restored without a SELinux label, kept (an earlier run of this stage's list stays)",
                ),
                (
                    back,
                    "back",
                    "/boot and /etc/kernel: what was restored without a SELinux label has none again",
                ),
            ] {
                let argv = [
                    exe,
                    "no-label",
                    what,
                    "/mnt/bko-target",
                    "/boot",
                    "/etc/kernel",
                ];
                assert_eq!(steps[i].argv, argv, "{system}");
                assert_eq!(steps[i].why.as_deref(), Some(why), "{system}");
                assert!(steps[i].warns, "{system}");
            }
        }
    }
}
