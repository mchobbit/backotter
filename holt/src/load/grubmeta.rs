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
//! TARGET's DIR to `RUN_DIR/grub-meta`, unless a list is there already: a
//! boot stage that ran before, to its end or not, made that one from the
//! tree as it was restored, and the tree may now have grub-install's files.
//! A restore or partition stage removes the list (`status::boot_kept_copies`).
//! With no DIR in the tree the list is empty, and written all the same, so
//! a run again doesn't take grub-install's files for the source's.
//!
//! `back`, after the stage's last write in the tree and before the atimes
//! are put back, gives each file of the list that is still a regular file
//! what differs from the list: owner and group, then the extended
//! attributes, then the mode (chown takes setuid off, and an ACL's mask is
//! the mode's group bits).  A file that has it all isn't touched; one that
//! isn't in the list keeps what grub-install gave it; contents and times
//! stay.  Not in the list: directories and symbolic links (grub-install
//! makes neither anew), inode flags, and `security.ima` and `security.evm`,
//! which sign or hash the old contents.
//!
//! DIR's own symbolic links are followed as a chroot at TARGET would
//! (`rewrite::resolve_in_target`); below it none is.
//!
//! `keep` fails (exit status 1) when it can't write its list; a file it
//! can't read is a warning.  `back` never fails the stage: the system is
//! bootable by then, and the atimes and the read-only flags still have to
//! be put back.  What it couldn't put back is a `warning:` line each, which
//! load shows and logs, and exit status 0.  2 for bad arguments.

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use super::rootmeta::{self, Stat, Sys as _, hex_decode, hex_encode, managed};
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The list's first record.
const HEAD: &[u8] = b"bko-holt grub-meta 1";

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
}

/// The calls on one path, never following it.
trait Sys {
    fn lstat(&mut self, p: &Path) -> io::Result<Stat>;
    /// Its extended attributes that the list has (`listed`).
    fn xattrs(&mut self, p: &Path) -> io::Result<Xattrs>;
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
    fn xattrs(&mut self, p: &Path) -> io::Result<Xattrs> {
        let names = match rootmeta::Real.xattr_names(p) {
            // EOPNOTSUPP: a file system without any.
            Err(e) if e.raw_os_error() == Some(95) => Vec::new(),
            r => r?,
        };
        names
            .into_iter()
            .filter(|n| listed(n))
            .map(|n| rootmeta::get_xattr(p, &n).map(|v| (n, v)))
            .collect()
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

/// The regular files below DIR, through its directories (mounts too) but no
/// symbolic link, into OUT, each as its path below BASE; what can't be read
/// into WARNED.
fn walk(
    base: &Path,
    dir: &Path,
    sys: &mut impl Sys,
    out: &mut Vec<Kept>,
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
            S_IFREG => match sys.xattrs(&p) {
                Ok(xattrs) => out.push(Kept {
                    path: p.strip_prefix(base).unwrap_or(&p).to_path_buf(),
                    mode: st.mode & 0o7777,
                    uid: st.uid,
                    gid: st.gid,
                    xattrs,
                }),
                Err(e) => warned.push(format!(
                    "{}: its extended attributes: {e}: what this stage changes of its metadata isn't put back",
                    p.display()
                )),
            },
            _ => {}
        }
    }
}

/// The list's bytes: records ended by NUL, the first `HEAD`, then for each
/// file `MODE UID GID[ NAME=VALUE]...`, the mode octal and each attribute's
/// name and value hex, a tab and its path.
fn list_bytes(files: &[Kept]) -> Vec<u8> {
    let mut b = [HEAD, b"\0"].concat();
    for k in files {
        b.extend(format!("{:04o} {} {}", k.mode, k.uid, k.gid).bytes());
        for (n, v) in &k.xattrs {
            b.extend(format!(" {}={}", hex_encode(n.as_bytes()), hex_encode(v)).bytes());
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
    let mut words = std::str::from_utf8(&r[..tab]).ok()?.split(' ');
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
    })
}

/// `list_bytes` read back.
fn parse_list(b: &[u8]) -> Option<Vec<Kept>> {
    let mut records = b.strip_suffix(b"\0")?.split(|&c| c == 0);
    if records.next() != Some(HEAD) {
        return None;
    }
    records.map(parse_record).collect()
}

/// TARGET's DIR as a chroot at TARGET finds it; None when no directory is
/// there.
fn grub_dir(target: &str, dir: &str) -> Result<Option<PathBuf>, String> {
    let d = resolve_in_target(target, Path::new(&format!("{target}{dir}")))?;
    Ok(d.filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir())))
}

/// `keep`: what it did, and its warnings.
fn keep(
    list: &Path,
    target: &str,
    dir: &str,
    sys: &mut impl Sys,
) -> Result<(String, Vec<String>), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if std::fs::symlink_metadata(list).is_ok() {
        return Ok((
            format!(
                "{} is there: a boot stage that ran before kept the restored files' metadata",
                list.display()
            ),
            Vec::new(),
        ));
    }
    let (mut files, mut warned) = (Vec::new(), Vec::new());
    if let Some(d) = grub_dir(target, dir)? {
        walk(&d, &d, sys, &mut files, &mut warned);
    }
    // Whole under its name, or not there.
    let part = list.with_extension("new");
    let write = || {
        let _ = std::fs::remove_file(&part);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)?;
        f.write_all(&list_bytes(&files))?;
        std::fs::rename(&part, list)
    };
    write().map_err(|e| format!("{}: {e}", list.display()))?;
    Ok((
        format!("the metadata of {} files in {dir} kept", files.len()),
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
    match sys.xattrs(&p) {
        Ok(now) => {
            for (n, v) in k.xattrs.iter().filter(|x| !now.contains(x)) {
                match sys.set_xattr(&p, n, v) {
                    Ok(()) => did.push(n.clone()),
                    Err(e) => failed(n.clone(), &e),
                }
            }
            // A btrfs property the new file has from its directory stays.
            for (n, _) in now
                .iter()
                .filter(|(n, _)| managed(n) && !k.xattrs.iter().any(|(x, _)| x == n))
            {
                match sys.remove_xattr(&p, n) {
                    Ok(()) => did.push(format!("{n} removed (it had none)")),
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

/// `back`.
fn back(list: &Path, target: &str, dir: &str, sys: &mut impl Sys) -> Report {
    let mut r = Report::default();
    let files = match std::fs::read(list) {
        Ok(b) => parse_list(&b).ok_or_else(|| "not a list of grub-meta's".to_string()),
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
    r
}

/// `bko-holt grub-meta keep|back TARGET DIR`.
pub fn main(args: &[String]) -> u8 {
    let list = list_path();
    let list = Path::new(&list);
    let warn = |w: &[String]| {
        for w in w {
            eprintln!("warning: bko-holt grub-meta: {w}");
        }
    };
    match args {
        [what, target, dir] if what == "keep" => match keep(list, target, dir, &mut Real) {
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
            let r = back(list, target, dir, &mut Real);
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
        out.push(step("back").why(format!("{dir}: the files GRUB's programs made anew get back the mode, owner, SELinux label, ACLs and other extended attributes they were restored with")));
        out.insert(at, step("keep").why(format!("{dir}: each restored file's mode, owner and extended attributes, kept (unless a boot stage that ran before kept them)")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::collections::BTreeMap;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn put(p: &Path, content: &str, mode: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(p);
        std::fs::write(p, content).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: &Path) -> u32 {
        std::fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    /// A restored MX's /boot/grub (docs/design/mx.md) in TMP/t, and the
    /// list's path.
    fn mx(tmp: &TempDir) -> (String, PathBuf, PathBuf) {
        let t = tmp.path().join("t");
        let g = t.join("boot/grub");
        for f in ["core.efi", "grub.efi", "load.cfg"] {
            put(&g.join("x86_64-efi").join(f), "source", 0o664);
        }
        put(&g.join("x86_64-efi/normal.mod"), "source", 0o644);
        put(&g.join("grubenv"), "source", 0o664);
        put(&g.join("grub.cfg"), "source", 0o600);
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
        let (said, warned) = keep(&list, &t, "/boot/grub", &mut Real).unwrap();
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
    }

    /// A boot stage that stopped after grub-install, and one that ended,
    /// each run again: the list is the first run's.
    #[test]
    fn a_run_again_keeps_the_first_runs_list() {
        let tmp = TempDir::new("grub-meta-again");
        let (t, g, list) = mx(&tmp);
        let core = g.join("x86_64-efi/core.efi");
        keep(&list, &t, "/boot/grub", &mut Real).unwrap();
        let first = std::fs::read(&list).unwrap();
        for _ in 0..2 {
            grub_install(&g);
            assert_eq!(mode(&core), 0o644);
            let (said, _) = keep(&list, &t, "/boot/grub", &mut Real).unwrap();
            assert!(said.contains("a boot stage that ran before"), "{said}");
            assert_eq!(std::fs::read(&list).unwrap(), first);
            back(&list, &t, "/boot/grub", &mut Real);
            assert_eq!(mode(&core), 0o664);
        }
    }

    /// No GRUB directory in the restored tree: an empty list, so a run
    /// again doesn't take grub-install's files for the source's.
    #[test]
    fn no_directory_is_an_empty_list() {
        let tmp = TempDir::new("grub-meta-none");
        let t = tmp.path().join("t");
        std::fs::create_dir_all(t.join("boot")).unwrap();
        let (ts, list) = (t.to_string_lossy().into_owned(), tmp.path().join("l"));
        keep(&list, &ts, "/boot/grub", &mut Real).unwrap();
        grub_install(&t.join("boot/grub"));
        keep(&list, &ts, "/boot/grub", &mut Real).unwrap();
        assert_eq!(parse_list(&std::fs::read(&list).unwrap()), Some(Vec::new()));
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
        let (said, _) = keep(&list, &t, "/boot/grub", &mut Real).unwrap();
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
        for bad in ["", "x\0", "bko-holt grub-meta 2\0"] {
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
            let r = back(&list, &t, "/boot/grub", &mut Real);
            assert!(
                r.warned.len() == 1 && r.warned[0].contains("NOT put back"),
                "{r:?}"
            );
            assert_eq!(mode(&g.join("x86_64-efi/core.efi")), 0o644);
        }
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
        keep(&list, &t, "/boot/grub", &mut Real).unwrap();
        grub_install(&g);
        Real.set_xattr(&core, "user.new", b"n").unwrap();
        let r = back(&list, &t, "/boot/grub", &mut Real);
        assert!(r.warned.is_empty(), "{r:?}");
        let mut now = Real.xattrs(&core).unwrap();
        now.retain(|(n, _)| n != "security.selinux");
        now.sort();
        assert_eq!(now, want.map(|(n, v)| (n.to_string(), v)));
        assert_eq!(mode(&core), 0o664);
    }

    /// Files by path, for what a test's user can't set; a call named in
    /// FAILS fails with EPERM.
    #[derive(Default)]
    struct Fake {
        files: BTreeMap<PathBuf, (Stat, Xattrs)>,
        calls: Vec<String>,
        fails: Vec<&'static str>,
    }

    impl Fake {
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
        fn xattrs(&mut self, p: &Path) -> io::Result<Xattrs> {
            self.at(p).map(|f| f.1.clone())
        }
        fn set_xattr(&mut self, p: &Path, name: &str, value: &[u8]) -> io::Result<()> {
            self.call("set", name)?;
            let f = self.at(p)?;
            f.1.retain(|(n, _)| n != name);
            f.1.push((name.into(), value.to_vec()));
            Ok(())
        }
        fn remove_xattr(&mut self, p: &Path, name: &str) -> io::Result<()> {
            self.call("remove", name)?;
            self.at(p)?.1.retain(|(n, _)| n != name);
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
    fn owner_label_and_acl_come_back_and_failures_are_said() {
        let x = |n: &str, v: &[u8]| (n.to_string(), v.to_vec());
        let base = Path::new("/t/boot/grub2");
        let k = Kept {
            path: "f".into(),
            mode: 0o4664,
            uid: 5,
            gid: 6,
            xattrs: vec![
                x("security.selinux", b"boot_t"),
                x("system.posix_acl_access", b"acl"),
                x("user.same", b"s"),
            ],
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
                        x("security.selinux", b"other_t"),
                        x("user.same", b"s"),
                        x("user.new", b"n"),
                        x("btrfs.compression", b"zstd"),
                    ],
                ),
            )]),
            calls: Vec::new(),
            fails: fails.to_vec(),
        };
        let mut sys = fake(&[]);
        let mut r = Report::default();
        back_one(base, &k, &mut sys, &mut r);
        // The mode was right till chown took its setuid off.
        assert_eq!(
            sys.calls,
            [
                "chown 5:6",
                "set security.selinux",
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
            ["owner 5:6", "security.selinux", "system.posix_acl_access"].map(|w| format!(
                "/t/boot/grub2/f: {w} NOT put back: Operation not permitted (os error 1)"
            ))
        );
        assert_eq!(sys.calls.last().unwrap(), "remove user.new");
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
