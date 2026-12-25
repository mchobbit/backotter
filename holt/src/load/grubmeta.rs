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
//! `keep`, before anything of the stage runs in the chroot, writes the
//! mode, owner, group and extended attributes of each regular file in
//! TARGET's DIR to `RUN_DIR/grub-meta`.  With no DIR in the tree the list is
//! empty, and written all the same.  `back` removes the list once it has put
//! all of it back.  So one that is there is of a boot stage that stopped
//! between the two, or of a `back` that couldn't do it all, and the tree may
//! have grub-install's files.  `keep` uses it only for a run again of the
//! same restore's boot stage: the list says which it is (`identity`: what
//! boot.started says, the layout with its dump time and the targets, then
//! TARGET and DIR).  Any other is discarded, with a warning.  A partition,
//! format or restore stage removes the list (exec.rs).
//!
//! The same layout's tree may also have been restored anew by hand, which no
//! mark tells.  So `keep` takes from the old list only what GRUB's programs
//! may have changed (`merged`): the files gone since, and those written since
//! the first run's `keep`, which their mtime tells.  An archiver gives the
//! source's mtime back, so any other file has the metadata it was restored
//! with, by the last restore.
//!
//! `back`, after the stage's last write in the tree and before the atimes
//! are put back, gives each file of the list that is still a regular file
//! what differs from the list: owner and group, then the extended
//! attributes, then the mode (chown takes setuid off, and an ACL's mask is
//! the mode's group bits).  A file that has it all isn't touched; one that
//! isn't in the list keeps what grub-install gave it; contents and times
//! stay.  `security.selinux` is the setfiles step's, which gives /boot the
//! policy's labels before this: a label that is there stays, and the kept
//! one goes only on a file without any.  Not in the list: directories and
//! symbolic links (grub-install makes neither anew), inode flags, and
//! `security.ima` and `security.evm`, which sign or hash the old contents.
//!
//! DIR's own symbolic links are followed as a chroot at TARGET would
//! (`rewrite::resolve_in_target`); below it none is.
//!
//! `keep` fails (exit status 1) when it can't write its list; a file it
//! can't read is a warning, and one with an extended attribute it can't read
//! is listed with the rest.  `back` never fails the stage: the system is
//! bootable by then, and the atimes and the read-only flags still have to
//! be put back.  What it couldn't put back is a `warning:` line each, which
//! load shows and logs, and exit status 0.  2 for bad arguments.

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use super::rootmeta::{self, Stat, Sys as _, hex_decode, hex_encode, managed};
use super::status::boot_started_marker;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The list's first record.
const HEAD: &[u8] = b"bko-holt grub-meta 2";

/// The setfiles step's attribute (see above).
const LABEL: &str = "security.selinux";

/// ENODATA: no such extended attribute.
const ENODATA: i32 = 61;

/// How much earlier than the clock a file system may date a write, in
/// seconds: FAT keeps two, an ext4 with small inodes one.
const COARSE: i64 = 2;

type Xattrs = Vec<(String, Vec<u8>)>;

/// Where `keep` writes its list.
pub fn list_path() -> String {
    format!("{RUN_DIR}/grub-meta")
}

/// Whether the list has the extended attribute NAME: those a restore writes
/// (`rootmeta::managed`) and btrfs's properties, but not a signature or
/// hash of the contents, which grub-install changed.
fn listed(name: &str) -> bool {
    (managed(name) || name.starts_with("btrfs."))
        && !matches!(name, "security.ima" | "security.evm")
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
}

/// The list: which boot stage's it is (`identity`), when that stage's first
/// `keep` began (seconds since 1970), and the files.
#[derive(Clone, Debug, PartialEq, Eq)]
struct List {
    id: String,
    since: i64,
    files: Vec<Kept>,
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
    /// The regular file P's mode.
    fn chmod(&mut self, p: &Path, mode: u32) -> io::Result<()>;
}

const S_IFMT: u32 = 0o170_000;
const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;

/// The kernel's calls.
struct Real;

impl Sys for Real {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat> {
        rootmeta::Real.lstat(p)
    }
    fn xattr_names(&mut self, p: &Path) -> io::Result<Vec<String>> {
        let mut names = match rootmeta::Real.xattr_names(p) {
            // EOPNOTSUPP: a file system without any.
            Err(e) if e.raw_os_error() == Some(95) => Vec::new(),
            r => r?,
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

/// P's extended attributes that the list has, and whether some couldn't be
/// read, each of which is a line of WARNED.
fn xattrs_of(p: &Path, sys: &mut impl Sys, warned: &mut Vec<String>) -> (Xattrs, bool) {
    let mut unread = |what: &str, e: &io::Error| {
        warned.push(format!(
            "{}: {what} can't be read: {e}: not put back if this stage changes it",
            p.display()
        ));
    };
    let names = match sys.xattr_names(p) {
        Ok(n) => n,
        Err(e) => {
            unread("its extended attributes", &e);
            return (Vec::new(), true);
        }
    };
    let (mut xattrs, mut some) = (Vec::new(), false);
    for n in names {
        match sys.xattr(p, &n) {
            Ok(v) => xattrs.push((n, v)),
            Err(e) => {
                unread(&n, &e);
                some = true;
            }
        }
    }
    (xattrs, some)
}

/// The regular files below DIR, through its directories (mounts too) but no
/// symbolic link, into OUT, each as its path below BASE and with its mtime;
/// what can't be read into WARNED.
fn walk(
    base: &Path,
    dir: &Path,
    sys: &mut impl Sys,
    out: &mut Vec<(Kept, i64)>,
    warned: &mut Vec<String>,
) {
    let mut names = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(d) => {
            for e in d {
                match e {
                    Ok(e) => names.push(e.file_name()),
                    Err(e) => warned.push(format!("{}: {e}", dir.display())),
                }
            }
        }
        Err(e) => warned.push(format!("{}: {e}", dir.display())),
    }
    names.sort();
    for n in names {
        let p = dir.join(n);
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
                let mtime = std::fs::symlink_metadata(&p).map_or(0, |m| m.mtime());
                let (xattrs, unread) = xattrs_of(&p, sys, warned);
                let kept = Kept {
                    path: p.strip_prefix(base).unwrap_or(&p).to_path_buf(),
                    mode: st.mode & 0o7777,
                    uid: st.uid,
                    gid: st.gid,
                    xattrs,
                    unread,
                };
                out.push((kept, mtime));
            }
            _ => {}
        }
    }
}

/// The list's bytes: records ended by NUL, the first `HEAD`, then its
/// identity and its time, then for each file `MODE UID GID[
/// NAME=VALUE]...[ ?]`, the mode octal, each attribute's name and value hex
/// and `?` for `unread`, a tab and its path.
fn list_bytes(l: &List) -> Vec<u8> {
    let mut b = [HEAD, b"\0", l.id.as_bytes(), b"\0"].concat();
    b.extend(format!("{}\0", l.since).bytes());
    for k in &l.files {
        b.extend(format!("{:04o} {} {}", k.mode, k.uid, k.gid).bytes());
        for (n, v) in &k.xattrs {
            b.extend(format!(" {}={}", hex_encode(n.as_bytes()), hex_encode(v)).bytes());
        }
        if k.unread {
            b.extend(b" ?");
        }
        b.push(b'\t');
        b.extend(k.path.as_os_str().as_bytes());
        b.push(0);
    }
    b
}

/// One record of the list; None when it isn't one, or its path isn't a
/// plain one below DIR.
fn parse_record(r: &[u8]) -> Option<Kept> {
    let tab = r.iter().position(|&b| b == b'\t')?;
    let path = PathBuf::from(OsStr::from_bytes(&r[tab + 1..]));
    let plain = |c| matches!(c, std::path::Component::Normal(_));
    if path.as_os_str().is_empty() || !path.components().all(plain) {
        return None;
    }
    let words = std::str::from_utf8(&r[..tab]).ok()?;
    let whole = words.strip_suffix(" ?");
    let mut words = whole.unwrap_or(words).split(' ');
    let mode = u32::from_str_radix(words.next()?, 8).ok()?;
    let uid = words.next()?.parse().ok()?;
    let gid = words.next()?.parse().ok()?;
    let xattrs = words
        .map(|w| {
            let (n, v) = w.split_once('=')?;
            Some((String::from_utf8(hex_decode(n)?).ok()?, hex_decode(v)?))
        })
        .collect::<Option<Xattrs>>()?;
    (mode <= 0o7777).then_some(Kept {
        path,
        mode,
        uid,
        gid,
        xattrs,
        unread: whole.is_some(),
    })
}

/// `list_bytes` read back.
fn parse_list(b: &[u8]) -> Option<List> {
    let mut records = b.strip_suffix(b"\0")?.split(|&c| c == 0);
    if records.next() != Some(HEAD) {
        return None;
    }
    let id = String::from_utf8(records.next()?.to_vec()).ok()?;
    let since = std::str::from_utf8(records.next()?).ok()?.parse().ok()?;
    let files = records.map(parse_record).collect::<Option<_>>()?;
    Some(List { id, since, files })
}

/// TARGET's DIR as a chroot at TARGET finds it; None when no directory is
/// there.
fn grub_dir(target: &str, dir: &str) -> Result<Option<PathBuf>, String> {
    let d = resolve_in_target(target, Path::new(&format!("{target}{dir}")))?;
    Ok(d.filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir())))
}

/// Which boot stage's list it is: STARTED, what boot.started says
/// (`status::restore_mark_text`, which load writes as each boot stage
/// begins), then TARGET and DIR.
fn identity(started: &str, target: &str, dir: &str) -> String {
    format!("{started}tree {target} {dir}\n").replace('\0', "")
}

/// ID on one line, for a message.
fn whose(id: &str) -> String {
    id.lines().collect::<Vec<_>>().join(", ")
}

/// The files for the list of a run again: OLD's where GRUB's programs may
/// have written since `since` or taken the file away, else as FOUND.  One
/// they made that OLD hasn't got is theirs, and isn't listed.
fn merged(old: List, found: Vec<(Kept, i64)>) -> Vec<Kept> {
    let since = old.since;
    let mut old: BTreeMap<_, _> = old.files.into_iter().map(|k| (k.path.clone(), k)).collect();
    let mut files = Vec::new();
    for (now, mtime) in found {
        let was = old.remove(&now.path);
        files.extend(if mtime >= since - COARSE {
            was
        } else {
            Some(now)
        });
    }
    files.extend(old.into_values());
    files
}

/// `keep` for the restore that boot.started's text STARTED names ("": none
/// does, so no list can be known for its own): what it did, and its
/// warnings.
fn keep(
    list: &Path,
    started: &str,
    target: &str,
    dir: &str,
    sys: &mut impl Sys,
) -> Result<(String, Vec<String>), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let id = identity(started, target, dir);
    let (mut found, mut warned) = (Vec::new(), Vec::new());
    let mut discarded = |why: &str| {
        warned.push(format!(
            "{}: {why}: discarded, and a new one is made",
            list.display()
        ));
    };
    let old = match std::fs::read(list).map(|b| parse_list(&b)) {
        Ok(Some(l)) if l.id == id && !started.is_empty() => Some(l),
        Ok(Some(l)) => {
            discarded(&format!(
                "the list of another boot stage that didn't end ({}), not of this one ({})",
                whose(&l.id),
                whose(&id)
            ));
            None
        }
        Ok(None) => {
            discarded("not a list of this bko-holt's");
            None
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            discarded(&e.to_string());
            None
        }
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    if let Some(d) = grub_dir(target, dir)? {
        walk(&d, &d, sys, &mut found, &mut warned);
    }
    let again = if old.is_some() {
        ", with the list of this boot stage's earlier run, which stopped"
    } else {
        ""
    };
    let new = List {
        since: old.as_ref().map_or(now, |l| l.since),
        files: match old {
            Some(l) => merged(l, found),
            None => found.into_iter().map(|(k, _)| k).collect(),
        },
        id,
    };
    // Whole under its name, or not there.
    let part = list.with_extension("new");
    let write = || {
        let _ = std::fs::remove_file(&part);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        f.write_all(&list_bytes(&new))?;
        std::fs::rename(&part, list)
    };
    write().map_err(|e| format!("{}: {e}", list.display()))?;
    Ok((
        format!(
            "the metadata of {} files in {dir} kept{again}",
            new.files.len()
        ),
        warned,
    ))
}

/// What `back` did.
#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    /// Each file put back, and what of it.
    done: Vec<String>,
    /// Files that had it all.
    same: usize,
    /// Files no longer there.
    gone: usize,
    warned: Vec<String>,
}

/// Whether each directory between BASE and P is one, and no symbolic link.
fn dirs_real(base: &Path, p: &Path, sys: &mut impl Sys) -> bool {
    p.ancestors()
        .skip(1)
        .take_while(|a| *a != base)
        .all(|a| sys.lstat(a).is_ok_and(|s| s.mode & S_IFMT == S_IFDIR))
}

/// K's metadata put back on its file below BASE, where it differs.
fn back_one(base: &Path, k: &Kept, sys: &mut impl Sys, r: &mut Report) {
    let p = base.join(&k.path);
    let name = p.display();
    let st = match sys.lstat(&p) {
        Ok(st) => st,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            r.gone += 1;
            return;
        }
        Err(e) => {
            r.warned.push(format!("{name}: {e}"));
            return;
        }
    };
    if st.mode & S_IFMT != S_IFREG || !dirs_real(base, &p, sys) {
        r.warned.push(format!(
            "{name}: not the regular file it was restored as: left as it is"
        ));
        return;
    }
    let mut did = Vec::new();
    let mut failed = |what: String, e: &io::Error| {
        r.warned.push(format!("{name}: {what} NOT put back: {e}"));
    };
    if (st.uid, st.gid) != (k.uid, k.gid) {
        let what = format!("owner {}:{}", k.uid, k.gid);
        match sys.chown(&p, k.uid, k.gid) {
            Ok(()) => did.push(format!("{what} (was {}:{})", st.uid, st.gid)),
            Err(e) => failed(what, &e),
        }
    }
    match sys.xattr_names(&p) {
        Ok(now) => {
            // Each as it is by then: XFS has an ACL under two names.
            for (n, v) in &k.xattrs {
                let there = now.contains(n);
                if (there && n == LABEL) || sys.xattr(&p, n).is_ok_and(|x| x == *v) {
                    continue;
                }
                match sys.set_xattr(&p, n, v) {
                    Ok(()) => did.push(n.clone()),
                    Err(e) => failed(n.clone(), &e),
                }
            }
            // A btrfs property the new file has from its directory stays.
            for n in now.iter().filter(|n| {
                managed(n) && *n != LABEL && !k.unread && !k.xattrs.iter().any(|(x, _)| x == *n)
            }) {
                match sys.remove_xattr(&p, n) {
                    Ok(()) => did.push(format!("{n} removed (it had none)")),
                    // Gone with the other of its two names.
                    Err(e) if e.raw_os_error() == Some(ENODATA) => {}
                    Err(e) => failed(format!("having no {n}"), &e),
                }
            }
        }
        Err(e) => failed("its extended attributes".into(), &e),
    }
    // As it is now: chown and an ACL change it.
    let mode = sys.lstat(&p).map_or(st.mode, |s| s.mode) & 0o7777;
    if mode != k.mode {
        let what = format!("mode {:04o}", k.mode);
        match sys.chmod(&p, k.mode) {
            Ok(()) => did.push(format!("{what} (was {:04o})", st.mode & 0o7777)),
            Err(e) => failed(what, &e),
        }
    }
    if did.is_empty() {
        r.same += 1;
    } else {
        r.done.push(format!("{name}: {}", did.join(", ")));
    }
}

/// `back` for the restore that STARTED names (`keep`).  The list goes once
/// it is all put back; with a warning it stays, for a run again.
fn back(list: &Path, started: &str, target: &str, dir: &str, sys: &mut impl Sys) -> Report {
    let mut r = Report::default();
    let id = identity(started, target, dir);
    let files = match std::fs::read(list).map(|b| parse_list(&b)) {
        Ok(Some(l)) if l.id == id => Ok(l.files),
        Ok(Some(l)) => Err(format!("another boot stage's list ({})", whose(&l.id))),
        Ok(None) => Err("not a list of grub-meta's".to_string()),
        Err(e) => Err(e.to_string()),
    };
    let files = match files {
        Ok(f) => f,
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
    if r.warned.is_empty() {
        if let Err(e) = std::fs::remove_file(list) {
            r.warned
                .push(format!("{}: {e}: not removed", list.display()));
        }
    }
    r
}

/// `bko-holt grub-meta keep|back TARGET DIR`.
pub fn main(args: &[String]) -> u8 {
    let list = list_path();
    let list = Path::new(&list);
    let started = std::fs::read_to_string(boot_started_marker()).unwrap_or_default();
    let warn = |w: &[String]| {
        for w in w {
            eprintln!("warning: bko-holt grub-meta: {w}");
        }
    };
    match args {
        [what, target, dir] if what == "keep" => match keep(list, &started, target, dir, &mut Real)
        {
            Ok((said, warned)) => {
                println!("grub-meta: {said}");
                warn(&warned);
                0
            }
            Err(e) => {
                eprintln!("bko-holt grub-meta: {e}");
                1
            }
        },
        [what, target, dir] if what == "back" => {
            let r = back(list, &started, target, dir, &mut Real);
            for d in &r.done {
                println!("grub-meta: {d}");
            }
            println!(
                "grub-meta: {} files' metadata put back, {} had it, {} gone, {} warnings",
                r.done.len(),
                r.same,
                r.gone,
                r.warned.len()
            );
            warn(&r.warned);
            0
        }
        _ => {
            eprintln!("usage: bko-holt grub-meta keep|back TARGET DIR");
            2
        }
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
    /// OUT, the generic boot stage up to its tail, with `grub-meta keep` at
    /// AT and `grub-meta back` last, where a step from AT on runs one of
    /// GRUB's programs (`WRITERS`); else as it is.
    pub(crate) fn grub_meta_around(&self, t: &str, at: usize, out: &mut Vec<super::commands::Cmd>) {
        use super::commands::Cmd;
        if !out[at..]
            .iter()
            .flat_map(|c| &c.argv)
            .any(|a| WRITERS.iter().any(|w| a.contains(w)))
        {
            return;
        }
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let dir = self.grub_dir();
        let step = |what: &str| Cmd::new(&[exe.as_str(), "grub-meta", what, t, dir]).warns();
        out.push(step("back").why(format!("{dir}: the files GRUB's programs made anew get back the mode, owner, ACLs and other extended attributes they were restored with (a SELinux label only where a file has none)")));
        out.insert(at, step("keep").why(format!("{dir}: each restored file's mode, owner and extended attributes, kept (those a run of this stage that stopped kept stay)")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt;

    /// What boot.started says as a boot stage of restore A, or B, begins.
    const A: &str = "layout a 2026-12-24T10:00:00Z\ntarget vda vdb\n";
    const B: &str = "layout b 2026-12-24T11:00:00Z\ntarget sda vdc\n";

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
        let (said, warned) = keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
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
        let r = back(&list, A, &t, "/boot/grub", &mut Real);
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
        // All put back: no other boot stage finds the list.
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
            keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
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
                "after back" => _ = back(&list, A, &t, "/boot/grub", &mut Real),
                _ => {}
            }
            assert_eq!(list.exists(), stopped != "after back", "{stopped}");
            // Run again, and stopped again after grub-install; then to its end.
            for _ in 0..2 {
                let (_, warned) = keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
                assert!(warned.is_empty(), "{stopped}: {warned:?}");
                grub_install(&g);
            }
            let r = back(&list, A, &t, "/boot/grub", &mut Real);
            assert!(r.warned.is_empty(), "{stopped}: {r:?}");
            for f in ["core.efi", "grub.efi", "load.cfg"] {
                assert_eq!(mode(&efi.join(f)), 0o664, "{stopped}: {f}");
            }
            assert_eq!(mode(&g.join("grub.cfg")), 0o600, "{stopped}");
            assert!(!list.exists(), "{stopped}");
        }
    }

    /// A list that a boot stage of restore A left is nothing to another
    /// one's: B's, A's on another TARGET or with another DIR, or one that no
    /// boot.started names.
    #[test]
    fn another_restores_list_is_discarded() {
        for (name, started, at, dir) in [
            ("b", B, "t", "/boot/grub"),
            ("target", A, "u", "/boot/grub"),
            ("dir", A, "t", "/boot/grub2"),
            ("none", "", "t", "/boot/grub"),
        ] {
            let tmp = TempDir::new(&format!("grub-meta-other-{name}"));
            let (t, g, list) = mx(&tmp);
            // A 0600 grub.cfg is the first restore's, 0644 this one's.
            keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
            std::fs::remove_dir_all(&g).unwrap();
            let t = tmp.path().join(at);
            let g = t.join(&dir[1..]);
            let t = t.to_string_lossy();
            for (f, m) in [("grub.cfg", 0o644), ("x86_64-efi/core.efi", 0o640)] {
                restore(&g.join(f), m);
            }
            let (_, warned) = keep(&list, started, &t, dir, &mut Real).unwrap();
            grub_install(&g);
            let r = back(&list, started, &t, dir, &mut Real);
            assert_eq!(mode(&g.join("grub.cfg")), 0o644, "{name}: {r:?}");
            assert_eq!(mode(&g.join("x86_64-efi/core.efi")), 0o640, "{name}: {r:?}");
            assert!(
                warned.len() == 1 && warned[0].contains("another boot stage"),
                "{name}: {warned:?}"
            );
            assert!(r.warned.is_empty() && !list.exists(), "{name}: {r:?}");
        }
    }

    /// The same layout's tree on the same targets, restored anew by hand (no
    /// stage of load's ran) after a boot stage that stopped: the files have
    /// what the last restore gave them, not what the first did.
    #[test]
    fn a_tree_restored_anew_by_hand_has_its_own_modes() {
        let tmp = TempDir::new("grub-meta-anew");
        let (t, g, list) = mx(&tmp);
        keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        put(&g.join("grub.cfg"), "load", 0o444);
        let core = g.join("x86_64-efi/core.efi");
        restore(&g.join("grub.cfg"), 0o644);
        restore(&core, 0o640);
        restore(&g.join("added.cfg"), 0o604);
        keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        put(&g.join("added.cfg"), "load", 0o644);
        let r = back(&list, A, &t, "/boot/grub", &mut Real);
        assert!(r.warned.is_empty(), "{r:?}");
        assert_eq!(mode(&g.join("grub.cfg")), 0o644);
        assert_eq!(mode(&core), 0o640);
        assert_eq!(mode(&g.join("added.cfg")), 0o604);
        // Not restored again: the first restore's.
        assert_eq!(mode(&g.join("x86_64-efi/load.cfg")), 0o664);
    }

    /// No GRUB directory in the restored tree: an empty list, so a run
    /// again doesn't take grub-install's files for the source's.
    #[test]
    fn no_directory_is_an_empty_list() {
        let tmp = TempDir::new("grub-meta-none");
        let t = tmp.path().join("t");
        std::fs::create_dir_all(t.join("boot")).unwrap();
        let (ts, list) = (t.to_string_lossy().into_owned(), tmp.path().join("l"));
        keep(&list, A, &ts, "/boot/grub", &mut Real).unwrap();
        grub_install(&t.join("boot/grub"));
        keep(&list, A, &ts, "/boot/grub", &mut Real).unwrap();
        let l = parse_list(&std::fs::read(&list).unwrap()).unwrap();
        assert_eq!(l.files, Vec::new());
        let r = back(&list, A, &ts, "/boot/grub", &mut Real);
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
        let (said, _) = keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
        assert_eq!(said, "the metadata of 6 files in /boot/grub kept");
        // A file, then a directory, that became a link since.
        std::fs::remove_file(g.join("grubenv")).unwrap();
        symlink(out.join("f"), g.join("grubenv")).unwrap();
        std::fs::remove_file(g.join("grub.cfg")).unwrap();
        std::fs::remove_dir_all(g.join("x86_64-efi")).unwrap();
        symlink(&out, g.join("x86_64-efi")).unwrap();
        let r = back(&list, A, &t, "/boot/grub", &mut Real);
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
        let l = List {
            id: identity(A, "/t", "/boot/grub"),
            since: -5,
            files,
        };
        let b = list_bytes(&l);
        assert_eq!(parse_list(&b), Some(l));
        // Cut short, and not one.
        assert_eq!(parse_list(&b[..b.len() - 2]), None);
        for bad in [
            "",
            "x\0",
            "bko-holt grub-meta 1\0",
            "bko-holt grub-meta 2\0",
        ] {
            assert_eq!(parse_list(bad.as_bytes()), None, "{bad:?}");
        }
        for bad in [
            "0644 0 0\t/etc/x",
            "0644 0 0\t../x",
            "0644 0 0\t",
            "0644 0\tx",
            "99 0 0\tx",
            "0644 0 0 zz=\tx",
            "10644 0 0\tx",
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
            let r = back(&list, A, &t, "/boot/grub", &mut Real);
            assert!(
                r.warned.len() == 1 && r.warned[0].contains("NOT put back"),
                "{r:?}"
            );
            assert_eq!(mode(&g.join("x86_64-efi/core.efi")), 0o644);
        }
        // `keep` says so too, and makes a new one.
        let (_, warned) = keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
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
        keep(&list, A, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        Real.set_xattr(&core, "user.new", b"n").unwrap();
        let r = back(&list, A, &t, "/boot/grub", &mut Real);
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
            let (said, warned) = keep(&kept, A, &t, "/boot/grub", &mut sys).unwrap();
            assert_eq!(said, "the metadata of 6 files in /boot/grub kept");
            assert!(
                warned.len() == 1
                    && warned[0].contains("core.efi: ")
                    && (list || warned[0].contains("user.bad can't be read")),
                "{warned:?}"
            );
            grub_install(&g);
            sys.list = false;
            let r = back(&kept, A, &t, "/boot/grub", &mut sys);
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
