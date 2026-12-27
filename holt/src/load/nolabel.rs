//! `bko-holt no-label keep|back TARGET DIR` (not in the usage: run by
//! load's boot stage around the setfiles step, `Builder::no_label_around`).
//!
//! That step gives what the boot stage wrote the `SELinux` policy's labels.
//! What a program of the restored system makes anew in DIR (/etc/kernel:
//! bootctl's entry-token, and the directory itself) has none, for the rescue
//! system's kernel gives none; so setfiles is told the whole directory, and
//! labels every path there.  A path that the source had without a label got one
//! too: Qubes OS's dom0 has a policy and a config that isn't `disabled`, but its
//! kernel runs without `SELinux`, and /etc/kernel had no label
//! (docs/design/layload.md, boot step 7).  setfiles can't be told to leave out a file, nor to
//! take a directory without what is in it, and by then a new file and a
//! restored one without a label look the same.
//!
//! So `keep`, before anything of the stage runs in the chroot, writes the
//! paths of TARGET's DIR, itself among them, that have no label to
//! `RUN_DIR/no-label`; and `back`, right after setfiles, takes the label off
//! each of them that has one now, and removes the list.  A path that isn't in
//! the list keeps what setfiles gave it: one that had a label, and one made
//! anew.  One in the list that the stage's programs made again (a new
//! entry-token renamed over the old one) has none, as on the source.
//!
//! With no DIR in the tree, or none without a label, the list is empty, as it
//! is where the tree has no /etc/selinux/config, for setfiles isn't run then;
//! and written all the same: one that is there is of a run of this boot stage
//! that stopped before its `back` was through, and `keep` leaves it, for the
//! tree may have that run's new files, and setfiles's labels.  Whose it is says
//! `kept.for` (load/kept.rs); without that the stage's commands are run by
//! hand, nothing says it, and the list is made again.
//!
//! That run's list may be gone too: after a restore stage run again, which
//! leaves in the tree what the backup hasn't got, or a rescue system started
//! again.  So `keep` doesn't list a file or directory that shows that it was
//! made in the tree (`made_there`): bootctl's, which is to get its label.  A
//! path that the source had without one, and that bootctl made again in a stage
//! that stopped, looks the same: where that list is lost (the rescue system
//! started again) and the boot stage alone is run again, it keeps the policy's
//! label.
//!
//! On a rescue system whose own kernel runs `SELinux`, the list is most often
//! empty, and all is as without it: that kernel stores a label on each file as
//! the restore makes it.  A tree restored without `SELinux`, whose boot stage
//! alone is run under it, has paths to list; that kernel lets nobody take a
//! label off, so `back` gives a warning for each.
//!
//! No symbolic link is followed at DIR or below it (setfiles follows none), and
//! those above it as a chroot at TARGET would (`rewrite::resolve_in_target`).
//!
//! `keep` fails (exit status 1), and the stage with it, when it can't write its
//! list, as `grub-meta keep` does.  Links above DIR that it can't follow (a
//! loop) don't stop it where they hide the config too, as in /etc: the list is
//! empty then.  `back` never fails the stage: what it couldn't do is a
//! `warning:` line each, and exit status 0.  2 for bad arguments.

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use super::rootmeta::{Real, Sys as _, born};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The list's first record.
const HEAD: &str = "bko-holt no-label 1";

/// The label's extended attribute.
const LABEL: &str = "security.selinux";

/// ENODATA: no such extended attribute.
const ENODATA: i32 = 61;

/// EOPNOTSUPP: a file system without any.
const EOPNOTSUPP: i32 = 95;

/// How far apart, in seconds, a path's birth and its mtime may be where one
/// moment gave it both: some file systems keep an mtime to two.
const COARSE: u64 = 2;

/// Where `keep` writes its list.
pub(crate) fn list_path() -> String {
    format!("{RUN_DIR}/no-label")
}

/// Whether P, not followed, has the extended attribute ATTR.
fn has(p: &Path, attr: &str) -> io::Result<bool> {
    match Real.xattr_names(p) {
        Ok(names) => Ok(names.iter().any(|n| n == attr)),
        Err(e) if e.raw_os_error() == Some(EOPNOTSUPP) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether P shows that a program made it in the tree: it was last written as
/// it was made.  What an archiver restored has the source's mtime, which is
/// not the moment of the restore, whatever the rescue system's clock says; and
/// a restored directory that a later step wrote in has that step's.  Not told
/// (false) where the file system has no birth times, nor of a symbolic link,
/// whose own mtime an archiver may leave.
fn made_there(p: &Path) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return false;
    };
    !m.is_symlink() && born(p).is_some_and(|b| m.mtime().abs_diff(b.0) <= COARSE)
}

/// P and all below it, through its directories but no symbolic link, into OUT;
/// what can't be read into WARNED.  (Into mounts too: where setfiles leaves
/// them out, what is listed there has nothing to take off.)
fn walk(p: &Path, out: &mut Vec<PathBuf>, warned: &mut Vec<String>) {
    let is_dir = match std::fs::symlink_metadata(p) {
        Ok(m) => m.is_dir(),
        Err(e) => {
            warned.push(format!("{}: {e}", p.display()));
            return;
        }
    };
    out.push(p.to_path_buf());
    if !is_dir {
        return;
    }
    let names = std::fs::read_dir(p).and_then(|d| {
        d.map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()
    });
    match names {
        Ok(mut names) => {
            names.sort();
            for n in names {
                walk(&p.join(n), out, warned);
            }
        }
        Err(e) => warned.push(format!("{}: {e}", p.display())),
    }
}

/// The paths of TARGET's DIR, itself first, each with its name in the list:
/// DIR, and its path below that.  None when it isn't there.
fn paths(
    target: &str,
    dir: &str,
    warned: &mut Vec<String>,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let dir = Path::new(dir);
    let (Some(above), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(format!("{}: not a directory of the tree's", dir.display()));
    };
    let above = format!("{target}{}", above.display());
    let Some(above) = resolve_in_target(target, Path::new(above.trim_end_matches('/')))? else {
        return Ok(Vec::new());
    };
    let top = above.join(name);
    let mut found = Vec::new();
    if std::fs::symlink_metadata(&top).is_ok() {
        walk(&top, &mut found, warned);
    }
    let named = |p: PathBuf| {
        let below = p.strip_prefix(&top).unwrap_or(&p);
        // (join("") would add a slash.)
        let name = if below.as_os_str().is_empty() {
            dir.to_path_buf()
        } else {
            dir.join(below)
        };
        (p, name)
    };
    Ok(found.into_iter().map(named).collect())
}

/// The list's bytes: records ended by NUL, the first `HEAD` and how many
/// follow, then a path each.
fn list_bytes(paths: &BTreeSet<PathBuf>) -> Vec<u8> {
    let mut b = format!("{HEAD} {}\0", paths.len()).into_bytes();
    for p in paths {
        b.extend(p.as_os_str().as_bytes());
        b.push(0);
    }
    b
}

/// `list_bytes` read back; None when it isn't a whole one.
fn parse_list(b: &[u8]) -> Option<BTreeSet<PathBuf>> {
    let mut records = b.strip_suffix(b"\0")?.split(|&c| c == 0);
    let head = std::str::from_utf8(records.next()?).ok()?;
    let n: usize = head.strip_prefix(HEAD)?.strip_prefix(' ')?.parse().ok()?;
    let paths: BTreeSet<PathBuf> = records
        .map(|r| PathBuf::from(OsStr::from_bytes(r)))
        .collect();
    (paths.len() == n).then_some(paths)
}

/// Whether B is a whole list without a path (load/kept.rs).
pub(crate) fn is_empty_list(b: &[u8]) -> bool {
    parse_list(b).is_some_and(|l| l.is_empty())
}

/// `keep`, of the attribute ATTR: what it did, and its warnings.  With no
/// OWNER (`kept.for`) an old list doesn't count.
fn keep(
    list: &Path,
    owner: &Path,
    target: &str,
    dir: &str,
    attr: &str,
) -> Result<(String, Vec<String>), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut warned = Vec::new();
    match std::fs::read(list) {
        Ok(b) if owner.exists() => {
            if let Some(l) = parse_list(&b) {
                let said = format!(
                    "{} paths of {dir} had no SELinux label, by an earlier run's list",
                    l.len()
                );
                return Ok((said, warned));
            }
            warned.push(format!(
                "{}: not a whole list of this bko-holt's: discarded, and a new one is made",
                list.display()
            ));
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            warned.push(format!("{}: {e}: a new one is made", list.display()));
        }
        _ => {}
    }
    // What can't be found or read is none (a link loop), as for the setfiles
    // step's own `[ -f /etc/selinux/config ]`.
    let config = Path::new(target).join("etc/selinux/config");
    let config = resolve_in_target(target, &config).unwrap_or_default();
    let found = if config.is_some_and(|c| c.is_file()) {
        paths(target, dir, &mut warned)?
    } else {
        Vec::new()
    };
    let mut none = BTreeSet::new();
    for (p, name) in found {
        match has(&p, attr) {
            Ok(true) => {}
            Ok(false) if made_there(&p) => {}
            Ok(false) => {
                none.insert(name);
            }
            Err(e) => warned.push(format!(
                "{}: its extended attributes can't be read: {e}: it may get a SELinux label it hadn't got",
                p.display()
            )),
        }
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
        f.write_all(&list_bytes(&none))?;
        std::fs::rename(&part, list)
    };
    write().map_err(|e| format!("{}: {e}", list.display()))?;
    Ok((
        format!("{} paths of {dir} have no SELinux label", none.len()),
        warned,
    ))
}

/// `back`, of the attribute ATTR: the paths whose label it took off, and its
/// warnings.  The list goes once all is done; with a warning it stays, for a
/// run again.
fn back(list: &Path, target: &str, dir: &str, attr: &str) -> (Vec<String>, Vec<String>) {
    let (mut done, mut warned) = (Vec::new(), Vec::new());
    let none = match std::fs::read(list) {
        Ok(b) => parse_list(&b).ok_or_else(|| "not a whole list of no-label's".to_string()),
        Err(e) => Err(e.to_string()),
    };
    let none = match none {
        Ok(l) => l,
        Err(e) => {
            warned.push(format!(
                "{}: {e}: what had no SELinux label in {dir} may have one now",
                list.display()
            ));
            return (done, warned);
        }
    };
    let found = if none.is_empty() {
        Vec::new()
    } else {
        paths(target, dir, &mut warned).unwrap_or_else(|e| {
            warned.push(e);
            Vec::new()
        })
    };
    for (p, _) in found.into_iter().filter(|(_, name)| none.contains(name)) {
        let took = has(&p, attr).and_then(|has| {
            if has {
                Real.remove_xattr(&p, attr)?;
            }
            Ok(has)
        });
        match took {
            Ok(true) => done.push(p.display().to_string()),
            Ok(false) => {}
            Err(e) if e.raw_os_error() == Some(ENODATA) => {}
            Err(e) => warned.push(format!(
                "{}: the SELinux label it hadn't got on the source is NOT taken off: {e}",
                p.display()
            )),
        }
    }
    if warned.is_empty() {
        if let Err(e) = std::fs::remove_file(list) {
            warned.push(format!("{}: {e}: not removed", list.display()));
        }
    }
    (done, warned)
}

/// `bko-holt no-label keep|back TARGET DIR`.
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
    match args {
        [what, target, dir] if what == "keep" => match keep(list, owner, target, dir, attr) {
            Ok((said, warned)) => {
                println!("no-label: {said}");
                warn(&warned);
                0
            }
            Err(e) => {
                eprintln!("bko-holt no-label: {e}");
                1
            }
        },
        [what, target, dir] if what == "back" => {
            let (done, warned) = back(list, target, dir, attr);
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
            eprintln!("usage: bko-holt no-label keep|back TARGET DIR");
            2
        }
    }
}

impl super::commands::Builder<'_> {
    /// OUT, whose last step is setfiles over DIR of the tree at T, with
    /// `no-label keep` at AT, before anything runs in the chroot, and
    /// `no-label back` last.
    pub(crate) fn no_label_around(
        &self,
        t: &str,
        dir: &str,
        at: usize,
        out: &mut Vec<super::commands::Cmd>,
    ) {
        use super::commands::Cmd;
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let step = |what: &str| Cmd::new(&[exe.as_str(), "no-label", what, t, dir]).warns();
        out.push(step("back").why(format!(
            "{dir}: what was restored without a SELinux label has none again"
        )));
        out.insert(at, step("keep").why(format!(
            "{dir}: which paths were restored without a SELinux label, kept (the list of a run of this stage that stopped stays)"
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
    const DIR: &str = "/etc/kernel";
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
        /// With /etc/kernel holding FILES, the paths LABELLED labelled; None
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

        /// All that is in /etc/kernel has the source's mtime, as an archiver
        /// leaves it.
        fn restored(&self) {
            let (mut all, mut warned) = (Vec::new(), Vec::new());
            for top in ["etc/kernel", "usr/etc/kernel"].map(|d| self.t.join(d)) {
                if top.exists() {
                    walk(&top, &mut all, &mut warned);
                }
            }
            assert!(warned.is_empty(), "{warned:?}");
            for p in all.iter().filter(|p| !p.is_symlink()) {
                set_mtime(p, -86400);
            }
        }

        fn keep(&self) -> String {
            let t = self.t.to_str().unwrap();
            let (said, warned) = keep(&self.list, &self.owner, t, DIR, ATTR).unwrap();
            assert!(warned.is_empty(), "{warned:?}");
            said
        }

        fn back(&self) -> usize {
            let (done, warned) = back(&self.list, self.t.to_str().unwrap(), DIR, ATTR);
            assert!(warned.is_empty(), "{warned:?}");
            assert!(!self.list.exists());
            done.len()
        }

        /// What `bootctl install` does: the entry token renamed into place,
        /// /etc/kernel made where there is none.
        fn bootctl(&self) {
            let d = self.t.join("etc/kernel");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(".tmp"), "token").unwrap();
            std::fs::rename(d.join(".tmp"), d.join("entry-token")).unwrap();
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
                steps[i + 1].argv[1..] == ["no-label", "back", "/mnt/bko-target", DIR],
                "{:?}",
                steps[i + 1].argv
            );
            for (f, text) in [
                ("etc/selinux/targeted/contexts/files/file_contexts", ""),
                ("boot/vmlinuz", ""),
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
            assert_eq!(self.label("boot/vmlinuz"), "policy", "{script}");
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
        assert_eq!(b.keep(), "4 paths of /etc/kernel have no SELinux label");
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
            assert_eq!(b.keep(), "0 paths of /etc/kernel have no SELinux label");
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
            assert_eq!(b.keep(), "1 paths of /etc/kernel have no SELinux label");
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
        std::fs::write(&b.list, list_bytes(&BTreeSet::from([PathBuf::from(DIR)]))).unwrap();
        b.keep();
        let now = std::fs::read(&b.list).unwrap();
        assert_eq!(
            parse_list(&now),
            Some(BTreeSet::from([PathBuf::from("/etc/kernel/entry-token")]))
        );
        std::fs::write(&b.owner, "").unwrap();
        std::fs::write(&b.list, &now[..now.len() - 3]).unwrap();
        let t = b.t.to_str().unwrap();
        let (_, warned) = keep(&b.list, &b.owner, t, DIR, ATTR).unwrap();
        assert!(
            warned.len() == 1 && warned[0].contains("not a whole list"),
            "{warned:?}"
        );
        assert_eq!(std::fs::read(&b.list).unwrap(), now);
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
        assert_eq!(b.keep(), "3 paths of /etc/kernel have no SELinux label");
        let l = parse_list(&std::fs::read(&b.list).unwrap()).unwrap();
        assert!(
            l.contains(Path::new("/etc/kernel/away")) && l.len() == 3,
            "{l:?}"
        );
        std::fs::remove_file(b.t.join("etc")).unwrap();
        symlink(&out, b.t.join("etc")).unwrap();
        assert_eq!(b.keep(), "0 paths of /etc/kernel have no SELinux label");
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
                format!("{n} paths of /etc/kernel have no SELinux label")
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
        assert_eq!(b.keep(), "1 paths of /etc/kernel have no SELinux label");
        b.setfiles();
        let mode = std::fs::Permissions::from_mode(0o444);
        std::fs::set_permissions(b.t.join(cmdline), mode).unwrap();
        let t = b.t.to_str().unwrap();
        let args = ["back", t, DIR].map(String::from);
        assert_eq!(run(&args, &b.list, &b.owner, ATTR), 0);
        if b.label(cmdline) == "none" {
            crate::skip::skip("root may take any off");
            return;
        }
        let (done, warned) = back(&b.list, t, DIR, ATTR);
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
        assert_eq!(b.keep(), "3 paths of /etc/kernel have no SELinux label");
        std::fs::remove_file(b.t.join("etc/selinux/config")).unwrap();
        assert_eq!(b.keep(), "0 paths of /etc/kernel have no SELinux label");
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
                "0 paths of /etc/kernel have no SELinux label",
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
            let (done, warned) = back(&list, t, DIR, ATTR);
            assert!(done.is_empty() && warned.len() == 1, "{warned:?}");
            assert_eq!(list.exists(), text.is_some());
        }
        let bad = keep(&tmp.path().join("no/no-label"), &list, t, DIR, ATTR);
        assert!(bad.is_err(), "{bad:?}");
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
            let keep = at(" no-label keep /mnt/bko-target /etc/kernel");
            let back = at(" no-label back /mnt/bko-target /etc/kernel");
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
