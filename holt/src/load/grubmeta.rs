//! `bko-holt grub-meta keep|back TARGET DIR` (not in the usage: run by
//! load's boot stage where it runs grub-install or grub-mkconfig in the
//! restored system's chroot, `Builder::grub_meta_around`).
//!
//! The restore gave every file in GRUB's directory (DIR, /boot/grub or
//! /boot/grub2) the source's metadata.  grub-install then makes some of
//! them anew, under load's umask and as root: it unlinks DIR/PLATFORM's
//! modules, lists and images (`clean_grub_dir`) and writes core.efi,
//! grub.efi, core.img, load.cfg and the modules again; an older
//! grub-mkconfig renames its new grub.cfg over the old one (2.12 writes
//! into it).  A new file has the mode the umask gives it, root's user and
//! group, and none of the old one's ACLs, `SELinux` label or other extended
//! attributes.  MX Linux's installer runs under umask 0002: its core.efi,
//! grub.efi and load.cfg are 0664, and came back 0644 (docs/design/mx.md).
//!
//! # Symbolic links
//!
//! Those on the way to DIR, and DIR itself where it is one, are followed as
//! a chroot at TARGET would (`rewrite::resolve_in_target`); below it none is.
//!
//! # `keep`
//!
//! It runs before anything of the stage does in the chroot, and writes the
//! mode, owner, group and extended attributes of each regular file in
//! TARGET's DIR to `RUN_DIR/grub-meta`.  With no DIR in the tree the list is
//! empty, and written all the same.
//!
//! `back` removes the list once it has put all of it back.  So a list that
//! is there already is of a run of this boot stage that stopped between the
//! two, or whose `back` couldn't do it all, and the tree may have
//! grub-install's files.  It is this restore's: load removes any other's
//! before the stage's first step (load/kept.rs), and each one once its tree
//! has gone.
//!
//! The same layout's tree may also have been restored anew by hand, which no
//! mark tells.  So `keep` takes from the old list only what GRUB's programs
//! may have made anew (`merged`): a file that is gone, or that is another
//! one than the list was made of, unless an archiver put it there.  That
//! shows in the file alone: it has the mtime the list has, or one from
//! before it was made, which a file's writer never leaves.  No clock of an
//! earlier run is asked, which may have been set since.
//!
//! # `back`
//!
//! It runs after the stage's last write in the tree and before the atimes
//! are put back.  Each file of the list that is still a regular file gets
//! what differs from the list: owner and group, then the extended
//! attributes, then the mode (chown takes setuid off, and an ACL's mask is
//! the mode's group bits).  A file that has it all isn't touched; one that
//! isn't in the list keeps what grub-install gave it; contents and times
//! stay.
//!
//! `security.selinux` is the setfiles step's, which gives /boot the policy's
//! labels before this: a label that is there stays, and the kept one goes
//! only on a file without any.
//!
//! # What neither touches
//!
//! Not in the list: directories and symbolic links (grub-install makes
//! neither anew), inode flags, and `security.ima` and `security.evm`, which
//! sign or hash the old contents.
//!
//! # Failures
//!
//! `keep` fails (exit status 1) when DIR is refused (a loop of links, say)
//! or it can't write its list; a file it can't read is a warning, and one
//! with an extended attribute it can't read is listed with the rest.
//!
//! `back` never fails the stage: the system is bootable by then, and the
//! atimes and the read-only flags still have to be put back.  What it
//! couldn't put back is a `warning:` line each, which load shows and logs,
//! and exit status 0.
//!
//! Bad arguments are exit status 2.

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use super::rootmeta::{self, Stat, Sys as _, hex_decode, hex_encode, managed};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The list's first record begins with it.
const HEAD: &str = "bko-holt grub-meta 3";

/// The setfiles step's attribute (see above).
const LABEL: &str = "security.selinux";

/// ENODATA: no such extended attribute.
const ENODATA: i32 = 61;

/// EOPNOTSUPP: the file system has no extended attributes.
const EOPNOTSUPP: i32 = 95;

/// How much earlier than it was made a file may be dated by its file system,
/// in seconds: FAT keeps an mtime to two.
const COARSE: i64 = 2;

/// `st_mode`'s bits for the kind of file, and two of the kinds.
const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;

/// Extended attributes, each a name and its value.
type Xattrs = Vec<(String, Vec<u8>)>;

/// A time: seconds since 1970, and nanoseconds.
type Time = (i64, i64);

/// Which file it is: its inode, when that was made (None: its file system or
/// this system doesn't say), and when its contents were last written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct File {
    ino: u64,
    born: Option<Time>,
    written: Time,
}

/// One file of the list: its path below DIR, and its metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Kept {
    path: PathBuf,
    /// The permission bits (up to 07777).
    mode: u32,
    uid: u32,
    gid: u32,
    xattrs: Xattrs,
    /// It has attributes that couldn't be read, so one that isn't in
    /// `xattrs` may still be the source's.
    unread: bool,
    file: File,
}

/// The calls on one path, never following it.
trait Sys {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat>;
    /// The names of its extended attributes that the list has (`listed`).
    fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>>;
    fn xattr(&mut self, p: &Path, name: &str) -> io::Result<Vec<u8>>;
    fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()>;
    fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()>;
    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()>;
    /// Sets the mode of P, a regular file.
    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()>;
}

/// The kernel's calls.
struct Real;

impl Sys for Real {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
        rootmeta::Real.lstat(p)
    }
    fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
        let mut names = match rootmeta::Real.xattr_names(p) {
            Ok(names) => names,
            Err(e) if e.raw_os_error() == Some(EOPNOTSUPP) => Vec::new(),
            Err(e) => return Err(e),
        };
        names.retain(|n| listed(n));
        Ok(names)
    }
    fn xattr(&mut self, p: &Path, name: &str) -> io::Result<Vec<u8>> {
        rootmeta::get_xattr(p, name)
    }
    fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()> {
        rootmeta::Real.set_xattr(p, name, value)
    }
    fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()> {
        rootmeta::Real.remove_xattr(p, name)
    }
    fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
        rootmeta::Real.chown(p, uid, gid)
    }
    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
        rootmeta::chmod_file(p, mode)
    }
}

/// Whether the list has the extended attribute NAME: those a restore writes
/// (`rootmeta::managed`) and btrfs's properties, but not a signature or
/// hash of the contents, which grub-install changed.
fn listed(name: &str) -> bool {
    let of_contents = matches!(name, "security.ima" | "security.evm");
    !of_contents && (managed(name) || name.starts_with("btrfs."))
}

/// P's extended attributes that the list has, and whether some couldn't be
/// read, each of which is a line of WARNED.
fn xattrs_of(p: &Path, sys: &mut impl Sys, warned: &mut Vec<String>) -> (Xattrs, bool) {
    // autorewritten
    let warned_before = warned.len();
    let mut unread = |what: &str, e: &io::Error| {
        warned.push(format!(
            "{}: {what} can't be read: {e}: not put back if this stage changes it",
            p.display()
        ));
    };
    let names = sys.xattr_names(p).unwrap_or_else(|e| {
        unread("its extended attributes", &e);
        Vec::new()
    });
    let mut xattrs = Xattrs::new();
    for name in names {
        match sys.xattr(p, &name) {
            Ok(value) => xattrs.push((name, value)),
            Err(e) => unread(&name, &e),
        }
    }
    // Each that couldn't be read is a line.
    (xattrs, warned.len() > warned_before)
}

/// Which file P is; what can't be told is as if it were another.
fn file_of(p: &Path) -> File {
    std::fs::symlink_metadata(p)
        .map(|m| File {
            ino: m.ino(),
            born: rootmeta::born(p),
            written: (m.mtime(), m.mtime_nsec()),
        })
        .unwrap_or_default()
}

/// The paths of what is in the directory DIR, sorted; what can't be read
/// into WARNED.
fn entries(dir: &Path, warned: &mut Vec<String>) -> Vec<PathBuf> {
    // autorewritten
    let mut paths = Vec::new();
    let mut unread = |e: io::Error| warned.push(format!("{}: {e}", dir.display()));
    match std::fs::read_dir(dir) {
        Ok(found) => {
            for entry in found {
                match entry {
                    Ok(entry) => paths.push(entry.path()),
                    Err(e) => unread(e),
                }
            }
        }
        Err(e) => unread(e),
    }
    paths.sort();
    paths
}

/// The regular files below DIR, through its directories (mounts too) but no
/// symbolic link, into OUT, each directory's in the order of their names and
/// each as its path below BASE; what can't be read into WARNED.
fn walk(
    base: &Path,
    dir: &Path,
    sys: &mut impl Sys,
    out: &mut Vec<Kept>,
    warned: &mut Vec<String>,
) {
    // autorewritten
    for p in entries(dir, warned) {
        let st = match sys.lstat(&p) {
            Ok(st) => st,
            Err(e) => {
                warned.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        match st.mode & S_IFMT {
            S_IFDIR => walk(base, &p, sys, out, warned),
            S_IFREG => {
                let (xattrs, unread) = xattrs_of(&p, sys, warned);
                out.push(Kept {
                    // Never the whole P, which no list may hold: the walk
                    // begins at BASE and stays below it.
                    path: p.strip_prefix(base).unwrap_or(&p).to_path_buf(),
                    mode: st.mode & 0o7777,
                    uid: st.uid,
                    gid: st.gid,
                    xattrs,
                    unread,
                    file: file_of(&p),
                });
            }
            _ => {}
        }
    }
}

/// The list's bytes: records ended by NUL, the first `HEAD` and how many
/// files follow, then one for each file (`record`).
fn list_bytes(files: &[Kept]) -> Vec<u8> {
    let mut bytes = format!("{HEAD} {}\0", files.len()).into_bytes();
    for k in files {
        bytes.extend(record(k));
        bytes.push(0);
    }
    bytes
}

/// K's record: `MODE UID GID INO BORN WRITTEN[ NAME=VALUE]...[ ?]`, a tab and
/// its path.  The mode is octal, the times are `SECONDS.NANOSECONDS` (`-`:
/// none), each attribute's name and value are hex, and `?` is for `unread`.
/// The path is last and as it is: it may hold anything but a NUL.
fn record(k: &Kept) -> Vec<u8> {
    // autorewritten
    let time = |(secs, nanos): Time| format!("{secs}.{nanos}");
    let mut words = vec![
        format!("{:04o}", k.mode),
        k.uid.to_string(),
        k.gid.to_string(),
        k.file.ino.to_string(),
        k.file.born.map_or_else(|| "-".to_string(), time),
        time(k.file.written),
    ];
    let hex = |(name, value): &(String, Vec<u8>)| {
        format!("{}={}", hex_encode(name.as_bytes()), hex_encode(value))
    };
    words.extend(k.xattrs.iter().map(hex));
    if k.unread {
        words.push("?".to_string());
    }
    let mut record = words.join(" ").into_bytes();
    record.push(b'\t');
    record.extend(k.path.as_os_str().as_bytes());
    record
}

/// `list_bytes` read back; None when it isn't a whole one.
fn parse_list(b: &[u8]) -> Option<Vec<Kept>> {
    let mut records = b.strip_suffix(b"\0")?.split(|&c| c == 0);
    let head = std::str::from_utf8(records.next()?).ok()?;
    let count: usize = head.strip_prefix(HEAD)?.strip_prefix(' ')?.parse().ok()?;
    let files: Vec<Kept> = records.map(parse_record).collect::<Option<_>>()?;
    (files.len() == count).then_some(files)
}

/// One record of the list; None when it isn't one, or its path isn't a
/// plain one below DIR.
fn parse_record(r: &[u8]) -> Option<Kept> {
    // autorewritten
    // The first tab: the path may hold others.
    let tab = r.iter().position(|&b| b == b'\t')?;
    let path = plain_path(&r[tab + 1..])?;
    let words: Vec<&str> = std::str::from_utf8(&r[..tab]).ok()?.split(' ').collect();
    let (words, unread) = match words.as_slice() {
        [words @ .., "?"] => (words, true),
        words => (words, false),
    };
    let [mode, uid, gid, ino, born, written, xattrs @ ..] = words else {
        return None;
    };
    Some(Kept {
        path,
        mode: u32::from_str_radix(mode, 8)
            .ok()
            .filter(|mode| *mode <= 0o7777)?,
        uid: uid.parse().ok()?,
        gid: gid.parse().ok()?,
        xattrs: xattrs
            .iter()
            .map(|word| parse_xattr(word))
            .collect::<Option<_>>()?,
        unread,
        file: File {
            ino: ino.parse().ok()?,
            born: match *born {
                "-" => None,
                time => Some(parse_time(time)?),
            },
            written: parse_time(written)?,
        },
    })
}

/// A record's path, where it is one that stays below the directory it is
/// joined to: not empty nor absolute, and without `..`.
fn plain_path(b: &[u8]) -> Option<PathBuf> {
    let path = Path::new(OsStr::from_bytes(b));
    let plain = |c| matches!(c, std::path::Component::Normal(_));
    (!b.is_empty() && path.components().all(plain)).then(|| path.to_path_buf())
}

/// `SECONDS.NANOSECONDS`; the `-` of no time is the caller's to know.
fn parse_time(word: &str) -> Option<Time> {
    let (secs, nanos) = word.split_once('.')?;
    Some((secs.parse().ok()?, nanos.parse().ok()?))
}

/// `NAME=VALUE`, both hex.
fn parse_xattr(word: &str) -> Option<(String, Vec<u8>)> {
    let (name, value) = word.split_once('=')?;
    let name = String::from_utf8(hex_decode(name)?).ok()?;
    Some((name, hex_decode(value)?))
}

/// TARGET's DIR as a chroot at TARGET finds it; None when no directory is
/// there.
fn grub_dir(target: &str, dir: &str) -> Result<Option<PathBuf>, String> {
    let found = resolve_in_target(target, Path::new(&format!("{target}{dir}")))?;
    Ok(found.filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir())))
}

/// Whether GRUB's programs may have made NOW since the list was made, where
/// it had WAS at its path.  Not when it has WAS's contents still, or is the
/// same file (what writes into one leaves its metadata), nor when an archiver
/// gave it an mtime from before it was made.
fn made_anew(now: &File, was: Option<&File>) -> bool {
    let same_contents = |was: &File| now.written == was.written;
    // An inode's number is used again: only with its birth time is it one file.
    let same_file = |was: &File| now.born.is_some() && (now.ino, now.born) == (was.ino, was.born);
    let untouched = was.is_some_and(|was| same_contents(was) || same_file(was));
    let archived = |born: Time| now.written.0 + COARSE < born.0;
    !untouched && !now.born.is_some_and(archived)
}

/// The files for the list of a run again: OLD's where GRUB's programs may
/// have made the file anew (`made_anew`) or taken it away, else as FOUND.
/// One they made that OLD hasn't got is theirs, and isn't listed.
fn merged(old: Vec<Kept>, found: Vec<Kept>) -> Vec<Kept> {
    // autorewritten
    let mut old: BTreeMap<PathBuf, Kept> = old.into_iter().map(|k| (k.path.clone(), k)).collect();
    let mut files = Vec::new();
    for now in found {
        let was = old.remove(&now.path);
        let anew = made_anew(&now.file, was.as_ref().map(|was| &was.file));
        files.extend(if anew { was } else { Some(now) });
    }
    // What is left of OLD is gone from the tree.
    files.extend(old.into_values());
    files
}

/// The list an earlier run left at LIST, None when there is none (any more);
/// Err: why the one that is there doesn't count.  With no OWNER (`kept.for`)
/// the stage's commands are run by hand, and nothing says whose an old list
/// is: it counts where the files themselves tell, all with a birth time.
fn earlier_list(list: &Path, owner: &Path) -> Result<Option<Vec<Kept>>, String> {
    // autorewritten
    let files = match std::fs::read(list) {
        Ok(bytes) => {
            let files = parse_list(&bytes).ok_or("not a whole list of this bko-holt's")?;
            if !owner.exists() && files.iter().any(|k| k.file.born.is_none()) {
                return Err(
                    "whose it is can't be told, on a file system without birth times".to_string(),
                );
            }
            files
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.to_string()),
    };
    // A second look.  A list that came since the read is an old one with no
    // file in it: what GRUB's programs may have made anew isn't listed.  One
    // that went since doesn't count: each file is listed as found.
    Ok(list.exists().then_some(files))
}

/// BYTES written to LIST, mode 0600: they are whole under its name, or not
/// there.
fn write_list(list: &Path, bytes: &[u8]) -> io::Result<()> {
    // autorewritten
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let part = list.with_extension("new");
    // One that a stopped run left; if it can't go, making it anew says so.
    let _ = std::fs::remove_file(&part);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?
        .write_all(bytes)?;
    std::fs::rename(&part, list)
}

/// `keep`: what it did, and its warnings.  OWNER is load's `kept.for`, which
/// says that an old list is this restore's (`earlier_list`).
fn keep(
    list: &Path,
    owner: &Path,
    target: &str,
    dir: &str,
    sys: &mut impl Sys,
) -> Result<(String, Vec<String>), String> {
    // autorewritten
    let mut warned = Vec::new();
    let earlier = earlier_list(list, owner).unwrap_or_else(|e| {
        warned.push(format!(
            "{}: {e}: discarded, and a new one is made: a file in {dir} that an earlier run of this boot stage made anew keeps the mode, owner and attributes GRUB gave it",
            list.display()
        ));
        None
    });
    let mut found = Vec::new();
    if let Some(base) = grub_dir(target, dir)? {
        walk(&base, &base, sys, &mut found, &mut warned);
    }
    let (files, with) = match earlier {
        Some(old) => (merged(old, found), ", with an earlier run's list"),
        None => (found, ""),
    };
    write_list(list, &list_bytes(&files)).map_err(|e| format!("{}: {e}", list.display()))?;
    let said = format!("the metadata of {} files in {dir} kept{with}", files.len());
    Ok((said, warned))
}

/// What `back` did.
#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    /// Each file put back, and what of it.
    done: Vec<String>,
    /// Files that had it all, and those of which nothing could be put back:
    /// each failure is a line of `warned`.
    same: usize,
    /// Files no longer there.
    gone: usize,
    warned: Vec<String>,
}

/// What of one file was put back, and what couldn't be.
#[derive(Default)]
struct Tried {
    did: Vec<String>,
    failed: Vec<String>,
}

impl Tried {
    /// RESULT is of putting WHAT back, which is DID where it worked.
    fn note(&mut self, result: io::Result<()>, what: &str, did: String) {
        match result {
            Ok(()) => self.did.push(did),
            Err(e) => self.fail(what, &e),
        }
    }
    fn fail(&mut self, what: &str, e: &io::Error) {
        self.failed.push(format!("{what} NOT put back: {e}"));
    }
}

/// Whether each directory between BASE and P is one, and no symbolic link.
fn dirs_real(base: &Path, p: &Path, sys: &mut impl Sys) -> bool {
    p.ancestors()
        .skip(1)
        .take_while(|dir| *dir != base)
        .all(|dir| sys.lstat(dir).is_ok_and(|st| st.mode & S_IFMT == S_IFDIR))
}

/// K's owner and group put back on P, where it has others.  FOUND: what P had
/// before anything was put back.
fn owner_back(p: &Path, k: &Kept, found: Stat, sys: &mut impl Sys, tried: &mut Tried) {
    if (found.uid, found.gid) != (k.uid, k.gid) {
        let what = format!("owner {}:{}", k.uid, k.gid);
        let did = format!("{what} (was {}:{})", found.uid, found.gid);
        tried.note(sys.chown(p, k.uid, k.gid), &what, did);
    }
}

/// K's extended attributes put back on P, and those taken off that a restore
/// would have written and K hasn't got, unless K has unread ones.  A label
/// that is there stays.
fn xattrs_back(p: &Path, k: &Kept, sys: &mut impl Sys, tried: &mut Tried) {
    // autorewritten
    let now = match sys.xattr_names(p) {
        Ok(names) => names,
        Err(e) => return tried.fail("its extended attributes", &e),
    };
    for (name, value) in &k.xattrs {
        // The label the setfiles step gave it stays.
        let labelled = name == LABEL && now.contains(name);
        // Each as it is by then: XFS has an ACL under two names, and the
        // second came with the first.
        if !labelled && !sys.xattr(p, name).is_ok_and(|v| v == *value) {
            tried.note(sys.set_xattr(p, name, value), name, name.clone());
        }
    }
    // One that K hasn't got may be one that couldn't be read.
    if k.unread {
        return;
    }
    let kept = |name: &str| k.xattrs.iter().any(|(n, _)| n == name);
    // A btrfs property the new file has from its directory stays: it isn't
    // `managed`.
    for name in now.iter().filter(|n| managed(n) && *n != LABEL && !kept(n)) {
        match sys.remove_xattr(p, name) {
            // Gone with the other of its two names.
            Err(e) if e.raw_os_error() == Some(ENODATA) => {}
            result => tried.note(
                result,
                &format!("having no {name}"),
                format!("{name} removed (it had none)"),
            ),
        }
    }
}

/// K's mode put back on P, where it has another.  FOUND: what P had before
/// anything was put back.
fn mode_back(p: &Path, k: &Kept, found: Stat, sys: &mut impl Sys, tried: &mut Tried) {
    // As it is now: chown and an ACL change it.
    let now = sys.lstat(p).map_or(found.mode, |st| st.mode) & 0o7777;
    if now != k.mode {
        let what = format!("mode {:04o}", k.mode);
        let did = format!("{what} (was {:04o})", found.mode & 0o7777);
        tried.note(sys.chmod(p, k.mode), &what, did);
    }
}

/// K's metadata put back on its file below BASE, where it differs.
fn back_one(base: &Path, k: &Kept, sys: &mut impl Sys, r: &mut Report) {
    // autorewritten
    let p = base.join(&k.path);
    let name = p.display();
    let found = match sys.lstat(&p) {
        Ok(st) if st.mode & S_IFMT == S_IFREG && dirs_real(base, &p, sys) => st,
        Ok(_) => {
            r.warned.push(format!(
                "{name}: not the regular file it was restored as: left as it is"
            ));
            return;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            r.gone += 1;
            return;
        }
        Err(e) => {
            r.warned.push(format!("{name}: {e}"));
            return;
        }
    };
    // In this order: chown takes setuid off, and an ACL's mask is the mode's
    // group bits.
    let mut tried = Tried::default();
    owner_back(&p, k, found, sys, &mut tried);
    xattrs_back(&p, k, sys, &mut tried);
    mode_back(&p, k, found, sys, &mut tried);
    let failed = tried.failed.iter().map(|f| format!("{name}: {f}"));
    r.warned.extend(failed);
    if tried.did.is_empty() {
        r.same += 1;
    } else {
        r.done.push(format!("{name}: {}", tried.did.join(", ")));
    }
}

/// `back`.  The list goes once it is all put back; with a warning it stays,
/// for a run again.
fn back(list: &Path, target: &str, dir: &str, sys: &mut impl Sys) -> Report {
    // autorewritten
    let mut r = Report::default();
    let files = std::fs::read(list)
        .map_err(|e| e.to_string())
        .and_then(|b| parse_list(&b).ok_or_else(|| "not a whole list of grub-meta's".into()));
    let files = match files {
        Ok(files) => files,
        Err(e) => {
            r.warned.push(format!(
                "{}: {e}: the metadata of the files in {dir} that this stage made anew is NOT put back",
                list.display()
            ));
            return r;
        }
    };
    match grub_dir(target, dir) {
        Ok(Some(base)) => {
            for k in &files {
                back_one(&base, k, sys, &mut r);
            }
        }
        Ok(None) => r.gone = files.len(),
        Err(e) => r.warned.push(e),
    }
    if r.warned.is_empty()
        && let Err(e) = std::fs::remove_file(list)
    {
        let line = format!("{}: {e}: not removed", list.display());
        r.warned.push(line);
    }
    r
}

/// Where `keep` writes its list.
pub fn list_path() -> String {
    format!("{RUN_DIR}/grub-meta")
}

/// `bko-holt grub-meta keep|back TARGET DIR`.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["keep", target, dir] => main_keep(target, dir),
        ["back", target, dir] => main_back(target, dir),
        _ => {
            eprintln!("usage: bko-holt grub-meta keep|back TARGET DIR");
            2
        }
    }
}

/// Exit status 1 where it made no new list (see above).
fn main_keep(target: &str, dir: &str) -> u8 {
    // autorewritten
    let (list, owner) = (list_path(), super::kept::marker());
    match keep(Path::new(&list), Path::new(&owner), target, dir, &mut Real) {
        Ok((said, warned)) => {
            println!("grub-meta: {said}");
            print_warnings(&warned);
            0
        }
        Err(e) => {
            eprintln!("bko-holt grub-meta: {e}");
            1
        }
    }
}

/// Exit status 0 whatever it couldn't put back (see above).
fn main_back(target: &str, dir: &str) -> u8 {
    // autorewritten
    let r = back(Path::new(&list_path()), target, dir, &mut Real);
    for line in &r.done {
        println!("grub-meta: {line}");
    }
    println!(
        "grub-meta: {} files' metadata put back, {} had it, {} gone, {} warnings",
        r.done.len(),
        r.same,
        r.gone,
        r.warned.len()
    );
    print_warnings(&r.warned);
    0
}

/// Each as a line that load shows (`Cmd::warns`).
fn print_warnings(warned: &[String]) {
    for w in warned {
        eprintln!("warning: bko-holt grub-meta: {w}");
    }
}

/// GRUB's programs that write in its directory, as the boot stage names
/// them: in a step's argv, or in the script of its `sh -c`.
const WRITERS: [&str; 5] = [
    "grub-install",
    "grub2-install",
    "update-grub",
    "grub-mkconfig",
    "grub2-mkconfig",
];

impl super::commands::Builder<'_> {
    /// `around`, with the layout's GRUB directory.
    pub(crate) fn grub_meta_around(&self, t: &str, at: usize, out: &mut Vec<super::commands::Cmd>) {
        around(self.grub_dir(), t, at, out);
    }
}

/// OUT, the generic boot stage up to its tail, with `grub-meta keep` at AT
/// and `grub-meta back` last, both of DIR in the target T, where a step from
/// AT on runs one of GRUB's programs (`WRITERS`); else as it is.
fn around(dir: &str, t: &str, at: usize, out: &mut Vec<super::commands::Cmd>) {
    // autorewritten
    let writes = |arg: &String| WRITERS.iter().any(|w| arg.contains(w));
    if !out[at..].iter().flat_map(|c| &c.argv).any(writes) {
        return;
    }
    // It can't be told where /proc isn't mounted, say; the name alone is then
    // looked up in PATH.
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    let step = |what: &str, why: String| {
        super::commands::Cmd::new(&[exe.as_str(), "grub-meta", what, t, dir])
            .warns()
            .why(why)
    };
    out.insert(at, step("keep", format!("{dir}: each restored file's mode, owner and extended attributes, kept (those a run of this stage that stopped kept stay)")));
    out.push(step("back", format!("{dir}: the files GRUB's programs made anew get back the mode, owner, ACLs and other extended attributes they were restored with (a SELinux label only where a file has none)")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::cell::Cell;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const EPERM: i32 = 1;
    const ENOENT: i32 = 2;
    const EIO: i32 = 5;
    const ENOTDIR: i32 = 20;
    const EISDIR: i32 = 21;
    const S_IFLNK: u32 = 0o120_000;

    /// The system's own words for ERRNO, which aren't the same on each.
    fn os_error(errno: i32) -> String {
        io::Error::from_raw_os_error(errno).to_string()
    }

    // ----- Real files

    /// When the source wrote its files.
    const BACKED_UP: Time = (1_600_000_000, 123_456_789);

    /// A new file P, written now, with MODE whatever the umask is.
    fn put(p: &Path, content: &str, mode: u32) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let _ = fs::remove_file(p);
        fs::write(p, content).unwrap();
        set_mode(p, mode);
    }

    /// A new file P as an archiver restores it: with the mtime it had, WRITTEN.
    fn restore(p: &Path, written: Time, mode: u32) {
        put(p, "source", 0o600);
        let (secs, nanos) = (written.0.unsigned_abs(), written.1.unsigned_abs());
        let since = Duration::from_secs(secs) + Duration::from_nanos(nanos);
        set_mtime(p, UNIX_EPOCH + since);
        set_mode(p, mode);
    }

    /// P, which its owner may write.
    fn set_mtime(p: &Path, mtime: SystemTime) {
        let f = fs::File::options().write(true).open(p).unwrap();
        f.set_modified(mtime).unwrap();
    }

    fn set_mode(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    /// Whether P's file system has birth times; said where it hasn't.
    fn has_birth_times(p: &Path) -> bool {
        let has = rootmeta::born(p).is_some();
        if !has {
            eprintln!("skipped: no birth time");
        }
        has
    }

    const DIR: &str = "/boot/grub";

    /// The files of `Mx` that grub-install makes anew with another mode.
    const REMADE: [&str; 3] = [
        "x86_64-efi/core.efi",
        "x86_64-efi/grub.efi",
        "x86_64-efi/load.cfg",
    ];
    const CORE: &str = REMADE[0];
    const NORMAL: &str = "x86_64-efi/normal.mod";
    /// The one that isn't in the backup.
    const NEW: &str = "x86_64-efi/new.mod";

    /// A restored MX Linux (docs/design/mx.md): its tree, whose DIR has six
    /// files, and beside it the list and `kept.for`.
    struct Mx {
        tmp: TempDir,
        target: String,
        grub: PathBuf,
        list: PathBuf,
        owner: PathBuf,
        /// How many files were made in DIR.
        made: Cell<u32>,
    }

    impl Mx {
        /// One without DIR.
        fn bare(tag: &str) -> Self {
            // autorewritten
            let tmp = TempDir::new(&format!("grub-meta-{tag}"));
            let mx = Self {
                target: tmp.path().join("t").to_string_lossy().into_owned(),
                grub: tmp.path().join("t/boot/grub"),
                list: tmp.path().join("grub-meta"),
                owner: tmp.path().join("kept.for"),
                made: Cell::new(0),
                tmp,
            };
            fs::create_dir_all(mx.grub.parent().unwrap()).unwrap();
            fs::write(&mx.owner, "").unwrap();
            mx
        }
        fn new(tag: &str) -> Self {
            let mx = Self::bare(tag);
            for f in REMADE {
                mx.restore(f, BACKED_UP, 0o664);
            }
            mx.restore(NORMAL, BACKED_UP, 0o644);
            mx.restore("grubenv", BACKED_UP, 0o664);
            mx.restore("grub.cfg", BACKED_UP, 0o600);
            mx
        }
        /// F's old file moved out of the tree, not removed: else the new one
        /// may get its inode, and within one tick of the kernel's clock its
        /// birth time too, and is the same file to `made_anew`.  The number of
        /// files made so far, this one too.
        fn next(&self, f: &str) -> u32 {
            let n = self.made.get() + 1;
            self.made.set(n);
            let _ = fs::rename(self.at(f), self.tmp.path().join(format!("old-{n}")));
            n
        }
        fn restore(&self, f: &str, written: Time, mode: u32) {
            self.next(f);
            restore(&self.at(f), written, mode);
        }
        /// F as GRUB's programs make it anew.  Each file gets an mtime of its
        /// own, as in a run that takes its time; a later one than now, since
        /// one from before the file was made is an archiver's.
        fn make(&self, f: &str, mode: u32) {
            let hours = self.next(f);
            let p = self.at(f);
            put(&p, "load", 0o600);
            set_mtime(&p, SystemTime::now() + Duration::from_secs(3600) * hours);
            set_mode(&p, mode);
        }
        /// What grub-install under umask 022 leaves: new files, 0644.
        fn grub_install(&self) {
            for f in REMADE.into_iter().chain([NORMAL, NEW]) {
                self.make(f, 0o644);
            }
        }
        fn at(&self, f: &str) -> PathBuf {
            self.grub.join(f)
        }
        fn mode(&self, f: &str) -> u32 {
            mode(&self.at(f))
        }
        fn keep_by(&self, sys: &mut impl Sys) -> Result<(String, Vec<String>), String> {
            keep(&self.list, &self.owner, &self.target, DIR, sys)
        }
        /// `keep`, which has nothing to warn of: what it says.
        fn keep(&self) -> String {
            let (said, warned) = self.keep_by(&mut Real).unwrap();
            assert_eq!(warned, [""; 0]);
            said
        }
        fn back(&self) -> Report {
            back(&self.list, &self.target, DIR, &mut Real)
        }
        fn write_list(&self, files: &[Kept]) {
            fs::write(&self.list, list_bytes(files)).unwrap();
        }
        fn listed(&self) -> Vec<Kept> {
            parse_list(&fs::read(&self.list).unwrap()).unwrap()
        }
        fn listed_mode(&self, f: &str) -> u32 {
            let l = self.listed();
            l.iter().find(|k| k.path == Path::new(f)).unwrap().mode
        }
        /// `keep`'s warning where the old list doesn't count: WHY.
        fn discarded(&self, why: &str) -> String {
            format!(
                "{}: {why}: discarded, and a new one is made: a file in /boot/grub that an earlier run of this boot stage made anew keeps the mode, owner and attributes GRUB gave it",
                self.list.display()
            )
        }
    }

    // ----- Files that aren't there

    /// Files by path, for what a test's user can't set or have fail.  As the
    /// kernel does, chown takes setuid and setgid off, and an ACL sets the
    /// mode's group bits: here its value is that digit.
    #[derive(Default)]
    struct Fake {
        files: BTreeMap<PathBuf, (Stat, Xattrs)>,
        /// Each call: its name, the file's, and what else it was given; and
        /// ` again` on each but the first of the same.
        log: Vec<String>,
        /// Calls, as LOG has them, that fail, each with its errno.
        fails: Vec<(&'static str, i32)>,
        /// An ACL is listed under two names, as XFS does.
        xfs: bool,
        /// A real file that the first lstat removes.
        removes: Option<PathBuf>,
    }

    const ACL: &str = "system.posix_acl_access";
    /// XFS's two names of a file's ACL.
    const PAIR: [&str; 2] = [ACL, "trusted.SGI_ACL_FILE"];

    impl Fake {
        fn call(&mut self, call: &str, p: &Path, arg: &str) -> io::Result<()> {
            // autorewritten
            let name = p.file_name().unwrap().to_string_lossy();
            let mut call = format!("{call} {name}{arg}");
            if self.log.contains(&call) {
                call += " again";
            }
            let failed = self.fails.iter().find(|(c, _)| *c == call);
            self.log.push(call);
            failed.map_or(Ok(()), |(_, errno)| {
                Err(io::Error::from_raw_os_error(*errno))
            })
        }
        /// The calls of LOG that change something.
        fn changes(&self) -> Vec<&str> {
            // autorewritten
            let read = |c: &str| {
                ["lstat ", "names ", "read "]
                    .iter()
                    .any(|r| c.starts_with(r))
            };
            self.log
                .iter()
                .map(String::as_str)
                .filter(|c| !read(c))
                .collect()
        }
        fn at(&mut self, p: &Path) -> io::Result<&mut (Stat, Xattrs)> {
            let f = self.files.get_mut(p);
            f.ok_or_else(|| io::ErrorKind::NotFound.into())
        }
        /// The names that a change of the attribute NAME is of.
        fn names_of<'a>(&self, name: &'a str) -> Vec<&'a str> {
            if self.xfs && PAIR.contains(&name) {
                PAIR.to_vec()
            } else {
                vec![name]
            }
        }
    }

    /// What Linux says of an attribute that isn't there: `ENODATA`, in figures
    /// as that constant is tested too.
    fn no_attribute() -> io::Error {
        io::Error::from_raw_os_error(61)
    }

    impl Sys for Fake {
        fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
            if let Some(f) = self.removes.take() {
                fs::remove_file(f).unwrap();
            }
            self.call("lstat", p, "")?;
            Ok(self.at(p)?.0)
        }
        fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
            self.call("names", p, "")?;
            Ok(self.at(p)?.1.iter().map(|(n, _)| n.clone()).collect())
        }
        fn xattr(&mut self, p: &Path, name: &str) -> io::Result<Vec<u8>> {
            self.call("read", p, &format!(" {name}"))?;
            let has = self.at(p)?.1.iter().find(|(n, _)| n == name);
            has.map(|(_, v)| v.clone()).ok_or_else(no_attribute)
        }
        fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()> {
            // autorewritten
            let shown = String::from_utf8_lossy(value);
            self.call("set", p, &format!(" {name}={shown}"))?;
            for name in self.names_of(name) {
                let (st, xattrs) = self.at(p)?;
                xattrs.retain(|(n, _)| n != name);
                xattrs.push((name.into(), value.to_vec()));
                if name == ACL {
                    st.mode = st.mode & !0o070 | u32::from(value[0] - b'0') << 3;
                }
            }
            Ok(())
        }
        fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()> {
            self.call("remove", p, &format!(" {name}"))?;
            if !self.at(p)?.1.iter().any(|(n, _)| n == name) {
                return Err(no_attribute());
            }
            for name in self.names_of(name) {
                self.at(p)?.1.retain(|(n, _)| n != name);
            }
            Ok(())
        }
        fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
            self.call("chown", p, &format!(" {uid}:{gid}"))?;
            let st = &mut self.at(p)?.0;
            (st.uid, st.gid, st.mode) = (uid, gid, st.mode & !0o6000);
            Ok(())
        }
        fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
            self.call("chmod", p, &format!(" {mode:o}"))?;
            let st = &mut self.at(p)?.0;
            st.mode = st.mode & S_IFMT | mode;
            Ok(())
        }
    }

    const BASE: &str = "/t/boot/grub2";

    fn stat(mode: u32, uid: u32, gid: u32) -> Stat {
        Stat { mode, uid, gid }
    }

    fn xattrs(all: &[(&str, &str)]) -> Xattrs {
        let owned = |(n, v): &(&str, &str)| ((*n).into(), (*v).into());
        all.iter().map(owned).collect()
    }

    /// F's record: MODE, root's, and nothing more.
    fn kept(f: &str, mode: u32) -> Kept {
        // autorewritten
        Kept {
            path: f.into(),
            mode,
            uid: 0,
            gid: 0,
            xattrs: Vec::new(),
            unread: false,
            file: File::default(),
        }
    }

    /// DIR with the one file f, ST's permissions and owner, and XATTRS.
    fn fake_in(dir: &Path, st: Stat, xattrs: Xattrs) -> Fake {
        let st = stat(S_IFREG | st.mode, st.uid, st.gid);
        Fake {
            files: BTreeMap::from([(dir.join("f"), (st, xattrs))]),
            ..Fake::default()
        }
    }

    /// `fake_in` BASE.
    fn fake(st: Stat, xattrs: Xattrs) -> Fake {
        fake_in(Path::new(BASE), st, xattrs)
    }

    fn put_back(k: &Kept, sys: &mut Fake) -> Report {
        let mut r = Report::default();
        back_one(Path::new(BASE), k, sys, &mut r);
        r
    }

    /// The report of one file put back, all of it: WHAT.
    fn done(what: &str) -> Report {
        Report {
            done: vec![format!("{BASE}/f: {what}")],
            ..Report::default()
        }
    }

    /// The report of nothing but these warnings.
    fn warned(warned: &[String]) -> Report {
        Report {
            warned: warned.to_vec(),
            ..Report::default()
        }
    }

    /// The report of N files that aren't there.
    fn gone(n: usize) -> Report {
        Report {
            gone: n,
            ..Report::default()
        }
    }

    /// The warning where WHAT of P couldn't be read, by EIO.
    fn unread_line(p: &Path, what: &str) -> String {
        format!(
            "{}: {what} can't be read: {}: not put back if this stage changes it",
            p.display(),
            os_error(EIO)
        )
    }

    /// The warning where WHAT of BASE's f couldn't be put back.
    fn not_put_back(what: &str, errno: i32) -> String {
        format!("{BASE}/f: {what} NOT put back: {}", os_error(errno))
    }

    /// The warning where P is something else by now.
    fn another_kind(p: &Path) -> String {
        format!(
            "{}: not the regular file it was restored as: left as it is",
            p.display()
        )
    }

    // ----- What is read of the files

    /// A signature or hash of the old contents isn't the new file's.
    #[test]
    fn what_signs_the_contents_isnt_listed() {
        // autorewritten
        for (n, yes) in [
            ("security.selinux", true),
            ("security.capability", true),
            ("security.ima.x", true),
            ("system.posix_acl_access", true),
            ("system.posix_acl_default", true),
            ("trusted.x", true),
            ("user.x", true),
            ("btrfs.compression", true),
            ("security.ima", false),
            ("security.evm", false),
            ("system.data", false),
            ("btrfs", false),
            ("x.btrfs.", false),
        ] {
            assert_eq!(listed(n), yes, "{n}");
        }
    }

    // Real's calls work on 64-bit Linux alone (load/rootmeta.rs): elsewhere
    // each is an error, and a test that needs one can't pass.
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn reals_calls_are_of_the_file_itself() {
        // autorewritten
        let tmp = TempDir::new("grub-meta-real");
        let (f, link) = (tmp.path().join("f"), tmp.path().join("link"));
        put(&f, "", 0o640);
        symlink(&f, &link).unwrap();
        let st = Real.lstat(&f).unwrap();
        assert_eq!(st.mode, S_IFREG | 0o640);
        assert_eq!(Real.lstat(&link).unwrap().mode & S_IFMT, S_IFLNK);
        assert_eq!(Real.lstat(tmp.path()).unwrap().mode & S_IFMT, S_IFDIR);
        Real.chown(&f, st.uid, st.gid).unwrap();
        Real.chmod(&f, 0o604).unwrap();
        assert_eq!(mode(&f), 0o604);
        // Of a regular file alone.
        let dir_mode = mode(tmp.path());
        assert!(Real.chmod(&link, 0o600).is_err());
        assert!(Real.chmod(tmp.path(), 0o700).is_err());
        assert_eq!((mode(&f), mode(tmp.path())), (0o604, dir_mode));
        // Each fails as its system call.
        let none = tmp.path().join("none");
        for e in [
            Real.lstat(&none).err(),
            Real.xattr_names(&none).err(),
            Real.xattr(&none, "user.x").err(),
            Real.set_xattr(&none, "user.x", b"").err(),
            Real.remove_xattr(&none, "user.x").err(),
            Real.chown(&none, st.uid, st.gid).err(),
            Real.chmod(&none, 0o600).err(),
        ] {
            assert_eq!(e.unwrap().kind(), io::ErrorKind::NotFound);
        }
        if let Err(e) = Real.set_xattr(&f, "user.x", b"v\0") {
            eprintln!("skipped: user.x: {e}");
            return;
        }
        let has_x = |p: &Path| Real.xattr_names(p).unwrap().contains(&"user.x".into());
        assert_eq!((has_x(&f), has_x(&link)), (true, false));
        assert_eq!(Real.xattr(&f, "user.x").unwrap(), b"v\0");
        Real.remove_xattr(&f, "user.x").unwrap();
        for e in [
            Real.xattr(&f, "user.x").err(),
            Real.remove_xattr(&f, "user.x").err(),
        ] {
            assert_eq!(e.unwrap().raw_os_error(), Some(ENODATA));
        }
    }

    #[test]
    fn each_attribute_that_cant_be_read_is_a_line() {
        // autorewritten
        let f = Path::new(BASE).join("f");
        let line = |what: &str| unread_line(&f, what);
        let all = xattrs(&[("user.b", "1"), ("user.bad", "2"), ("user.a", "3")]);
        for (fails, has, lines) in [
            (vec![], all.clone(), vec![]),
            (
                vec![("read f user.bad", EIO)],
                xattrs(&[("user.b", "1"), ("user.a", "3")]),
                vec![line("user.bad")],
            ),
            (
                vec![("read f user.b", EIO), ("read f user.bad", EIO)],
                xattrs(&[("user.a", "3")]),
                vec![line("user.b"), line("user.bad")],
            ),
            (
                vec![("names f", EIO)],
                Vec::new(),
                vec![line("its extended attributes")],
            ),
        ] {
            let mut sys = fake(stat(0o644, 0, 0), all.clone());
            sys.fails = fails;
            // Another file's line says nothing of this one.
            let mut warned = vec!["before".to_string()];
            let got = xattrs_of(&f, &mut sys, &mut warned);
            assert_eq!(got, (has, !lines.is_empty()));
            assert_eq!(warned[0], "before");
            assert_eq!(warned[1..], lines);
        }
    }

    #[test]
    fn a_file_is_known_by_its_inode_and_times() {
        // autorewritten
        let tmp = TempDir::new("grub-meta-file");
        let p = tmp.path().join("f");
        assert_eq!(file_of(&p), File::default());
        restore(&p, BACKED_UP, 0o644);
        let m = fs::metadata(&p).unwrap();
        let want = File {
            ino: m.ino(),
            born: rootmeta::born(&p),
            written: (m.mtime(), m.mtime_nsec()),
        };
        assert_eq!(file_of(&p), want);
        // A link's own, not its file's.
        let link = tmp.path().join("link");
        symlink(&p, &link).unwrap();
        assert_ne!(file_of(&link).ino, want.ino);
    }

    /// When a file was made is known here (skipped, and said, where the
    /// test's file system doesn't have it), as std's glibc has it.
    #[test]
    fn born_is_the_files_birth_time() {
        // autorewritten
        let tmp = TempDir::new("grub-meta-born");
        let p = tmp.path().join("f");
        restore(&p, BACKED_UP, 0o644);
        let Ok(want) = fs::metadata(&p).unwrap().created() else {
            eprintln!("skipped: no birth time");
            return;
        };
        let want = want.duration_since(UNIX_EPOCH).unwrap();
        let (s, ns) = file_of(&p).born.unwrap();
        assert_eq!(
            (s.unsigned_abs(), ns),
            (want.as_secs(), want.subsec_nanos().into())
        );
        // An archiver's file, and a writer's.
        assert!(!made_anew(&file_of(&p), None));
        put(&p, "", 0o644);
        assert!(made_anew(&file_of(&p), None));
    }

    /// The regular files alone, in the order of their names, with what the
    /// calls say of each; and what can't be read is a line, the rest still
    /// listed.
    #[test]
    fn walk_lists_each_regular_file_below() {
        // autorewritten
        let tmp = TempDir::new("grub-meta-walk");
        let d = tmp.path();
        // What each is, SYS says: here they only have names.
        for f in [
            "z.cfg", "d.cfg", "d/b", "d/a", "d/e/x", "B", "bad", "notdir", "link", "fifo",
        ] {
            put(&d.join(f), "", 0o600);
        }
        let file = |mode: u32| (stat(mode, 7, 8), Vec::new());
        let with = xattrs(&[("user.x", "v"), ("user.bad", "v")]);
        let mut sys = Fake {
            files: BTreeMap::from(
                [
                    ("z.cfg", (stat(S_IFREG | 0o4755, 7, 8), with)),
                    ("d.cfg", file(S_IFREG | 0o600)),
                    ("d", file(S_IFDIR | 0o755)),
                    ("d/a", file(S_IFREG | 0o600)),
                    ("d/b", file(S_IFREG | 0o600)),
                    ("d/e", file(S_IFDIR | 0o755)),
                    ("d/e/x", file(S_IFREG | 0o600)),
                    ("B", file(S_IFREG | 0o600)),
                    ("notdir", file(S_IFDIR | 0o755)),
                    ("link", file(S_IFLNK | 0o777)),
                    ("fifo", file(0o010_600)),
                ]
                .map(|(f, has)| (d.join(f), has)),
            ),
            fails: vec![("lstat bad", EIO), ("read z.cfg user.bad", EIO)],
            ..Fake::default()
        };
        let (mut out, mut warned) = (Vec::new(), Vec::new());
        walk(d, d, &mut sys, &mut out, &mut warned);
        let paths: Vec<_> = out.iter().map(|k| k.path.to_str().unwrap()).collect();
        assert_eq!(paths, ["B", "d/a", "d/b", "d/e/x", "d.cfg", "z.cfg"]);
        let z = Kept {
            uid: 7,
            gid: 8,
            xattrs: xattrs(&[("user.x", "v")]),
            unread: true,
            file: file_of(&d.join("z.cfg")),
            ..kept("z.cfg", 0o4755)
        };
        assert_eq!(out[5], z);
        assert!(!out[0].unread);
        assert_eq!(
            warned,
            [
                format!("{}: {}", d.join("bad").display(), os_error(EIO)),
                format!("{}: {}", d.join("notdir").display(), os_error(ENOTDIR)),
                unread_line(&d.join("z.cfg"), "user.bad"),
            ]
        );
    }

    // ----- The list's text

    /// Files with all that a record can hold, and their list.
    fn a_list() -> (Vec<Kept>, Vec<u8>) {
        // autorewritten
        let files = vec![
            Kept {
                path: PathBuf::from(OsStr::from_bytes(b"a\tb\nc \xff")),
                uid: 1000,
                gid: 4_294_967_294,
                xattrs: vec![("user.a =\n".into(), vec![0, 9, 10, 255])],
                file: File {
                    ino: u64::MAX,
                    born: Some((-2, 5)),
                    written: (-1, 999_999_999),
                },
                ..kept("", 0o4755)
            },
            Kept {
                xattrs: xattrs(&[("user.empty", ""), ("security.selinux", "l\0")]),
                unread: true,
                file: File {
                    ino: 1,
                    born: Some((i64::MAX, 0)),
                    written: (i64::MIN, 0),
                },
                ..kept("d/e", 0o7)
            },
            Kept {
                unread: true,
                ..kept("f", 0o7777)
            },
        ];
        let bytes = b"bko-holt grub-meta 3 3\0\
            4755 1000 4294967294 18446744073709551615 -2.5 -1.999999999 757365722e61203d0a=00090aff\ta\tb\nc \xff\0\
            0007 0 0 1 9223372036854775807.0 -9223372036854775808.0 757365722e656d707479= 73656375726974792e73656c696e7578=6c00 ?\td/e\0\
            7777 0 0 0 - 0.0 ?\tf\0";
        (files, bytes.to_vec())
    }

    #[test]
    fn the_lists_bytes() {
        let (files, bytes) = a_list();
        assert_eq!(
            list_bytes(&files).escape_ascii().to_string(),
            bytes.escape_ascii().to_string()
        );
        assert_eq!(list_bytes(&[]), b"bko-holt grub-meta 3 0\0");
    }

    #[test]
    fn the_list_holds_any_name_and_refuses_what_it_isnt() {
        // autorewritten
        let (files, bytes) = a_list();
        assert_eq!(parse_list(&bytes), Some(files));
        assert_eq!(parse_list(b"bko-holt grub-meta 3 0\0"), Some(Vec::new()));
        // Cut anywhere, between two records too.
        for end in 0..bytes.len() {
            assert_eq!(parse_list(&bytes[..end]), None, "{end}");
        }
        for bad in [
            "x\0",
            "bko-holt grub-meta 2\0",
            "bko-holt grub-meta 2 0\0",
            "bko-holt grub-meta 3\0",
            "bko-holt grub-meta 3 \0",
            "bko-holt grub-meta 30\0",
            "bko-holt grub-meta 3 -1\0",
            // One more than it says, and one that isn't a record.
            "bko-holt grub-meta 3 0\x000644 0 0 7 - 1.0\tx\0",
            "bko-holt grub-meta 3 1\0x\0",
            "bko-holt grub-meta 3 0\0\0",
        ] {
            assert_eq!(parse_list(bad.as_bytes()), None, "{bad:?}");
        }
    }

    #[test]
    fn a_record_that_isnt_one_is_refused() {
        // autorewritten
        let good = Kept {
            uid: 1,
            gid: 2,
            file: File {
                ino: 7,
                born: Some((3, 4)),
                written: (5, 6),
            },
            ..kept("x", 0o644)
        };
        assert_eq!(parse_record(b"0644 1 2 7 3.4 5.6\tx"), Some(good));
        for bad in [
            // A path that could lead out of DIR, or none.
            "0644 0 0 7 - 1.0\t/etc/x",
            "0644 0 0 7 - 1.0\t../x",
            "0644 0 0 7 - 1.0\ta/../../x",
            "0644 0 0 7 - 1.0\t./x",
            "0644 0 0 7 - 1.0\t",
            "0644 0 0 7 - 1.0",
            // A word too few, or one that isn't what it has to be.
            "0644 0 0\tx",
            "0644 0 0 7 -\tx",
            "0644 0 0 7 - ?\tx",
            "?\tx",
            "\tx",
            "99 0 0 7 - 1.0\tx",
            "10000 0 0 7 - 1.0\tx",
            "0644 -1 0 7 - 1.0\tx",
            "0644 0 4294967296 7 - 1.0\tx",
            "0644 0 0 x - 1.0\tx",
            "0644 0 0 7 1 1.0\tx",
            "0644 0 0 7 1.x 1.0\tx",
            "0644 0 0 7 - -\tx",
            "0644 0 0 7 - x.0\tx",
            // An attribute that isn't NAME=VALUE in hex, or whose name isn't
            // text.
            "0644 0 0 7 - 1.0 75\tx",
            "0644 0 0 7 - 1.0 zz=\tx",
            "0644 0 0 7 - 1.0 75=7\tx",
            "0644 0 0 7 - 1.0 ff=\tx",
            "0644 0 0 7 - 1.0 \tx",
            "0644 0 0 7 - 1.0 ? ?\tx",
            "0644 0 0 7 - 1.0 ? 75=\tx",
        ] {
            assert_eq!(parse_record(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(parse_record(b"0644 0 0 7 - 1.0 \xff\tx"), None);
    }

    // ----- Which files a run again lists

    #[test]
    fn grubs_directory_is_found_as_a_chroot_would() {
        // autorewritten
        let tmp = TempDir::new("grub-meta-dir");
        let t = tmp.path().to_str().unwrap();
        put(&tmp.path().join("real/f"), "", 0o644);
        fs::create_dir(tmp.path().join("boot")).unwrap();
        symlink("/real", tmp.path().join("boot/grub")).unwrap();
        symlink("loop", tmp.path().join("loop")).unwrap();
        let real = tmp.path().join("real");
        for (dir, want) in [
            ("/real", Ok(Some(real.clone()))),
            ("/boot/grub", Ok(Some(real))),
            ("/none", Ok(None)),
            ("/real/f", Ok(None)),
            ("/loop", Err(format!("{t}/loop: too many symlinks"))),
        ] {
            assert_eq!(grub_dir(t, dir), want, "{dir}");
        }
    }

    const DAY: i64 = 86_400;

    /// A file made on BORN and written on WRITTEN, both in seconds.
    fn file(ino: u64, born: Option<i64>, written: i64) -> File {
        File {
            ino,
            born: born.map(|b| (b, 7)),
            written: (written, 9),
        }
    }

    /// Which files of a run again GRUB's programs may have made: told from the
    /// file and the list's alone, so a clock set back or on since that run
    /// (by hand, or by NTP as the rescue system gets a network) says nothing.
    #[test]
    fn a_clock_set_between_two_runs_costs_no_file_its_mode() {
        // autorewritten
        let (day9, day10, day11) = (9 * DAY, 10 * DAY, 11 * DAY);
        // Written on day 1, restored on day 10.
        let was = file(5, Some(day10), DAY);
        for (what, now, anew) in [
            ("as it was", was, false),
            ("GRUB's, later", file(6, Some(day11), day11), true),
            (
                "GRUB's, the clock set back",
                file(6, Some(day9), day9),
                true,
            ),
            (
                "GRUB's, with the old inode's number",
                file(5, Some(day9), day9),
                true,
            ),
            (
                "GRUB's, made when the old one was",
                file(6, Some(day10), day10),
                true,
            ),
            (
                "GRUB's, written for a while",
                file(6, Some(day9), day9 + 60),
                true,
            ),
            (
                "GRUB's, where none says when it was made",
                file(5, None, day9),
                true,
            ),
            ("GRUB's, on FAT", file(6, Some(day9 + 2), day9), true),
            ("dated before that", file(6, Some(day9 + 3), day9), false),
            ("written into", file(5, Some(day10), day11), false),
            ("restored again", file(6, Some(day9), DAY), false),
            ("the same, with no birth time", file(6, None, DAY), false),
            (
                "restored of a later backup",
                file(6, Some(day11), 2 * DAY),
                false,
            ),
        ] {
            assert_eq!(made_anew(&now, Some(&was)), anew, "{what}");
        }
        // Without a birth time at either end an inode's number says nothing.
        assert!(made_anew(&file(5, None, day9), Some(&file(5, None, DAY))));
        // Written in the same second isn't written at the same time.
        let mut now = file(6, None, DAY);
        now.written.1 += 1;
        assert!(made_anew(&now, Some(&was)));
        // One the list hasn't got: GRUB's, or a later backup's, which nothing
        // but a birth time tells.
        assert!(made_anew(&file(6, Some(day9), day9), None));
        assert!(!made_anew(&file(6, Some(day9), 2 * DAY), None));
        assert!(made_anew(&file(6, None, 2 * DAY), None));
    }

    #[test]
    fn a_run_again_lists_the_old_where_grub_made_it_anew() {
        // autorewritten
        let source = file(5, Some(10 * DAY), DAY);
        let grubs = file(6, Some(11 * DAY), 11 * DAY);
        let other = file(7, Some(11 * DAY), 2 * DAY);
        let k = |f: &str, mode: u32, file: File| Kept {
            file,
            ..kept(f, mode)
        };
        let old = [
            k("taken away 2", 0o661, source),
            k("taken away 1", 0o662, source),
            k("made anew", 0o663, source),
            k("restored since", 0o664, source),
        ];
        let found = [
            k("restored since", 0o604, other),
            k("grub's own", 0o644, grubs),
            k("made anew", 0o644, grubs),
            k("added since", 0o605, other),
        ];
        let want = [&found[0], &old[2], &found[3], &old[1], &old[0]].map(Clone::clone);
        assert_eq!(merged(old.to_vec(), found.to_vec()), want);
    }

    // ----- `keep`

    /// The stage's commands run by hand, with no `kept.for`: an old list
    /// counts only where each file's birth time tells whose it is.
    #[test]
    fn by_hand_a_list_without_birth_times_doesnt_count() {
        // autorewritten
        let mx = Mx::new("by-hand");
        mx.keep();
        let mut files = mx.listed();
        mx.grub_install();
        let again = "the metadata of 6 files in /boot/grub kept, with an earlier run's list";
        let anew = "the metadata of 7 files in /boot/grub kept";
        let why = "whose it is can't be told, on a file system without birth times";
        let by_hand = |files: &[Kept]| {
            mx.write_list(files);
            let nobody = mx.tmp.path().join("no-kept.for");
            let (said, warned) = keep(&mx.list, &nobody, &mx.target, DIR, &mut Real).unwrap();
            (said, warned, mx.listed_mode(CORE))
        };
        let discarded = (anew.to_string(), vec![mx.discarded(why)], 0o644);
        for k in &mut files {
            k.file.born = Some((1, 0));
        }
        assert_eq!(by_hand(&files), (again.to_string(), vec![], 0o664));
        // One without is enough.
        files[3].file.born = None;
        assert_eq!(by_hand(&files), discarded);
        for k in &mut files {
            k.file.born = None;
        }
        assert_eq!(by_hand(&files), discarded);
        // In load's stage it is known whose it is.
        mx.write_list(&files);
        assert_eq!(mx.keep(), again);
        assert_eq!(mx.listed_mode(CORE), 0o664);
    }

    /// The warning of the list comes before those of the files, and a new
    /// list is made with both.
    #[test]
    fn a_damaged_list_is_discarded_and_said() {
        // autorewritten
        let mx = Mx::new("damaged");
        fs::write(&mx.list, "x").unwrap();
        // What a stopped run may have left under the new list's first name.
        let part = mx.tmp.path().join("grub-meta.new");
        put(&part, "a longer text than none", 0o644);
        let f = |name: &str| mx.at(name);
        let files = [("grubenv", S_IFREG | 0o664), ("grub.cfg", S_IFREG | 0o600)];
        let mut sys = Fake {
            files: files
                .map(|(n, mode)| (f(n), (stat(mode, 0, 0), Vec::new())))
                .into(),
            fails: vec![("lstat x86_64-efi", EIO)],
            ..Fake::default()
        };
        let (said, warned) = mx.keep_by(&mut sys).unwrap();
        assert_eq!(said, "the metadata of 2 files in /boot/grub kept");
        assert_eq!(
            warned,
            [
                mx.discarded("not a whole list of this bko-holt's"),
                format!("{}: {}", f("x86_64-efi").display(), os_error(EIO)),
            ]
        );
        assert_eq!(mx.listed().len(), 2);
        assert_eq!(mode(&mx.list), 0o600);
        assert!(!part.exists());
    }

    /// One that is there and can't be read, here a link to itself, is no
    /// missing one.
    #[test]
    fn a_list_that_cant_be_read_is_discarded_and_said() {
        let mx = Mx::bare("unread-list");
        symlink(&mx.list, &mx.list).unwrap();
        let why = fs::read(&mx.list).unwrap_err().to_string();
        let said = "the metadata of 0 files in /boot/grub kept".to_string();
        let want = Ok((said, vec![mx.discarded(&why)]));
        assert_eq!(mx.keep_by(&mut Fake::default()), want);
        assert_eq!(mx.listed(), []);
    }

    /// One that goes while it is read doesn't count, and nothing is said of
    /// it.  Here it is a FIFO, whose writer removes it before it writes.
    #[test]
    fn a_list_that_goes_while_it_is_read_doesnt_count() {
        // autorewritten
        use std::io::Write as _;
        let mx = Mx::bare("gone-list");
        put(&mx.at("f"), "", 0o644);
        let mut sys = fake_in(&mx.grub, stat(0o644, 0, 0), Vec::new());
        let made = std::process::Command::new("mkfifo")
            .arg(&mx.list)
            .status()
            .unwrap();
        assert!(made.success());
        // Each open of a FIFO waits for the other end's.  So both are in
        // threads that nothing joins: if one never comes, the test fails.
        let list = mx.list.clone();
        std::thread::spawn(move || {
            let mut fifo = fs::File::options().write(true).open(&list).unwrap();
            fs::remove_file(&list).unwrap();
            fifo.write_all(&list_bytes(&[kept("f", 0o600)])).unwrap();
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = mx.keep_by(&mut sys);
            let _ = tx.send((mx, r));
        });
        let (mx, r) = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("`keep` waited for the FIFO's writer");
        let said = "the metadata of 1 files in /boot/grub kept".to_string();
        assert_eq!(r, Ok((said, vec![])));
        assert_eq!(mx.listed_mode("f"), 0o644);
    }

    #[test]
    fn keep_fails_when_it_cant_write_its_list() {
        // autorewritten
        let mx = Mx::bare("unwritten");
        put(&mx.at("f"), "", 0o644);
        let mut sys = fake_in(&mx.grub, stat(0o644, 0, 0), Vec::new());
        let list = mx.tmp.path().join("none/grub-meta");
        let r = keep(&list, &mx.owner, &mx.target, DIR, &mut sys);
        let line = |list: &Path, errno: i32| format!("{}: {}", list.display(), os_error(errno));
        assert_eq!(r, Err(line(&list, ENOENT)));
        // Whole, but not under its name.
        fs::create_dir(&mx.list).unwrap();
        assert_eq!(mx.keep_by(&mut sys), Err(line(&mx.list, EISDIR)));
        let part = fs::read(mx.tmp.path().join("grub-meta.new")).unwrap();
        assert_eq!(parse_list(&part).unwrap().len(), 1);
    }

    /// Where GRUB's directory can't be told, the list stays as it is, at
    /// either end.
    #[test]
    fn a_loop_for_grubs_directory_leaves_the_list() {
        let mx = Mx::bare("loop");
        mx.write_list(&[kept("f", 0o644)]);
        let before = fs::read(&mx.list).unwrap();
        symlink("grub", &mx.grub).unwrap();
        let line = format!("{}: too many symlinks", mx.grub.display());
        assert_eq!(mx.keep_by(&mut Real), Err(line.clone()));
        assert_eq!(mx.back(), warned(&[line]));
        assert_eq!(fs::read(&mx.list).unwrap(), before);
    }

    /// No GRUB directory in the restored tree: an empty list, so a run
    /// again doesn't take grub-install's files for the source's.
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn no_directory_is_an_empty_list() {
        // autorewritten
        let mx = Mx::bare("none");
        assert_eq!(mx.keep(), "the metadata of 0 files in /boot/grub kept");
        mx.grub_install();
        assert_eq!(
            mx.keep(),
            "the metadata of 0 files in /boot/grub kept, with an earlier run's list"
        );
        assert_eq!(mx.listed(), []);
        assert_eq!(mx.back(), Report::default());
        assert!(!mx.list.exists());
    }

    // ----- `back`, one file

    #[test]
    fn owner_and_acl_come_back_and_failures_are_said() {
        // autorewritten
        let k = Kept {
            uid: 5,
            gid: 6,
            xattrs: xattrs(&[(ACL, "6"), ("user.same", "s"), ("user.other", "o")]),
            ..kept("f", 0o4664)
        };
        let now = xattrs(&[
            ("user.same", "s"),
            ("user.other", "n"),
            ("user.new", "n"),
            ("btrfs.compression", "zstd"),
        ]);
        let mut sys = fake(stat(0o4664, 3, 4), now.clone());
        let r = put_back(&k, &mut sys);
        // The mode was right till chown took its setuid off.
        assert_eq!(
            r,
            done(&format!(
                "owner 5:6 (was 3:4), {ACL}, user.other, user.new removed (it had none), mode 4664 (was 4664)"
            ))
        );
        // Each attribute is read just before its write, and the mode again
        // after all of them.
        assert_eq!(
            sys.log,
            [
                "lstat f",
                "chown f 5:6",
                "names f",
                "read f system.posix_acl_access",
                "set f system.posix_acl_access=6",
                "read f user.same",
                "read f user.other",
                "set f user.other=o",
                "remove f user.new",
                "lstat f again",
                "chmod f 4664",
            ]
        );
        // Again: nothing to do.
        sys.log.clear();
        let same = Report {
            same: 1,
            ..Report::default()
        };
        assert_eq!(put_back(&k, &mut sys), same);
        assert_eq!(sys.changes(), [""; 0]);
        // Each failure is a line, and the rest is still tried.
        let mut sys = fake(stat(0o4644, 3, 4), now);
        sys.fails = vec![
            ("chown f 5:6", EPERM),
            ("set f system.posix_acl_access=6", EPERM),
            ("remove f user.new", EPERM),
            ("chmod f 4664", EPERM),
        ];
        let r = put_back(&k, &mut sys);
        assert_eq!(
            r.warned,
            ["owner 5:6", ACL, "having no user.new", "mode 4664"]
                .map(|what| not_put_back(what, EPERM))
        );
        assert_eq!(r.done, done("user.other").done);
        assert_eq!(
            sys.changes(),
            [
                "chown f 5:6",
                "set f system.posix_acl_access=6",
                "set f user.other=o",
                "remove f user.new",
                "chmod f 4664",
            ]
        );
    }

    /// Either of the two that differs is a chown.
    #[test]
    fn owner_or_group_alone_comes_back() {
        // autorewritten
        for (uid, gid) in [(5, 0), (0, 6)] {
            let k = Kept {
                uid,
                gid,
                ..kept("f", 0o644)
            };
            let mut sys = fake(stat(0o644, 0, 0), Vec::new());
            let r = put_back(&k, &mut sys);
            assert_eq!(r, done(&format!("owner {uid}:{gid} (was 0:0)")));
        }
    }

    /// An ACL's mask is the mode's group bits, so the mode goes last, by what
    /// it is then.
    #[test]
    fn the_mode_comes_back_after_an_acl() {
        // autorewritten
        let k = Kept {
            xattrs: xattrs(&[(ACL, "4")]),
            ..kept("f", 0o664)
        };
        let mut sys = fake(stat(0o664, 0, 0), Vec::new());
        assert_eq!(
            put_back(&k, &mut sys),
            done(&format!("{ACL}, mode 0664 (was 0664)"))
        );
        assert_eq!(sys.changes().last(), Some(&"chmod f 664"));
        // What the ACL makes right isn't set again.
        let mut sys = fake(stat(0o604, 0, 0), Vec::new());
        let k = Kept { mode: 0o644, ..k };
        assert_eq!(put_back(&k, &mut sys), done(ACL));
    }

    #[test]
    fn a_mode_that_cant_be_set_or_read_again() {
        // autorewritten
        let k = kept("f", 0o664);
        let mut sys = fake(stat(0o644, 0, 0), Vec::new());
        sys.fails = vec![("chmod f 664", EPERM)];
        // With nothing put back it is counted with those that had it all.
        let want = Report {
            same: 1,
            ..warned(&[not_put_back("mode 0664", EPERM)])
        };
        assert_eq!(put_back(&k, &mut sys), want);
        // Not read again: it is as it was first.
        for (was, changes) in [(0o644, vec!["chmod f 664"]), (0o664, vec![])] {
            let mut sys = fake(stat(was, 0, 0), Vec::new());
            sys.fails = vec![("lstat f again", EIO)];
            let r = put_back(&k, &mut sys);
            assert_eq!(r.warned, [""; 0]);
            assert_eq!(sys.changes(), changes);
        }
    }

    /// With no list of the attributes none is touched, and the owner and the
    /// mode still come back.
    #[test]
    fn attributes_that_cant_be_listed_are_left() {
        // autorewritten
        let k = Kept {
            uid: 5,
            xattrs: xattrs(&[("user.x", "x")]),
            ..kept("f", 0o664)
        };
        let mut sys = fake(stat(0o644, 0, 0), xattrs(&[("user.new", "n")]));
        sys.fails = vec![("names f", EIO)];
        let r = put_back(&k, &mut sys);
        assert_eq!(sys.changes(), ["chown f 5:0", "chmod f 664"]);
        assert_eq!(r.warned, [not_put_back("its extended attributes", EIO)]);
    }

    /// One that can't be read now is set; one that couldn't be when the list
    /// was made may be the source's, so none is taken off.
    #[test]
    fn unread_attributes_are_set_but_never_removed() {
        // autorewritten
        let now = xattrs(&[("user.x", "x"), ("user.new", "n")]);
        let k = Kept {
            xattrs: xattrs(&[("user.x", "x")]),
            unread: true,
            ..kept("f", 0o644)
        };
        let mut sys = fake(stat(0o644, 0, 0), now);
        sys.fails = vec![("read f user.x", EIO)];
        assert_eq!(put_back(&k, &mut sys), done("user.x"));
        assert_eq!(sys.changes(), ["set f user.x=x"]);
    }

    /// A btrfs property comes back; one the file has from its directory
    /// stays, as does what a file system keeps for itself.
    #[test]
    fn only_what_a_restore_writes_is_removed() {
        // autorewritten
        let now = [
            ("btrfs.compression", "zstd"),
            ("system.data", "d"),
            ("trusted.t", "t"),
        ];
        let mut sys = fake(stat(0o644, 0, 0), xattrs(&now));
        put_back(&kept("f", 0o644), &mut sys);
        assert_eq!(sys.changes(), ["remove f trusted.t"]);
        let k = Kept {
            xattrs: xattrs(&[("btrfs.compression", "lzo")]),
            ..kept("f", 0o644)
        };
        let mut sys = fake(stat(0o644, 0, 0), xattrs(&now[..1]));
        assert_eq!(put_back(&k, &mut sys), done("btrfs.compression"));
        assert_eq!(sys.changes(), ["set f btrfs.compression=lzo"]);
    }

    /// The label the setfiles step gave a file stays, whether the restored
    /// one had another or none; the restored one goes on a file without.
    #[test]
    fn a_label_that_is_there_stays() {
        // autorewritten
        let old = || xattrs(&[("security.selinux", "old_t")]);
        let boot = || xattrs(&[("security.selinux", "boot_t")]);
        for (had, now, changes) in [
            (old(), boot(), vec![]),
            (Vec::new(), boot(), vec![]),
            (old(), Vec::new(), vec!["set f security.selinux=old_t"]),
        ] {
            let k = Kept {
                xattrs: had,
                ..kept("f", 0o644)
            };
            let mut sys = fake(stat(0o644, 0, 0), now);
            let r = put_back(&k, &mut sys);
            assert_eq!(sys.changes(), changes);
            assert_eq!(r.warned, [""; 0]);
        }
    }

    /// XFS's two names of one ACL: the second goes with the first, and comes
    /// with it.
    #[test]
    fn an_acl_under_two_names_goes_and_comes_once() {
        // autorewritten
        let pair = || PAIR.map(|n| (n.to_string(), b"4".to_vec())).to_vec();
        let xfs = |now: Xattrs| Fake {
            xfs: true,
            ..fake(stat(0o644, 0, 0), now)
        };
        let mut sys = xfs(pair());
        let r = put_back(&kept("f", 0o644), &mut sys);
        assert_eq!(r, done(&format!("{ACL} removed (it had none)")));
        assert_eq!(sys.files.values().next().unwrap().1, []);
        let mut sys = xfs(Vec::new());
        let k = Kept {
            xattrs: pair(),
            ..kept("f", 0o644)
        };
        assert_eq!(put_back(&k, &mut sys), done(ACL));
        assert_eq!(sys.files.values().next().unwrap().1, pair());
    }

    /// Below BASE each step on the way has to be a directory; BASE itself is
    /// known to be one, and isn't asked.
    #[test]
    fn what_isnt_the_restored_file_is_left() {
        // autorewritten
        let base = Path::new(BASE);
        let (dir, reg, link) = (S_IFDIR | 0o755, S_IFREG | 0o644, S_IFLNK | 0o777);
        for (what, d, e, f, left) in [
            ("as restored", dir, dir, reg, false),
            ("the file a link", dir, dir, link, true),
            ("the file a directory", dir, dir, dir, true),
            ("its directory a link", dir, link, reg, true),
            ("one further up a link", link, dir, reg, true),
            ("one further up a file", reg, dir, reg, true),
        ] {
            let mut sys = Fake {
                files: [("d", d), ("d/e", e), ("d/e/f", f)]
                    .map(|(p, mode)| (base.join(p), (stat(mode, 0, 0), Vec::new())))
                    .into(),
                ..Fake::default()
            };
            let r = put_back(&kept("d/e/f", 0o664), &mut sys);
            if left {
                let want = warned(&[another_kind(&base.join("d/e/f"))]);
                assert_eq!(r, want, "{what}");
                assert_eq!(sys.changes(), [""; 0], "{what}");
            } else {
                assert_eq!(sys.changes(), ["chmod f 664"], "{what}");
                assert_eq!(sys.log[..3], ["lstat f", "lstat e", "lstat d"]);
            }
        }
    }

    #[test]
    fn a_file_that_is_gone_is_counted_and_another_failure_said() {
        let mut sys = fake(stat(0o644, 0, 0), Vec::new());
        assert_eq!(put_back(&kept("g", 0o644), &mut sys), gone(1));
        sys.fails = vec![("lstat f", EIO)];
        let failed = warned(&[format!("{BASE}/f: {}", os_error(EIO))]);
        assert_eq!(put_back(&kept("f", 0o664), &mut sys), failed);
        assert_eq!(sys.changes(), [""; 0]);
    }

    // ----- `keep` and `back` together

    #[test]
    fn grub_installs_new_files_get_the_restored_modes() {
        // autorewritten
        let mx = Mx::new("mx");
        assert_eq!(mx.keep(), "the metadata of 6 files in /boot/grub kept");
        assert_eq!(mode(&mx.list), 0o600);
        mx.grub_install();
        // An older grub-mkconfig's grub.cfg, renamed over the old one.
        mx.make("grub.cfg", 0o444);
        let meta = |f: &str| fs::metadata(mx.at(f)).unwrap();
        let touched = |f: &str| (meta(f).ino(), meta(f).ctime(), meta(f).ctime_nsec());
        let written = |f: &str| (meta(f).ino(), meta(f).mtime(), meta(f).mtime_nsec());
        let right = [NORMAL, NEW, "grubenv"];
        let (right_before, core_before) = (right.map(touched), written(CORE));
        let line = |f: &str, what: &str| format!("{}: {what}", mx.at(f).display());
        let want = Report {
            done: vec![
                line("grub.cfg", "mode 0600 (was 0444)"),
                line(REMADE[0], "mode 0664 (was 0644)"),
                line(REMADE[1], "mode 0664 (was 0644)"),
                line(REMADE[2], "mode 0664 (was 0644)"),
            ],
            same: 2,
            ..Report::default()
        };
        assert_eq!(mx.back(), want);
        for f in REMADE {
            assert_eq!(mx.mode(f), 0o664, "{f}");
        }
        assert_eq!(mx.mode("grub.cfg"), 0o600);
        // grub-install's content and times stay.
        assert_eq!(fs::read(mx.at(CORE)).unwrap(), b"load");
        assert_eq!(written(CORE), core_before);
        // Not in the backup: grub-install's mode; already right: not touched.
        assert_eq!(mx.mode(NEW), 0o644);
        assert_eq!(right.map(touched), right_before);
        // All put back.
        assert!(!mx.list.exists());
    }

    /// A boot stage stopped at each point, and run again: the restored
    /// modes come back.
    #[test]
    fn a_stopped_boot_stage_run_again_has_the_restored_modes() {
        // autorewritten
        for stopped in [
            "before grub-install",
            "in grub-install",
            "after grub-install",
            "in back",
            "after back",
        ] {
            let mx = Mx::new("again");
            mx.keep();
            if stopped != "before grub-install" {
                mx.grub_install();
            }
            match stopped {
                "in grub-install" => fs::remove_file(mx.at(REMADE[2])).unwrap(),
                "in back" => set_mode(&mx.at(CORE), 0o664),
                "after back" => _ = mx.back(),
                _ => {}
            }
            assert_eq!(mx.list.exists(), stopped != "after back", "{stopped}");
            // Run again, and stopped again after grub-install; then to its end.
            for _ in 0..2 {
                mx.keep();
                mx.grub_install();
            }
            let r = mx.back();
            assert_eq!(r.warned, [""; 0], "{stopped}");
            for f in REMADE {
                assert_eq!(mx.mode(f), 0o664, "{stopped}: {f}");
            }
            assert_eq!(mx.mode("grub.cfg"), 0o600, "{stopped}");
            assert!(!mx.list.exists(), "{stopped}");
        }
    }

    /// The same layout's tree on the same targets, restored anew by hand (no
    /// stage of load's ran) after a boot stage that stopped: the files have
    /// what the last restore gave them, not what the first did.
    #[test]
    fn a_tree_restored_anew_by_hand_has_its_own_modes() {
        // autorewritten
        let mx = Mx::new("anew");
        mx.keep();
        mx.grub_install();
        mx.make("grub.cfg", 0o444);
        let mut restored = vec![("grub.cfg", BACKED_UP, 0o644)];
        // Of a later backup, which had one more: only a birth time tells
        // these from GRUB's.
        if has_birth_times(&mx.owner) {
            let later = (BACKED_UP.0 + 1000, 0);
            restored.extend([(CORE, later, 0o640), ("added.cfg", later, 0o604)]);
        }
        for (f, written, mode) in &restored {
            mx.restore(f, *written, *mode);
        }
        mx.keep();
        mx.grub_install();
        for (f, _, _) in &restored {
            mx.make(f, 0o666);
        }
        assert_eq!(mx.back().warned, [""; 0]);
        for (f, _, mode) in &restored {
            assert_eq!(mx.mode(f), *mode, "{f}");
        }
        // Not restored again: the first restore's.
        assert_eq!(mx.mode(REMADE[2]), 0o664);
    }

    /// DIR behind an absolute link is the target's; a link below it isn't
    /// followed, at either end; and what is gone is only counted.
    #[test]
    fn links_never_lead_out_of_the_tree() {
        // autorewritten
        let mx = Mx::new("links");
        let out = mx.tmp.path().join("outside");
        for f in ["core.efi", "f"] {
            put(&out.join(f), "host", 0o600);
        }
        let real = mx.tmp.path().join("t/real-grub");
        fs::rename(&mx.grub, &real).unwrap();
        symlink("/real-grub", &mx.grub).unwrap();
        symlink(out.join("f"), real.join("env")).unwrap();
        symlink(&out, real.join("dir")).unwrap();
        assert_eq!(mx.keep(), "the metadata of 6 files in /boot/grub kept");
        // A file, then a directory, that became a link since.
        fs::remove_file(real.join("grubenv")).unwrap();
        symlink(out.join("f"), real.join("grubenv")).unwrap();
        fs::remove_file(real.join("grub.cfg")).unwrap();
        fs::remove_dir_all(real.join("x86_64-efi")).unwrap();
        symlink(&out, real.join("x86_64-efi")).unwrap();
        let want = Report {
            // grub.cfg, and grub.efi, load.cfg and normal.mod, not in OUT.
            gone: 4,
            ..warned(&["grubenv", CORE].map(|f| another_kind(&real.join(f))))
        };
        assert_eq!(mx.back(), want);
        for f in ["core.efi", "f"] {
            assert_eq!(mode(&out.join(f)), 0o600, "{f}");
        }
        // With a warning the list stays, for a run again.
        assert!(mx.list.exists());
    }

    /// With the whole directory gone each file is, and the list goes too.
    #[test]
    fn a_directory_that_is_gone_is_all_its_files() {
        let mx = Mx::bare("gone");
        mx.write_list(&a_list().0);
        assert_eq!(mx.back(), gone(3));
        assert!(!mx.list.exists());
    }

    /// A damaged or missing list says so and changes nothing.
    #[test]
    fn without_its_list_back_changes_nothing() {
        // autorewritten
        let mx = Mx::new("bad");
        mx.grub_install();
        for (bytes, why) in [
            (None, os_error(ENOENT)),
            (Some("x"), "not a whole list of grub-meta's".to_string()),
        ] {
            if let Some(b) = bytes {
                fs::write(&mx.list, b).unwrap();
            }
            let line = format!(
                "{}: {why}: the metadata of the files in /boot/grub that this stage made anew is NOT put back",
                mx.list.display()
            );
            assert_eq!(mx.back(), warned(&[line]));
            assert_eq!(mx.mode(CORE), 0o644);
            assert_eq!(mx.list.exists(), bytes.is_some());
        }
    }

    #[test]
    fn a_list_that_cant_be_removed_is_said() {
        // autorewritten
        let mx = Mx::new("unremoved");
        mx.write_list(&[kept("grubenv", 0o664)]);
        // Another took it away before `back` does.
        let mut sys = Fake {
            removes: Some(mx.list.clone()),
            ..Fake::default()
        };
        let line = format!("{}: {}: not removed", mx.list.display(), os_error(ENOENT));
        let want = Report {
            gone: 1,
            ..warned(&[line])
        };
        assert_eq!(back(&mx.list, &mx.target, DIR, &mut sys), want);
    }

    /// An attribute that can't be read is a warning; the file's mode and its
    /// other attributes still come back, and none is taken off it.
    #[test]
    fn an_unreadable_attribute_doesnt_lose_the_mode() {
        // autorewritten
        for (fails, what, changes) in [
            (
                "read f user.bad",
                "user.bad",
                vec!["set f user.a=a", "chmod f 664"],
            ),
            ("names f", "its extended attributes", vec!["chmod f 664"]),
        ] {
            let mx = Mx::bare("unread");
            let f = mx.at("f");
            put(&f, "", 0o600);
            let source = xattrs(&[("user.a", "a"), ("user.bad", "b")]);
            let mut sys = fake_in(&mx.grub, stat(0o664, 0, 0), source);
            sys.fails = vec![(fails, EIO)];
            let said = "the metadata of 1 files in /boot/grub kept".to_string();
            let want = Ok((said, vec![unread_line(&f, what)]));
            assert_eq!(mx.keep_by(&mut sys), want);
            // Made anew.
            let mut sys = fake_in(&mx.grub, stat(0o644, 0, 0), xattrs(&[("user.new", "n")]));
            let r = back(&mx.list, &mx.target, DIR, &mut sys);
            assert_eq!(r.warned, [""; 0]);
            assert_eq!(sys.changes(), changes);
        }
    }

    /// An ACL and a user attribute, through the kernel (skipped, and said,
    /// where the test's file system has none).
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn an_acl_and_an_attribute_come_back_for_real() {
        // autorewritten
        let mx = Mx::new("acl");
        let core = mx.at(CORE);
        // u::rw- u:12345:r-- g::r-- m::rw- o::r--, as the kernel has it.
        let mut acl = vec![2, 0, 0, 0];
        for (tag, perm, id) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, 12345),
            (4, 4, u32::MAX),
            (16, 6, u32::MAX),
            (32, 4, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        let want = [(ACL, acl), ("user.bko", b"x\0y".to_vec())];
        for (n, v) in &want {
            if let Err(e) = Real.set_xattr(&core, n, v) {
                eprintln!("skipped: {n}: {e}");
                return;
            }
        }
        assert_eq!(mode(&core), 0o664);
        mx.keep();
        mx.grub_install();
        Real.set_xattr(&core, "user.new", b"n").unwrap();
        assert_eq!(mx.back().warned, [""; 0]);
        let (mut now, unread) = xattrs_of(&core, &mut Real, &mut Vec::new());
        now.retain(|(n, _)| n != "security.selinux");
        now.sort();
        let want = want.map(|(n, v)| (n.to_string(), v)).to_vec();
        assert_eq!((now, unread), (want, false));
        assert_eq!(mode(&core), 0o664);
    }

    /// A group through the kernel, which takes setuid off as it is put back
    /// (skipped, and said, where the test's user may give a file to no other).
    #[test]
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    fn a_group_and_setuid_come_back_for_real() {
        // autorewritten
        let mx = Mx::new("group");
        let core = mx.at(CORE);
        let (uid, gid) = {
            let m = fs::metadata(&core).unwrap();
            (m.uid(), m.gid())
        };
        // One of the user's; root may take any.
        let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
        let groups = status.lines().find_map(|l| l.strip_prefix("Groups:"));
        let other = groups
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|g| g.parse().ok())
            .chain([gid + 1])
            .find(|g| *g != gid && std::os::unix::fs::chown(&core, None, Some(*g)).is_ok());
        let Some(other) = other else {
            eprintln!("skipped: no second group");
            return;
        };
        set_mode(&core, 0o4755);
        mx.keep();
        mx.make(CORE, 0o4755);
        let line = format!(
            "{}: owner {uid}:{other} (was {uid}:{gid}), mode 4755 (was 4755)",
            core.display()
        );
        assert_eq!(mx.back().done, [line]);
        assert_eq!(fs::metadata(&core).unwrap().gid(), other);
        assert_eq!(mode(&core), 0o4755);
    }

    // ----- The command, and the boot stage's steps

    /// load/kept.rs has the same path among the files it removes.
    #[test]
    fn the_list_is_in_the_run_directory() {
        assert_eq!(list_path(), "/run/bko-holt/grub-meta");
    }

    /// Exit status 2, and the usage on stderr: read from this test run again
    /// as a process of its own.
    #[test]
    fn bad_arguments_get_the_usage() {
        // autorewritten
        const CHILD: &str = "BKO_HOLT_TEST_GRUB_META_USAGE";
        let bad: [&[&str]; 8] = [
            &[],
            &["keep"],
            &["keep", "/none"],
            &["back", "/none"],
            &["keep", "/none", DIR, "more"],
            &["back", "/none", DIR, "more"],
            &["Keep", "/none", DIR],
            &["", "/none", DIR],
        ];
        if std::env::var_os(CHILD).is_some() {
            for args in bad {
                let args: Vec<String> = args.iter().map(ToString::to_string).collect();
                assert_eq!(main(&args), 2, "{args:?}");
            }
            return;
        }
        let (_, module) = module_path!().split_once("::").unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg(format!("{module}::bad_arguments_get_the_usage"))
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let usage = "usage: bko-holt grub-meta keep|back TARGET DIR\n";
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            usage.repeat(bad.len())
        );
    }

    use crate::load::commands::Cmd;

    const PROGRAMS: [&str; 5] = [
        "grub-install",
        "grub2-install",
        "update-grub",
        "grub-mkconfig",
        "grub2-mkconfig",
    ];

    /// STEPS with `around` of BASE's DIR from AT on.
    fn with_grub_meta(at: usize, steps: &[Cmd]) -> Vec<Cmd> {
        let mut out = steps.to_vec();
        around("/boot/grub2", "/mnt/t", at, &mut out);
        out
    }

    #[test]
    fn the_stage_keeps_and_puts_back_around_grubs_programs() {
        // autorewritten
        let exe = std::env::current_exe().unwrap();
        let step = |what: &str, why: &str| {
            let exe = exe.to_str().unwrap();
            Cmd::new(&[exe, "grub-meta", what, "/mnt/t", "/boot/grub2"])
                .warns()
                .why(why)
        };
        let keep = step(
            "keep",
            "/boot/grub2: each restored file's mode, owner and extended attributes, kept (those a run of this stage that stopped kept stay)",
        );
        let back = step(
            "back",
            "/boot/grub2: the files GRUB's programs made anew get back the mode, owner, ACLs and other extended attributes they were restored with (a SELinux label only where a file has none)",
        );
        let (first, last) = (Cmd::new(&["mount", "x"]), Cmd::new(&["umount", "x"]));
        for program in PROGRAMS {
            let path = format!("/usr/sbin/{program}");
            let script = format!("cd / && {program} -o x");
            for writer in [
                Cmd::new(&["chroot", "/mnt/t", program, "/dev/sda"]),
                Cmd::new(&["chroot", "/mnt/t", &path]),
                Cmd::new(&["sh", "-c", &script]),
            ] {
                let steps = [first.clone(), writer, last.clone()];
                let want = |at: usize| {
                    let mut want = steps.to_vec();
                    want.insert(at, keep.clone());
                    want.push(back.clone());
                    want
                };
                assert_eq!(with_grub_meta(0, &steps), want(0));
                assert_eq!(with_grub_meta(1, &steps), want(1));
                // Run before AT, it is none of these steps' business.
                assert_eq!(with_grub_meta(2, &steps), steps);
            }
        }
    }

    #[test]
    fn only_steps_that_write_in_grubs_directory_get_them() {
        // autorewritten
        // A part of a program's name is another's.
        let parts = PROGRAMS.map(|p| Cmd::new(&[&p[1..], &p[..p.len() - 1]]));
        let others = [
            Cmd::new(&["grub-editenv", "x"]),
            Cmd::new(&["cp", "x", "/boot/grub2/grub.cfg"]),
        ];
        let steps = [parts.as_slice(), &others].concat();
        assert_eq!(with_grub_meta(0, &steps), steps);
        assert_eq!(with_grub_meta(steps.len(), &steps), steps);
        assert_eq!(with_grub_meta(0, &[]), []);
    }
}
