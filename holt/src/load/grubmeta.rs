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

/// The list an earlier run left at LIST, None when there is none; Err: why
/// the one that is there doesn't count.  With no OWNER (`kept.for`) the
/// stage's commands are run by hand, and nothing says whose an old list is:
/// it counts where the files themselves tell, all with a birth time.
fn earlier_list(list: &Path, owner: &Path) -> Result<Option<Vec<Kept>>, String> {
    // autorewritten
    let bytes = match std::fs::read(list) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let files = parse_list(&bytes).ok_or("not a whole list of this bko-holt's")?;
    if owner.exists() || files.iter().all(|k| k.file.born.is_some()) {
        Ok(Some(files))
    } else {
        Err("whose it is can't be told, on a file system without birth times".to_string())
    }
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
    use std::os::unix::fs::PermissionsExt;

    fn put(p: &Path, content: &str, mode: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(p);
        std::fs::write(p, content).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    /// P as an archiver restores it: with the source's mtime.
    fn restore(p: &Path, mode: u32) {
        put(p, "source", mode);
        let f = std::fs::File::options().write(true).open(p);
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(86400);
        // By the owner, whatever MODE is.
        f.unwrap().set_modified(then).unwrap();
    }

    /// A restored MX's /boot/grub (docs/design/mx.md) in TMP/t, and the
    /// list's path.
    fn mx(tmp: &TempDir) -> (String, PathBuf, PathBuf) {
        let t = tmp.path().join("t");
        let g = t.join("boot/grub");
        for f in ["core.efi", "grub.efi", "load.cfg"] {
            restore(&g.join("x86_64-efi").join(f), 0o664);
        }
        restore(&g.join("x86_64-efi/normal.mod"), 0o644);
        restore(&g.join("grubenv"), 0o664);
        restore(&g.join("grub.cfg"), 0o600);
        (
            t.to_string_lossy().into_owned(),
            g,
            tmp.path().join("grub-meta"),
        )
    }

    /// What grub-install under umask 022 leaves: new files, 0644.
    fn grub_install(g: &Path) {
        for f in ["core.efi", "grub.efi", "load.cfg", "normal.mod", "new.mod"] {
            put(&g.join("x86_64-efi").join(f), "load", 0o644);
        }
    }

    #[test]
    fn grub_installs_new_files_get_the_restored_modes() {
        let tmp = TempDir::new("grub-meta-mx");
        let (t, g, list) = mx(&tmp);
        let (said, warned) = keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        assert_eq!(said, "the metadata of 6 files in /boot/grub kept");
        assert!(warned.is_empty(), "{warned:?}");
        assert_eq!(mode(&list), 0o600);
        grub_install(&g);
        // An older grub-mkconfig's grub.cfg, renamed over the old one.
        put(&g.join("grub.cfg"), "load", 0o444);
        let efi = g.join("x86_64-efi");
        let before = std::fs::metadata(efi.join("core.efi")).unwrap();
        let untouched = |f: &str| {
            let m = std::fs::metadata(g.join(f)).unwrap();
            (m.ino(), m.ctime(), m.ctime_nsec())
        };
        let right = ["x86_64-efi/normal.mod", "x86_64-efi/new.mod", "grubenv"];
        let was = right.map(untouched);
        let r = back(&list, &t, "/boot/grub", &mut Real);
        assert!(r.warned.is_empty(), "{r:?}");
        assert_eq!((r.done.len(), r.same, r.gone), (4, 2, 0), "{r:?}");
        assert!(
            r.done
                .iter()
                .any(|l| l.ends_with("load.cfg: mode 0664 (was 0644)")),
            "{r:?}"
        );
        for f in ["core.efi", "grub.efi", "load.cfg"] {
            assert_eq!(mode(&efi.join(f)), 0o664, "{f}");
        }
        assert_eq!(mode(&g.join("grub.cfg")), 0o600);
        // grub-install's content and times stay.
        let after = std::fs::metadata(efi.join("core.efi")).unwrap();
        assert_eq!(
            std::fs::read_to_string(efi.join("core.efi")).unwrap(),
            "load"
        );
        assert_eq!(
            (after.mtime(), after.mtime_nsec(), after.ino()),
            (before.mtime(), before.mtime_nsec(), before.ino())
        );
        // Not in the backup: grub-install's mode; already right: not touched.
        assert_eq!(mode(&efi.join("new.mod")), 0o644);
        assert_eq!(right.map(untouched), was);
        // All put back.
        assert!(!list.exists());
    }

    /// A boot stage stopped at each point, and run again: the restored
    /// modes come back.
    #[test]
    fn a_stopped_boot_stage_run_again_has_the_restored_modes() {
        let tmp = TempDir::new("grub-meta-again");
        for stopped in [
            "before grub-install",
            "in grub-install",
            "after grub-install",
            "in back",
            "after back",
        ] {
            let (t, g, list) = mx(&tmp);
            let efi = g.join("x86_64-efi");
            keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
            if stopped != "before grub-install" {
                grub_install(&g);
            }
            match stopped {
                "in grub-install" => std::fs::remove_file(efi.join("load.cfg")).unwrap(),
                "in back" => std::fs::set_permissions(
                    efi.join("core.efi"),
                    std::fs::Permissions::from_mode(0o664),
                )
                .unwrap(),
                "after back" => _ = back(&list, &t, "/boot/grub", &mut Real),
                _ => {}
            }
            assert_eq!(list.exists(), stopped != "after back", "{stopped}");
            // Run again, and stopped again after grub-install; then to its end.
            for _ in 0..2 {
                let (_, warned) = keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
                assert!(warned.is_empty(), "{stopped}: {warned:?}");
                grub_install(&g);
            }
            let r = back(&list, &t, "/boot/grub", &mut Real);
            assert!(r.warned.is_empty(), "{stopped}: {r:?}");
            for f in ["core.efi", "grub.efi", "load.cfg"] {
                assert_eq!(mode(&efi.join(f)), 0o664, "{stopped}: {f}");
            }
            assert_eq!(mode(&g.join("grub.cfg")), 0o600, "{stopped}");
            assert!(!list.exists(), "{stopped}");
        }
    }

    /// The same layout's tree on the same targets, restored anew by hand (no
    /// stage of load's ran) after a boot stage that stopped: the files have
    /// what the last restore gave them, not what the first did.
    #[test]
    fn a_tree_restored_anew_by_hand_has_its_own_modes() {
        let tmp = TempDir::new("grub-meta-anew");
        let (t, g, list) = mx(&tmp);
        keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        put(&g.join("grub.cfg"), "load", 0o444);
        let core = g.join("x86_64-efi/core.efi");
        restore(&g.join("grub.cfg"), 0o644);
        restore(&core, 0o640);
        restore(&g.join("added.cfg"), 0o604);
        keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        put(&g.join("added.cfg"), "load", 0o644);
        let r = back(&list, &t, "/boot/grub", &mut Real);
        assert!(r.warned.is_empty(), "{r:?}");
        assert_eq!(mode(&g.join("grub.cfg")), 0o644);
        assert_eq!(mode(&core), 0o640);
        assert_eq!(mode(&g.join("added.cfg")), 0o604);
        // Not restored again: the first restore's.
        assert_eq!(mode(&g.join("x86_64-efi/load.cfg")), 0o664);
    }

    /// The stage's commands run by hand, with no `kept.for`: an old list
    /// counts only where each file's birth time tells whose it is.
    #[test]
    fn by_hand_a_list_without_birth_times_doesnt_count() {
        let tmp = TempDir::new("grub-meta-by-hand");
        let (t, g, list) = mx(&tmp);
        let none = tmp.path().join("no-kept.for");
        keep(&list, &none, &t, "/boot/grub", &mut Real).unwrap();
        let mut l = parse_list(&std::fs::read(&list).unwrap()).unwrap();
        for k in &mut l {
            k.file.born = None;
        }
        std::fs::write(&list, list_bytes(&l)).unwrap();
        grub_install(&g);
        let (_, warned) = keep(&list, &none, &t, "/boot/grub", &mut Real).unwrap();
        assert!(
            warned.len() == 1 && warned[0].contains("can't be told"),
            "{warned:?}"
        );
        std::fs::write(&list, list_bytes(&l)).unwrap();
        let (_, warned) = keep(&list, tmp.path(), &t, "/boot/grub", &mut Real).unwrap();
        assert!(warned.is_empty(), "{warned:?}");
    }

    /// Which files of a run again GRUB's programs may have made: told from the
    /// file and the list's alone, so a clock set back or on since that run
    /// (by hand, or by NTP as the rescue system gets a network) says nothing.
    #[test]
    fn a_clock_set_between_two_runs_costs_no_file_its_mode() {
        let day = 86_400;
        let f = |ino: u64, born: Option<i64>, written: i64| File {
            ino,
            born: born.map(|b| (b, 7)),
            written: (written, 9),
        };
        // Written on day 1, restored on day 10.
        let was = f(5, Some(10 * day), day);
        for (what, now, anew) in [
            ("as it was", was, false),
            ("GRUB's, later", f(6, Some(11 * day), 11 * day), true),
            (
                "GRUB's, the clock set back",
                f(6, Some(9 * day), 9 * day),
                true,
            ),
            (
                "GRUB's, with the old inode's number",
                f(5, Some(9 * day), 9 * day),
                true,
            ),
            (
                "GRUB's, written for a while",
                f(6, Some(9 * day), 9 * day + 60),
                true,
            ),
            (
                "GRUB's, where none says when it was made",
                f(5, None, 9 * day),
                true,
            ),
            ("GRUB's, on FAT", f(6, Some(9 * day + 1), 9 * day), true),
            ("written into", f(5, Some(10 * day), 9 * day), false),
            ("restored again", f(6, Some(9 * day), day), false),
            (
                "restored of a later backup",
                f(6, Some(11 * day), 2 * day),
                false,
            ),
        ] {
            assert_eq!(made_anew(&now, Some(&was)), anew, "{what}");
        }
        // One the list hasn't got: GRUB's, or a later backup's.
        assert!(made_anew(&f(6, Some(9 * day), 9 * day), None));
        assert!(!made_anew(&f(6, Some(9 * day), 2 * day), None));
        // The list has the restored mode for the one, and what the other has.
        let k = |mode: u32, file: File| Kept {
            path: "f".into(),
            mode,
            uid: 0,
            gid: 0,
            xattrs: Vec::new(),
            unread: false,
            file,
        };
        for (now, mode) in [
            (f(6, Some(9 * day), 9 * day), 0o664),
            (f(6, Some(9 * day), 2 * day), 0o644),
        ] {
            let l = merged(vec![k(0o664, was)], vec![k(0o644, now)]);
            assert_eq!((l.len(), l[0].mode), (1, mode));
        }
    }

    /// When a file was made is known here (skipped, and said, where the
    /// test's file system doesn't have it), as std's glibc has it.
    #[test]
    fn born_is_the_files_birth_time() {
        let tmp = TempDir::new("grub-meta-born");
        let p = tmp.path().join("f");
        restore(&p, 0o644);
        let Ok(want) = std::fs::metadata(&p).unwrap().created() else {
            eprintln!("skipped: no birth time");
            return;
        };
        let want = want.duration_since(std::time::UNIX_EPOCH).unwrap();
        let (s, n) = rootmeta::born(&p).unwrap();
        assert_eq!(
            (s.unsigned_abs(), n),
            (want.as_secs(), want.subsec_nanos().into())
        );
        assert!(!made_anew(&file_of(&p), None));
        put(&p, "", 0o644);
        assert!(made_anew(&file_of(&p), None));
    }

    /// No GRUB directory in the restored tree: an empty list, so a run
    /// again doesn't take grub-install's files for the source's.
    #[test]
    fn no_directory_is_an_empty_list() {
        let tmp = TempDir::new("grub-meta-none");
        let t = tmp.path().join("t");
        std::fs::create_dir_all(t.join("boot")).unwrap();
        let (ts, list) = (t.to_string_lossy().into_owned(), tmp.path().join("l"));
        keep(&list, &list, &ts, "/boot/grub", &mut Real).unwrap();
        grub_install(&t.join("boot/grub"));
        keep(&list, &list, &ts, "/boot/grub", &mut Real).unwrap();
        let l = parse_list(&std::fs::read(&list).unwrap()).unwrap();
        assert_eq!(l, Vec::new());
        let r = back(&list, &ts, "/boot/grub", &mut Real);
        assert_eq!(r, Report::default());
    }

    /// DIR behind an absolute link is the target's; a link below it isn't
    /// followed, at either end; and what is gone is only counted.
    #[test]
    fn links_never_lead_out_of_the_tree() {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new("grub-meta-links");
        let (t, g, list) = mx(&tmp);
        let out = tmp.path().join("outside");
        put(&out.join("core.efi"), "host", 0o600);
        put(&out.join("f"), "host", 0o600);
        std::fs::rename(&g, Path::new(&t).join("real-grub")).unwrap();
        symlink("/real-grub", &g).unwrap();
        symlink(out.join("f"), g.with_file_name("x")).unwrap();
        let g = Path::new(&t).join("real-grub");
        symlink(out.join("f"), g.join("env")).unwrap();
        symlink(&out, g.join("dir")).unwrap();
        let (said, _) = keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        assert_eq!(said, "the metadata of 6 files in /boot/grub kept");
        // A file, then a directory, that became a link since.
        std::fs::remove_file(g.join("grubenv")).unwrap();
        symlink(out.join("f"), g.join("grubenv")).unwrap();
        std::fs::remove_file(g.join("grub.cfg")).unwrap();
        std::fs::remove_dir_all(g.join("x86_64-efi")).unwrap();
        symlink(&out, g.join("x86_64-efi")).unwrap();
        let r = back(&list, &t, "/boot/grub", &mut Real);
        assert_eq!((r.done.len(), r.same), (0, 0), "{r:?}");
        // grub.cfg, and grub.efi, load.cfg and normal.mod, not in OUT.
        assert_eq!(r.gone, 4, "{r:?}");
        assert_eq!(r.warned.len(), 2, "{r:?}");
        assert_eq!(
            (mode(&out.join("f")), mode(&out.join("core.efi"))),
            (0o600, 0o600)
        );
    }

    #[test]
    fn the_list_holds_any_name_and_refuses_what_it_isnt() {
        let k = |path: &[u8], xattrs: Xattrs| Kept {
            path: PathBuf::from(OsStr::from_bytes(path)),
            mode: 0o4755,
            uid: 1000,
            gid: 4_294_967_294,
            unread: xattrs.is_empty(),
            file: File {
                ino: u64::MAX,
                born: (!xattrs.is_empty()).then_some((-2, 5)),
                written: (-1, 999_999_999),
            },
            xattrs,
        };
        let files = vec![
            k(
                b"a\tb\nc \xff",
                vec![("user.a =\n".into(), vec![0, 9, 10, 255])],
            ),
            k(
                b"d/e",
                vec![
                    ("user.empty".into(), Vec::new()),
                    ("security.selinux".into(), b"l\0".to_vec()),
                ],
            ),
            k(b"f", Vec::new()),
        ];
        let b = list_bytes(&files);
        assert_eq!(parse_list(&b), Some(files));
        // Cut short, and not one.
        assert_eq!(parse_list(&b[..b.len() - 2]), None);
        // And cut between two records.
        for (i, _) in b
            .iter()
            .enumerate()
            .filter(|(i, c)| **c == 0 && i + 1 < b.len())
        {
            assert_eq!(parse_list(&b[..=i]), None, "{i}");
        }
        for bad in [
            "",
            "x\0",
            "bko-holt grub-meta 2\0",
            "bko-holt grub-meta 3\0",
        ] {
            assert_eq!(parse_list(bad.as_bytes()), None, "{bad:?}");
        }
        for bad in [
            "0644 0 0 7 - 1.0\t/etc/x",
            "0644 0 0 7 - 1.0\t../x",
            "0644 0 0 7 - 1.0\t",
            "0644 0 0\tx",
            "0644 0 0 7 1 1.0\tx",
            "99 0 0 7 - 1.0\tx",
            "0644 0 0 7 - 1.0 zz=\tx",
            "10644 0 0 7 - 1.0\tx",
        ] {
            assert_eq!(parse_record(bad.as_bytes()), None, "{bad:?}");
        }
        // A damaged or missing list says so and changes nothing.
        let tmp = TempDir::new("grub-meta-bad");
        let (t, g, list) = mx(&tmp);
        grub_install(&g);
        for write in [false, true] {
            if write {
                std::fs::write(&list, "x").unwrap();
            }
            let r = back(&list, &t, "/boot/grub", &mut Real);
            assert!(
                r.warned.len() == 1 && r.warned[0].contains("NOT put back"),
                "{r:?}"
            );
            assert_eq!(mode(&g.join("x86_64-efi/core.efi")), 0o644);
        }
        // `keep` says so too, and makes a new one.
        let (_, warned) = keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        assert!(
            warned.len() == 1 && warned[0].contains("discarded"),
            "{warned:?}"
        );
        assert!(parse_list(&std::fs::read(&list).unwrap()).is_some());
    }

    /// An ACL and a user attribute, through the kernel (skipped, and said,
    /// where the test's file system has none).
    #[test]
    fn an_acl_and_an_attribute_come_back_for_real() {
        let tmp = TempDir::new("grub-meta-acl");
        let (t, g, list) = mx(&tmp);
        let core = g.join("x86_64-efi/core.efi");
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
        let want = [
            ("system.posix_acl_access", acl),
            ("user.bko", b"x\0y".to_vec()),
        ];
        for (n, v) in &want {
            if let Err(e) = Real.set_xattr(&core, n, v) {
                eprintln!("skipped: {n}: {e}");
                return;
            }
        }
        assert_eq!(mode(&core), 0o664);
        keep(&list, &list, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        Real.set_xattr(&core, "user.new", b"n").unwrap();
        let r = back(&list, &t, "/boot/grub", &mut Real);
        assert!(r.warned.is_empty(), "{r:?}");
        let (mut now, _) = xattrs_of(&core, &mut Real, &mut Vec::new());
        now.retain(|(n, _)| n != LABEL);
        now.sort();
        assert_eq!(now, want.map(|(n, v)| (n.to_string(), v)));
        assert_eq!(mode(&core), 0o664);
    }

    /// Files by path, for what a test's user can't set; a call named in
    /// FAILS, or the read of an attribute, fails with EPERM.  With XFS an ACL
    /// is listed under two names, as XFS does.
    #[derive(Default)]
    struct Fake {
        files: BTreeMap<PathBuf, (Stat, Xattrs)>,
        calls: Vec<String>,
        fails: Vec<&'static str>,
        xfs: bool,
    }

    /// XFS's two names of a file's ACL.
    const PAIR: [&str; 2] = ["system.posix_acl_access", "trusted.SGI_ACL_FILE"];

    impl Fake {
        /// The names NAME's change is one of.
        fn both(&self, name: &str) -> Vec<String> {
            if self.xfs && PAIR.contains(&name) {
                PAIR.map(String::from).to_vec()
            } else {
                vec![name.to_string()]
            }
        }
        fn call(&mut self, name: &str, arg: &str) -> io::Result<()> {
            self.calls.push(format!("{name} {arg}"));
            if self.fails.contains(&name) {
                return Err(io::Error::from_raw_os_error(1));
            }
            Ok(())
        }
        fn at(&mut self, p: &Path) -> io::Result<&mut (Stat, Xattrs)> {
            self.files
                .get_mut(p)
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }
    }

    impl Sys for Fake {
        fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
            self.at(p).map(|f| f.0)
        }
        fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
            self.at(p)
                .map(|f| f.1.iter().map(|(n, _)| n.clone()).collect())
        }
        fn xattr(&mut self, p: &Path, name: &str) -> io::Result<Vec<u8>> {
            if self.fails.contains(&name) {
                return Err(io::Error::from_raw_os_error(1));
            }
            let f = self.at(p)?;
            let x = f.1.iter().find(|(n, _)| n == name);
            x.map(|(_, v)| v.clone())
                .ok_or_else(|| io::Error::from_raw_os_error(ENODATA))
        }
        fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()> {
            self.call("set", name)?;
            for name in self.both(name) {
                let f = self.at(p)?;
                f.1.retain(|(n, _)| *n != name);
                f.1.push((name, value.to_vec()));
            }
            Ok(())
        }
        fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()> {
            self.call("remove", name)?;
            self.xattr(p, name)?;
            for name in self.both(name) {
                self.at(p)?.1.retain(|(n, _)| *n != name);
            }
            Ok(())
        }
        fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
            self.call("chown", &format!("{uid}:{gid}"))?;
            let st = &mut self.at(p)?.0;
            // As the kernel does.
            (st.uid, st.gid, st.mode) = (uid, gid, st.mode & !0o6000);
            Ok(())
        }
        fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
            self.call("chmod", &format!("{mode:o}"))?;
            let st = &mut self.at(p)?.0;
            st.mode = (st.mode & S_IFMT) | mode;
            Ok(())
        }
    }

    #[test]
    fn owner_and_acl_come_back_and_failures_are_said() {
        let x = |n: &str, v: &[u8]| (n.to_string(), v.to_vec());
        let base = Path::new("/t/boot/grub2");
        let k = Kept {
            path: "f".into(),
            mode: 0o4664,
            uid: 5,
            gid: 6,
            unread: false,
            file: File::default(),
            xattrs: vec![x("system.posix_acl_access", b"acl"), x("user.same", b"s")],
        };
        let fake = |fails: &[&'static str]| Fake {
            files: BTreeMap::from([(
                base.join("f"),
                (
                    Stat {
                        mode: S_IFREG | 0o4664,
                        uid: 0,
                        gid: 0,
                    },
                    vec![
                        x("user.same", b"s"),
                        x("user.new", b"n"),
                        x("btrfs.compression", b"zstd"),
                    ],
                ),
            )]),
            calls: Vec::new(),
            fails: fails.to_vec(),
            xfs: false,
        };
        let mut sys = fake(&[]);
        let mut r = Report::default();
        back_one(base, &k, &mut sys, &mut r);
        // The mode was right till chown took its setuid off.
        assert_eq!(
            sys.calls,
            [
                "chown 5:6",
                "set system.posix_acl_access",
                "remove user.new",
                "chmod 4664"
            ]
        );
        assert!(r.warned.is_empty() && r.done.len() == 1, "{r:?}");
        // Again: nothing to do.
        sys.calls.clear();
        back_one(base, &k, &mut sys, &mut r);
        assert!(sys.calls.is_empty() && r.same == 1, "{:?} {r:?}", sys.calls);
        // Each failure is a line, and the rest is still done.
        let mut sys = fake(&["chown", "set"]);
        let mut r = Report::default();
        back_one(base, &k, &mut sys, &mut r);
        assert_eq!(
            r.warned,
            ["owner 5:6", "system.posix_acl_access"].map(|w| format!(
                "/t/boot/grub2/f: {w} NOT put back: Operation not permitted (os error 1)"
            ))
        );
        assert_eq!(sys.calls.last().unwrap(), "remove user.new");
    }

    /// One file F in BASE with NOW's attributes, K's after `back_one`.
    fn put_back(kept: Xattrs, unread: bool, now: Xattrs, xfs: bool) -> (Fake, Report) {
        let base = Path::new("/t/boot/grub2");
        let st = Stat {
            mode: S_IFREG | 0o644,
            uid: 0,
            gid: 0,
        };
        let k = Kept {
            path: "f".into(),
            mode: 0o664,
            uid: 0,
            gid: 0,
            xattrs: kept,
            unread,
            file: File::default(),
        };
        let mut sys = Fake {
            files: BTreeMap::from([(base.join("f"), (st, now))]),
            xfs,
            ..Fake::default()
        };
        let mut r = Report::default();
        back_one(base, &k, &mut sys, &mut r);
        (sys, r)
    }

    /// The label the setfiles step gave a file stays, whether the restored
    /// one had another or none; the restored one goes on a file without.
    #[test]
    fn a_label_that_is_there_stays() {
        let l = |v: &[u8]| vec![(LABEL.to_string(), v.to_vec())];
        for (kept, now, sets) in [
            (l(b"old_t"), l(b"boot_t"), false),
            (Vec::new(), l(b"boot_t"), false),
            (l(b"old_t"), Vec::new(), true),
        ] {
            let (sys, r) = put_back(kept, false, now, false);
            let mut want = vec!["chmod 664".to_string()];
            if sets {
                want.insert(0, format!("set {LABEL}"));
            }
            assert_eq!(sys.calls, want);
            assert!(r.warned.is_empty(), "{r:?}");
        }
    }

    /// XFS's two names of one ACL: the second goes with the first, and comes
    /// with it.
    #[test]
    fn an_acl_under_two_names_goes_and_comes_once() {
        let pair = || PAIR.map(|n| (n.to_string(), b"acl".to_vec())).to_vec();
        let (sys, r) = put_back(Vec::new(), false, pair(), true);
        let left = &sys.files.values().next().unwrap().1;
        assert!(left.is_empty() && r.warned.is_empty(), "{left:?} {r:?}");
        let (sys, r) = put_back(pair(), false, Vec::new(), true);
        assert_eq!(sys.files.values().next().unwrap().1, pair());
        assert_eq!(sys.calls, ["set system.posix_acl_access", "chmod 664"]);
        assert!(r.warned.is_empty(), "{r:?}");
    }

    /// The kernel's calls, but for the attributes of files named core.efi,
    /// whose user.bad, or whose list with LIST, can't be read.
    struct Unreadable {
        list: bool,
    }

    impl Sys for Unreadable {
        fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
            Real.lstat(p)
        }
        fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
            if !p.ends_with("core.efi") {
                return Real.xattr_names(p);
            }
            if self.list {
                return Err(io::Error::from_raw_os_error(5));
            }
            Ok(vec!["user.bad".into()])
        }
        fn xattr(&mut self, _p: &Path, _name: &str) -> io::Result<Vec<u8>> {
            Err(io::Error::from_raw_os_error(5))
        }
        fn set_xattr(&mut self, p: &Path, _name: &str, _value: &[u8]) -> io::Result<()> {
            panic!("set on {}", p.display())
        }
        fn remove_xattr(&mut self, p: &Path, _name: &str) -> io::Result<()> {
            panic!("removed from {}", p.display())
        }
        fn chown(&mut self, p: &Path, uid: u32, gid: u32) -> io::Result<()> {
            Real.chown(p, uid, gid)
        }
        fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()> {
            Real.chmod(p, mode)
        }
    }

    /// An attribute that can't be read is a warning; the file's mode still
    /// comes back, and no attribute is taken off it.
    #[test]
    fn an_unreadable_attribute_doesnt_lose_the_mode() {
        for list in [false, true] {
            let tmp = TempDir::new(&format!("grub-meta-unread-{list}"));
            let (t, g, kept) = mx(&tmp);
            let core = g.join("x86_64-efi/core.efi");
            let mut sys = Unreadable { list };
            let (said, warned) = keep(&kept, &kept, &t, "/boot/grub", &mut sys).unwrap();
            assert_eq!(said, "the metadata of 6 files in /boot/grub kept");
            assert!(
                warned.len() == 1
                    && warned[0].contains("core.efi: ")
                    && (list || warned[0].contains("user.bad can't be read")),
                "{warned:?}"
            );
            grub_install(&g);
            sys.list = false;
            let r = back(&kept, &t, "/boot/grub", &mut sys);
            assert!(r.warned.is_empty(), "{r:?}");
            assert_eq!(mode(&core), 0o664);
        }
    }

    /// A signature or hash of the old contents isn't the new file's.
    #[test]
    fn what_signs_the_contents_isnt_listed() {
        for (n, yes) in [
            ("security.selinux", true),
            ("security.capability", true),
            ("system.posix_acl_access", true),
            ("user.x", true),
            ("btrfs.compression", true),
            ("security.ima", false),
            ("security.evm", false),
            ("system.data", false),
        ] {
            assert_eq!(listed(n), yes, "{n}");
        }
    }
}
